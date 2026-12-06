//! Auto-Scale company staffing planner, async chat auto-titling, slot acquisition, and owner memory distillation.

use crate::fleet::AgentFleet;
use crate::planner::{
    build_planner_prompt, heuristic_plan, is_casual_or_simple_prompt, parse_orchestrator_plan,
    should_invoke_swarm_planner,
};
use crate::roster::ORCHESTRATOR_ROLE;
use crate::types::{AgentStatus, ExecutionPolicy, RunSettings, TimelineItem};
use chrono::Local;
use colibri_ide_core::ThinkingMode;
use colibri_ide_memory::{build_owner_distillation_prompt, parse_distilled_memory};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, watch};

impl AgentFleet {
    /// ONLY if the user has not manually renamed the chat. Respects `kv_slots_sem` so it never
    /// steals a Colibri inference slot from active agents!
    pub(crate) fn maybe_spawn_llm_chat_title(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        first_prompt: &str,
        settings: &RunSettings,
    ) {
        // Skip async LLM chat-title generation on tiny greetings like "Yo" / "Привет"
        // so it never steals a KV slot or titles the chat literally "Chat Title"!
        if first_prompt.trim().chars().count() < 12 || is_casual_or_simple_prompt(first_prompt) {
            return;
        }
        let should_run = {
            let mut chats = self.chats.lock().unwrap();
            match chats.iter_mut().find(|c| c.id == chat_id) {
                Some(c) if !c.user_renamed && !c.auto_titled => {
                    c.maybe_auto_title(first_prompt);
                    true
                }
                _ => false,
            }
        };
        if !should_run || settings.base_url.trim().is_empty() {
            return;
        }

        let fleet = self.clone();
        let cid = chat_id.to_string();
        let prompt = first_prompt.chars().take(400).collect::<String>();
        let provider = settings.provider;
        let base_url = settings.base_url.clone();
        let api_key = settings.api_key.clone();
        let model_id = settings.model_id.clone();

        rt.spawn(async move {
            // Yield briefly so the primary agent acquires the first inference slot before title naming
            tokio::time::sleep(Duration::from_millis(500)).await;
            let sem = fleet.kv_semaphore();
            let Ok(_permit) = sem.acquire_owned().await else { return };
            if fleet.get_chat(&cid).is_none_or(|c| c.user_renamed) {
                return;
            }
            let msgs = vec![
                json!({
                    "role": "system",
                    "content": "Create a concise 3-5 word chat title in the same language as the user's prompt. Reply ONLY with the plain title text, no quotes, no markdown, no punctuation at the end."
                }),
                json!({ "role": "user", "content": prompt }),
            ];
            let (_tx, rx) = watch::channel(false);
            if let Ok(res) = fleet
                .client
                .stream_chat_completion_for_provider(provider, &base_url, &api_key, &model_id, &msgs, None, ThinkingMode::Off, 0.2, Some(28), rx, |_| {})
                .await
            {
                let cleaned = res
                    .content
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("")
                    .trim()
                    .trim_matches(|c| matches!(c, '"' | '\'' | '`' | '*' | '#' | '.'))
                    .chars()
                    .take(48)
                    .collect::<String>();
                if cleaned.len() >= 3 {
                    fleet.rename_chat(&cid, cleaned, false);
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn run_auto_scale(
        &self,
        rt: tokio::runtime::Handle,
        chat_id: String,
        lead_id: String,
        goal: String,
        default_thinking: ThinkingMode,
        policy: ExecutionPolicy,
        settings: RunSettings,
    ) {
        // Fast path: greetings, chitchat, and short single-step questions answer directly via Orchestrator
        // with ZERO extra planner LLM call and ZERO unnecessary specialist recruitment!
        if !should_invoke_swarm_planner(&goal) && settings.attachments.is_empty() {
            self.find_agent_mut_with(&chat_id, &lead_id, |s| {
                s.thinking_mode = default_thinking;
                s.policy = policy;
            });
            self.send_user_message(&rt, chat_id, lead_id, goal, settings);
            return;
        }

        // Allow planning up to 3 sequential DAG nodes even on 1-slot local models —
        // `DagExecutor` strictly caps concurrent running nodes to `effective_agent_cap(kv_slots)`
        // so only 1 worker runs at a time while passing state cleanly through `GraphState`!
        let concurrency_cap = self.effective_agent_cap(settings.provider, settings.max_auto_agents);
        let max_plan_nodes = if settings.provider.is_local() {
            settings.max_auto_agents.clamp(1, 3).max(concurrency_cap)
        } else {
            settings.max_auto_agents.clamp(1, 8)
        };
        let local_cap_note = self.local_resource_cap(settings.provider);
        let cap_label = match &local_cap_note {
            Some((_, reason)) => format!("parallel cap: {concurrency_cap} · {reason}"),
            None => format!("cap: {max_plan_nodes} agents"),
        };
        {
            let mut chats = self.chats.lock().unwrap();
            let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id) else { return };
            chat.maybe_auto_title(&goal);
            if let Some(s) = chat.agents.iter_mut().find(|a| a.id == lead_id) {
                s.status = AgentStatus::Planning;
                s.last_error = None;
                s.last_activity = format!("Planning task DAG ({cap_label})...");
                s.timeline.push(TimelineItem::User {
                    text: goal.clone(),
                    screen_note: None,
                    delegated_by: None,
                    timestamp: Local::now(),
                });
                s.timeline.push(TimelineItem::Notice {
                    text: format!("Auto-Scale Orchestrator building Task DAG ({cap_label})..."),
                    is_error: false,
                    timestamp: Local::now(),
                });
            }
        }

        let skills_snap = self.effective_skills_for_chat(&chat_id);
        let kv_slots = self.kv_slots_capacity.load(Ordering::Relaxed).max(1);
        let msgs = vec![
            json!({"role": "system", "content": "Output strictly valid JSON. No markdown fences."}),
            json!({"role": "user", "content": build_planner_prompt(&goal, &settings.workspace, max_plan_nodes, kv_slots, &skills_snap)}),
        ];
        let (cancel_tx, mut rx) = watch::channel(false);
        self.cancels.lock().unwrap().insert(lead_id.clone(), cancel_tx);

        // Acquire an inference slot cleanly so planner never causes 429 collisions.
        // If user selected Thinking: Off, planner ALSO runs with Thinking: Off for instant response!
        let planner_thinking = if default_thinking == ThinkingMode::Off {
            ThinkingMode::Off
        } else {
            ThinkingMode::Low
        };
        let Some(_permit) = self.acquire_slot_cancellable(&mut rx).await else { return };
        let (rationale, mut planned) = match self
            .client
            .stream_chat_completion_for_provider(settings.provider, &settings.base_url, &settings.api_key, &settings.model_id, &msgs, None, planner_thinking, 0.2, Some(1024), rx.clone(), |_| {})
            .await
        {
            Ok(res) => parse_orchestrator_plan(&res.content, max_plan_nodes, default_thinking)
                .unwrap_or_else(|| heuristic_plan(&goal, max_plan_nodes, default_thinking)),
            Err(e) => {
                if e.contains("Cancelled") {
                    return;
                }
                self.logs.warn("swarm", format!("Planner fallback ({e})"));
                heuristic_plan(&goal, max_plan_nodes, default_thinking)
            }
        };
        drop(_permit);

        if *rx.borrow() || self.get_chat(&chat_id).is_none() {
            return;
        }

        // If specialists were recruited, strip any redundant `Orchestrator` entry so Orchestrator
        // doesn't waste an inference slot re-delegating to the exact specialists we already launch!
        if planned.iter().any(|a| !a.role.eq_ignore_ascii_case(ORCHESTRATOR_ROLE)) {
            planned.retain(|a| !a.role.eq_ignore_ascii_case(ORCHESTRATOR_ROLE));
        }

        // Direct chat answer (either planner returned `agents: []` OR single Orchestrator):
        // answer cleanly without spawning any specialists!
        if planned.is_empty()
            || (planned.len() == 1 && planned[0].role.eq_ignore_ascii_case(ORCHESTRATOR_ROLE))
        {
            let eff_mode = if default_thinking == ThinkingMode::Off {
                ThinkingMode::Off
            } else {
                planned.first().map(|p| p.thinking).unwrap_or(default_thinking)
            };
            self.find_agent_mut_with(&chat_id, &lead_id, |s| {
                // Remove the temporary planning User/Notice pair so `send_user_message` doesn't duplicate it
                while matches!(s.timeline.last(), Some(TimelineItem::Notice { .. })) {
                    s.timeline.pop();
                }
                if matches!(s.timeline.last(), Some(TimelineItem::User { .. })) {
                    s.timeline.pop();
                }
                s.status = AgentStatus::Idle;
                s.thinking_mode = eff_mode;
                s.policy = policy;
                if planned.is_empty() {
                    s.assigned_skills = Some(Vec::new());
                }
            });
            self.send_user_message(&rt, chat_id, lead_id, goal, settings);
            return;
        }

        // Execute the validated Task DAG with strict dependency ordering, shared GraphState handoffs,
        // and local `kv_slots` / RAM concurrency capping!
        self.execute_task_dag(
            rt,
            chat_id,
            lead_id,
            goal,
            rationale,
            planned,
            default_thinking,
            policy,
            settings,
            rx,
        )
        .await;
    }


    /// taste, coding preference, or correction, and saves it to SQLite + Markdown `memory/`.
    pub(super) fn spawn_owner_memory_distillation(
        &self,
        rt: &tokio::runtime::Handle,
        user_prompt: &str,
        assistant_reply: &str,
        settings: &RunSettings,
    ) {
        if settings.base_url.trim().is_empty() || user_prompt.trim().len() < 16 {
            return;
        }
        let fleet = self.clone();
        let prompt = user_prompt.to_string();
        let reply = assistant_reply.to_string();
        let provider = settings.provider;
        let base_url = settings.base_url.clone();
        let api_key = settings.api_key.clone();
        let model_id = settings.model_id.clone();

        rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(800)).await;
            let sem = fleet.kv_semaphore();
            let Ok(_permit) = sem.acquire_owned().await else { return };
            let msgs = vec![
                json!({"role": "system", "content": "Output strictly valid JSON. Never include markdown fences."}),
                json!({"role": "user", "content": build_owner_distillation_prompt(&prompt, &reply)}),
            ];
            let (_tx, rx) = watch::channel(false);
            if let Ok(res) = fleet
                .client
                .stream_chat_completion_for_provider(provider, &base_url, &api_key, &model_id, &msgs, None, ThinkingMode::Off, 0.1, Some(180), rx, |_| {})
                .await
                && let Some((kind, title, rule, tags)) = parse_distilled_memory(&res.content)
            {
                let _ = fleet.memory.learn_owner_memory(kind, title, rule, tags);
            }
        });
    }

    pub(super) async fn acquire_slot_cancellable(
        &self,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Option<OwnedSemaphorePermit> {
        let sem = self.kv_semaphore();
        tokio::select! {
            permit = sem.acquire_owned() => permit.ok(),
            _ = cancel_rx.changed() => None,
        }
    }

}
