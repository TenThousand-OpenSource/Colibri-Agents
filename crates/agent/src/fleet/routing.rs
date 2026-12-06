//! Agent lifecycle, company specialist recruitment, team board messaging, delegation, and Q&A.

use crate::fleet::AgentFleet;
use crate::roster::resolve_specialist;
use crate::types::{
    AgentSession, AgentStatus, ExecutionPolicy, RunSettings, TeamBoardMessage, TeamMessageKind,
    TimelineItem,
};
use chrono::Local;
use colibri_ide_core::ThinkingMode;

impl AgentFleet {
    pub fn create_agent_in_chat(
        &self,
        chat_id: &str,
        role: impl Into<String>,
        thinking: ThinkingMode,
        policy: ExecutionPolicy,
    ) -> Option<String> {
        let mut session = AgentSession::new(role, thinking, policy);
        let aid = session.id.clone();
        let mut chats = self.chats.lock().unwrap();
        let chat = chats.iter_mut().find(|c| c.id == chat_id)?;
        session.spawned_in_turn = chat.last_turn.as_ref().map(|t| t.turn_id).unwrap_or(0);
        chat.agents.push(session);
        Some(aid)
    }

    pub fn select_agent_in_chat(&self, chat_id: &str, agent_id: &str) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id)
            && chat.agents.iter().any(|a| a.id == agent_id)
        {
            chat.selected_agent_id = agent_id.to_string();
            chat.focused_agent_id = Some(agent_id.to_string());
        }
    }

    /// Switches the chat back to General Chat view (shows combined team activity & routes new prompts across agents).
    pub fn focus_general_chat(&self, chat_id: &str) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            chat.focused_agent_id = None;
        }
    }

    /// Posts a message onto the chat's shared Team Discussion Board and sender timeline.
    pub fn post_team_board_message(
        &self,
        chat_id: &str,
        from_agent_id: &str,
        to_role: impl Into<String>,
        kind: TeamMessageKind,
        content: impl Into<String>,
    ) -> Option<TeamBoardMessage> {
        let content_clean = content.into().trim().to_string();
        if content_clean.is_empty() {
            return None;
        }
        let to_clean = to_role.into().trim().to_string();
        let to_final = if to_clean.is_empty() { "all".to_string() } else { to_clean };
        let msg = {
            let mut chats = self.chats.lock().unwrap();
            let chat = chats.iter_mut().find(|c| c.id == chat_id)?;
            let from_role = chat
                .agents
                .iter()
                .find(|a| a.id == from_agent_id)
                .map(|a| a.role.clone())
                .unwrap_or_else(|| "Orchestrator".to_string());
            let m = TeamBoardMessage {
                id: format!("tm-{}", &uuid::Uuid::new_v4().to_string()[..8]),
                from_role,
                to_role: to_final,
                kind,
                content: content_clean,
                timestamp: Local::now(),
            };
            chat.team_board.push(m.clone());
            if chat.team_board.len() > 60 {
                chat.team_board.remove(0);
            }
            if let Some(sender) = chat.agents.iter_mut().find(|a| a.id == from_agent_id) {
                sender.timeline.push(TimelineItem::TeamMessage(m.clone()));
            }
            m
        };
        self.save_persisted_chats();
        Some(msg)
    }

    /// Ensures a specialist matching `target_role` exists in `chat_id` (reusing an existing
    /// matching colleague or recruiting them on demand from the Company Directory).
    /// Returns `(agent_id, canonical_role, created_new)`.
    pub fn ensure_specialist_in_chat(
        &self,
        chat_id: &str,
        exclude_agent_id: Option<&str>,
        target_role: &str,
        fallback_thinking: ThinkingMode,
        fallback_policy: ExecutionPolicy,
    ) -> Option<(String, String, bool)> {
        let profile = resolve_specialist(target_role);
        let canonical_role = profile
            .map(|p| p.role.to_string())
            .unwrap_or_else(|| target_role.trim().to_string());
        if canonical_role.is_empty() {
            return None;
        }
        // Always honor the caller's chosen ExecutionPolicy (Auto / Review / Chat Only)
        let effective_policy = fallback_policy;

        let mut chats = self.chats.lock().unwrap();
        let chat = chats.iter_mut().find(|c| c.id == chat_id)?;
        let dept = profile
            .map(|p| p.department)
            .unwrap_or_else(|| crate::roster::department_for_role(&canonical_role));
        let default_mode = if fallback_thinking == ThinkingMode::Off {
            ThinkingMode::Off
        } else {
            chat.thinking_for_department(
                dept,
                profile.map(|p| p.default_thinking).unwrap_or(fallback_thinking),
            )
        };
        if let Some(existing) = chat.agents.iter_mut().find(|a| {
            exclude_agent_id != Some(a.id.as_str()) && roles_match(&a.role, &canonical_role)
        }) {
            existing.policy = effective_policy;
            return Some((existing.id.clone(), existing.role.clone(), false));
        }

        let mut fresh = AgentSession::new(canonical_role.clone(), default_mode, effective_policy);
        fresh.spawned_in_turn = chat.last_turn.as_ref().map(|t| t.turn_id).unwrap_or(0);
        let fid = fresh.id.clone();
        chat.agents.push(fresh);
        Some((fid, canonical_role, true))
    }

    /// Routes a delegated task from `from_agent_id` to an existing matching agent in `chat_id`
    /// or recruits a brand-new specialist agent from the Company Directory on demand.
    /// Returns `Some((target_agent_id, target_role, created_new))`.
    #[allow(clippy::too_many_arguments)]
    pub fn delegate_task_in_chat(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        from_agent_id: &str,
        req: crate::tools::DelegateTaskRequest,
        default_thinking: ThinkingMode,
        policy: ExecutionPolicy,
        settings: RunSettings,
    ) -> Option<(String, String, bool)> {
        let target_role_clean = req.target_role.trim().to_string();
        if target_role_clean.is_empty() {
            return None;
        }
        let requested_mode = if default_thinking == ThinkingMode::Off {
            Some(ThinkingMode::Off)
        } else {
            req.thinking_mode
                .as_deref()
                .and_then(ThinkingMode::from_str_loose)
        };

        // Enforce local kv_slots/RAM cap before creating additional parallel agents
        if let Some((local_cap, ref reason)) = self.local_resource_cap(settings.provider)
            && let Some(chat) = self.get_chat(chat_id)
        {
            let active_others = chat
                .agents
                .iter()
                .filter(|a| a.id != from_agent_id && a.status.is_active())
                .count();
            if active_others >= local_cap {
                self.logs.warn(
                    "agent",
                    format!("Blocked delegating to `{target_role_clean}`: local resource cap reached ({reason})"),
                );
                return None;
            }
        }

        let (target_id, resolved_role, created_new) = self.ensure_specialist_in_chat(
            chat_id,
            Some(from_agent_id),
            &target_role_clean,
            requested_mode.unwrap_or(default_thinking),
            policy,
        )?;
        // Never abort & restart a specialist who is ALREADY actively executing a task!
        if !created_new
            && self
                .get_chat(chat_id)
                .and_then(|c| c.agents.into_iter().find(|a| a.id == target_id))
                .is_some_and(|a| a.status.is_active())
        {
            self.logs.warn(
                "agent",
                format!("Skipped duplicate delegation to `{resolved_role}` (already actively executing)"),
            );
            return None;
        }
        if let Some(explicit_mode) = requested_mode {
            self.set_agent_thinking(chat_id, &target_id, explicit_mode);
        }
        if !req.owned_files.is_empty() {
            self.record_agent_owned_files(chat_id, &target_id, &req.owned_files);
        }

        let from_role = self
            .get_chat(chat_id)
            .and_then(|c| c.agents.into_iter().find(|a| a.id == from_agent_id))
            .map(|a| a.role)
            .unwrap_or_else(|| "Orchestrator".to_string());

        let tag = if created_new { "recruited on-demand" } else { "forwarded to colleague" };
        let reason_note = if req.reason.trim().is_empty() {
            String::new()
        } else {
            format!(" — {}", req.reason.trim())
        };
        let files_note = if req.owned_files.is_empty() {
            String::new()
        } else {
            format!(" [files: {}]", req.owned_files.join(", "))
        };
        self.post_team_board_message(
            chat_id,
            from_agent_id,
            &resolved_role,
            TeamMessageKind::Handoff,
            format!("({tag}){reason_note}{files_note}: {}", req.prompt.lines().next().unwrap_or("").trim()),
        );
        self.find_agent_mut_with(chat_id, &target_id, |a| {
            a.timeline.push(TimelineItem::Notice {
                text: format!("📥 Received delegated task from `{from_role}`{reason_note}{files_note}"),
                is_error: false,
                timestamp: Local::now(),
            });
        });
        self.logs.info(
            "agent",
            format!("Delegated task from `{from_role}` -> `{resolved_role}` ({tag}){files_note}"),
        );

        let mut handed_prompt = format!("[Delegated from `{from_role}`{reason_note}]\n{}", req.prompt);
        if !req.owned_files.is_empty() {
            handed_prompt.push_str(&format!(
                "\n\nOWNED FILES (edit ONLY these files to stay conflict-free with parallel teammates): {}",
                req.owned_files.join(", ")
            ));
        }
        self.send_delegated_task(
            rt,
            chat_id.to_string(),
            target_id.clone(),
            from_role,
            handed_prompt,
            settings,
        );
        Some((target_id, resolved_role, created_new))
    }

    pub fn remove_agent(&self, chat_id: &str, agent_id: &str) {
        self.stop_agent(chat_id, agent_id);
        let mut chats = self.chats.lock().unwrap();
        if let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id)
            && chat.agents.len() > 1
        {
            chat.agents.retain(|a| a.id != agent_id);
            if chat.focused_agent_id.as_deref() == Some(agent_id) {
                chat.focused_agent_id = None;
            }
            if chat.selected_agent_id == agent_id
                && let Some(first) = chat.agents.first()
            {
                chat.selected_agent_id = first.id.clone();
            }
        }
    }

    pub fn clear_agent(&self, chat_id: &str, agent_id: &str) {
        self.stop_agent(chat_id, agent_id);
        self.find_agent_mut_with(chat_id, agent_id, |a| {
            a.timeline.clear();
            a.api_messages.clear();
            a.status = AgentStatus::Idle;
            a.step_count = 0;
            a.steps.clear();
            a.current_focus.clear();
            a.run_started_at = None;
            a.last_activity = "Ready".to_string();
            a.last_error = None;
            a.last_turn_context_tokens = None;
        });
        self.save_persisted_chats();
    }

    pub fn set_agent_thinking(&self, chat_id: &str, agent_id: &str, mode: ThinkingMode) {
        self.find_agent_mut_with(chat_id, agent_id, |a| a.thinking_mode = mode);
    }

    pub fn record_agent_owned_files(&self, chat_id: &str, agent_id: &str, files: &[String]) {
        self.find_agent_mut_with(chat_id, agent_id, |a| {
            for f in files {
                if !f.is_empty() && !a.owned_files.contains(f) {
                    a.owned_files.push(f.clone());
                }
            }
        });
    }

    /// Reassigns an existing agent's current work/context to another specialist role from the Team Board.
    pub fn reassign_agent_task(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        from_agent_id: &str,
        target_role: &str,
        settings: RunSettings,
    ) -> Option<String> {
        let (summary, owned, mode, policy) = {
            let chat = self.get_chat(chat_id)?;
            let src = chat.agents.iter().find(|a| a.id == from_agent_id)?;
            let summary = if !src.current_focus.is_empty() {
                src.current_focus.clone()
            } else if !src.last_activity.is_empty() && src.last_activity != "Ready" {
                src.last_activity.clone()
            } else {
                format!("Take over tasks from {}", src.role)
            };
            (summary, src.owned_files.clone(), src.thinking_mode, src.policy)
        };
        self.stop_agent(chat_id, from_agent_id);
        let (tid, _, _) = self.delegate_task_in_chat(
            rt,
            chat_id,
            from_agent_id,
            crate::tools::DelegateTaskRequest {
                target_role: target_role.to_string(),
                prompt: format!("Reassigned from Team Board. Continue and complete:\n{summary}"),
                reason: "Reassigned manually from Team Board".to_string(),
                thinking_mode: None,
                owned_files: owned,
            },
            mode,
            policy,
            settings,
        )?;
        Some(tid)
    }

    pub fn set_agent_policy(&self, chat_id: &str, agent_id: &str, policy: ExecutionPolicy) {
        self.find_agent_mut_with(chat_id, agent_id, |a| a.policy = policy);
    }

    pub fn toggle_thinking_collapsed(&self, chat_id: &str, agent_id: &str, item_idx: usize) {
        self.find_agent_mut_with(chat_id, agent_id, |a| {
            if let Some(TimelineItem::Assistant { thinking_collapsed, .. }) = a.timeline.get_mut(item_idx) {
                *thinking_collapsed = !*thinking_collapsed;
            }
        });
    }

    pub fn toggle_tool_collapsed(&self, chat_id: &str, agent_id: &str, item_idx: usize, tool_idx: usize) {
        self.find_agent_mut_with(chat_id, agent_id, |a| {
            if let Some(TimelineItem::Assistant { tools, .. }) = a.timeline.get_mut(item_idx)
                && let Some(t) = tools.get_mut(tool_idx)
            {
                t.collapsed = !t.collapsed;
            }
        });
    }

    pub fn stop_agent(&self, chat_id: &str, agent_id: &str) {
        if let Some(tx) = self.cancels.lock().unwrap().remove(agent_id) {
            let _ = tx.send(true);
        }
        self.find_agent_mut_with(chat_id, agent_id, |a| {
            if a.status.is_active() {
                let now = Local::now();
                a.status = AgentStatus::Stopped;
                a.run_finished_at = Some(now);
                a.last_activity = format!("Stopped by user at step {}", a.step_count);
                if let Some(TimelineItem::Assistant { streaming, duration_secs, timestamp, .. }) = a.timeline.last_mut() {
                    *streaming = false;
                    *duration_secs = Some((now - *timestamp).num_milliseconds().max(0) as f32 / 1000.0);
                }
            }
        });
    }

    pub fn resolve_approval(&self, tool_call_id: &str, approved: bool) {
        if let Some((_, tx)) = self.approvals.lock().unwrap().remove(tool_call_id) {
            let _ = tx.send(approved);
            self.logs.info("agent", format!("Tool {tool_call_id} {}", if approved { "APPROVED" } else { "DENIED" }));
        }
    }

    /// Delivers the user's selected option or custom answer to an interactive `ask_user` card:
    /// - Marks the card answered in the timeline;
    /// - If the agent is blocked waiting, wakes it immediately;
    /// - If the agent is currently running unambiguous work in parallel, delivers the answer into
    ///   its mid-run inbox so it picks it up cleanly on the very next step;
    /// - If the agent already finished the unambiguous part, immediately launches a continuation turn!
    pub fn answer_question(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        question_id: &str,
        answer: String,
        settings: RunSettings,
    ) -> bool {
        let clean = answer.trim().to_string();
        if clean.is_empty() {
            return false;
        }
        let found = {
            let mut chats = self.chats.lock().unwrap();
            let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id) else {
                return false;
            };
            let mut target: Option<(String, String, bool)> = None;
            for ag in &mut chat.agents {
                for item in &mut ag.timeline {
                    if let TimelineItem::Question(card) = item
                        && card.id == question_id
                    {
                        card.answered = Some(clean.clone());
                        target = Some((ag.id.clone(), card.question.clone(), ag.status.is_active()));
                        break;
                    }
                }
                if target.is_some() {
                    break;
                }
            }
            target
        };

        let Some((agent_id, question_text, is_active)) = found else {
            return false;
        };
        self.logs.info("chat", format!("User answered question `{question_id}`: {clean}"));
        self.save_persisted_chats();

        // 1. If the agent used `blocking: true`, wake its oneshot directly
        if let Some((_, tx)) = self.question_waiters.lock().unwrap().remove(question_id) {
            let _ = tx.send(clean);
            return true;
        }

        let formatted = format!(
            "[User answered your question \"{question_text}\": \"{clean}\"]. Please apply this choice now."
        );
        // 2. If the agent is currently busy executing parallel work, drop the answer into its live inbox
        if is_active {
            self.pending_answers
                .lock()
                .unwrap()
                .entry(agent_id)
                .or_default()
                .push(formatted);
            return true;
        }
        // 3. Otherwise the agent already finished the clear work — resume/continue with the user's answer!
        self.send_user_message(rt, chat_id.to_string(), agent_id, formatted, settings);
        true
    }

    /// Launches a fast conversational response in parallel (via a dedicated `Chat Advisor` agent)
    /// so the user can chat, ask opinions, or discuss design while coding agents keep executing!
    pub fn send_parallel_chat_discussion(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        message: String,
        settings: RunSettings,
    ) -> Option<String> {
        let advisor_id = {
            let mut chats = self.chats.lock().unwrap();
            let chat = chats.iter_mut().find(|c| c.id == chat_id)?;
            if let Some(existing) = chat.agents.iter().find(|a| a.role == "Chat Advisor") {
                existing.id.clone()
            } else {
                let mut adv = AgentSession::new("Chat Advisor", ThinkingMode::Low, ExecutionPolicy::AskOnly);
                adv.spawned_in_turn = chat.last_turn.as_ref().map(|t| t.turn_id).unwrap_or(0);
                let id = adv.id.clone();
                chat.agents.push(adv);
                id
            }
        };
        self.send_user_message(rt, chat_id.to_string(), advisor_id.clone(), message, settings);
        Some(advisor_id)
    }

}

fn roles_match(existing_role: &str, target_role: &str) -> bool {
    let a = existing_role.trim().to_lowercase();
    let b = target_role.trim().to_lowercase();
    if a == b {
        return true;
    }
    let tok_a: Vec<&str> = a.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 2).collect();
    let tok_b: Vec<&str> = b.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 2).collect();
    // Ignore generic job title nouns so e.g. `Brand & Visual Designer` and `UI/UX Designer`
    // are ALWAYS kept as separate specialists instead of colliding on the word `designer`!
    const GENERIC_NOUNS: &[&str] = &[
        "agent", "engineer", "specialist", "lead", "designer", "developer", "manager",
        "architect", "writer", "analyst", "owner", "director", "senior", "staff",
        "principal", "head", "chief", "and",
    ];
    let spec_a: Vec<&str> = tok_a.into_iter().filter(|w| !GENERIC_NOUNS.contains(w)).collect();
    let spec_b: Vec<&str> = tok_b.into_iter().filter(|w| !GENERIC_NOUNS.contains(w)).collect();
    if spec_a.is_empty() || spec_b.is_empty() {
        return false;
    }
    spec_b.iter().any(|w| spec_a.contains(w))
}
