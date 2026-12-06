//! Goal dispatch, per-chat execution queue, edit-last-message restart, and resumable runs.

use crate::chat::{LastTurnMeta, QueuedTask};
use crate::fleet::AgentFleet;
use crate::planner::default_swarm_roles;
use crate::types::{
    AgentSession, AgentStatus, ExecutionPolicy, PromptAttachment, RunSettings, SpawnStrategy,
    TimelineItem,
};
use chrono::Local;
use colibri_ide_core::ThinkingMode;

impl AgentFleet {
    #[allow(clippy::too_many_arguments)]
    pub fn dispatch_goal(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: String,
        selected_agent_id: String,
        prompt: String,
        strategy: SpawnStrategy,
        fixed_count: usize,
        default_thinking: ThinkingMode,
        policy: ExecutionPolicy,
        settings: RunSettings,
    ) {
        // Record turn metadata so editing the last user message can cleanly abort & restart all related agents
        {
            let mut chats = self.chats.lock().unwrap();
            if let Some(c) = chats.iter_mut().find(|c| c.id == chat_id) {
                let next_turn = c.last_turn.as_ref().map(|t| t.turn_id + 1).unwrap_or(1);
                c.last_turn = Some(LastTurnMeta {
                    turn_id: next_turn,
                    lead_agent_id: selected_agent_id.clone(),
                    strategy,
                    fixed_count,
                    thinking: default_thinking,
                    policy,
                });
            }
        }
        // Trigger async LLM chat-title generation on the first prompt if user didn't manually rename!
        self.maybe_spawn_llm_chat_title(rt, &chat_id, &prompt, &settings);

        // In Chat Only (`AskOnly`) mode, always run a clean direct response without spawning a multi-agent tool swarm
        if policy == ExecutionPolicy::AskOnly {
            self.find_agent_mut_with(&chat_id, &selected_agent_id, |a| {
                a.thinking_mode = default_thinking;
                a.policy = ExecutionPolicy::AskOnly;
            });
            self.send_user_message(rt, chat_id, selected_agent_id, prompt, settings);
            return;
        }

        match strategy {
            SpawnStrategy::Single => {
                self.find_agent_mut_with(&chat_id, &selected_agent_id, |a| {
                    a.thinking_mode = default_thinking;
                    a.policy = policy;
                });
                self.send_user_message(rt, chat_id, selected_agent_id, prompt, settings);
            }
            SpawnStrategy::FixedCount => {
                let count = self.effective_agent_cap(settings.provider, fixed_count);
                self.logs.info("swarm", format!("Launching fixed fleet of {count} agents inside chat {chat_id}"));
                if let Some(c) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
                    c.maybe_auto_title(&prompt);
                    if let Some(lead) = c.agents.iter_mut().find(|a| a.id == selected_agent_id) {
                        lead.timeline.push(TimelineItem::User {
                            text: prompt.clone(),
                            screen_note: None,
                            delegated_by: None,
                            timestamp: Local::now(),
                        });
                    }
                }
                for (idx, (role, mode, focus)) in default_swarm_roles(count, default_thinking).into_iter().enumerate() {
                    let target_aid = if idx == 0 {
                        self.find_agent_mut_with(&chat_id, &selected_agent_id, |a| {
                            a.role = role.clone();
                            a.thinking_mode = mode;
                            a.policy = policy;
                        });
                        selected_agent_id.clone()
                    } else if let Some((existing_id, _, _)) = self.ensure_specialist_in_chat(
                        &chat_id,
                        Some(&selected_agent_id),
                        &role,
                        mode,
                        policy,
                    ) {
                        self.set_agent_thinking(&chat_id, &existing_id, mode);
                        self.set_agent_policy(&chat_id, &existing_id, policy);
                        existing_id
                    } else {
                        match self.create_agent_in_chat(&chat_id, role.clone(), mode, policy) {
                            Some(id) => id,
                            None => continue,
                        }
                    };
                    let p = format!("Mission Goal:\n{prompt}\n\nRole: {role}\nFocus: {focus}");
                    self.send_delegated_task(
                        rt,
                        chat_id.clone(),
                        target_aid,
                        "Orchestrator".to_string(),
                        p,
                        settings.clone(),
                    );
                }
            }
            SpawnStrategy::AutoScale => {
                let fleet = self.clone();
                let handle = rt.clone();
                rt.spawn(async move {
                    fleet
                        .run_auto_scale(handle, chat_id, selected_agent_id, prompt, default_thinking, policy, settings)
                        .await;
                });
            }
        }
    }

    /// Adds a task to the chat's visible execution queue so agents don't overload the local model.
    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_task(
        &self,
        chat_id: &str,
        agent_id: String,
        prompt: String,
        strategy: SpawnStrategy,
        fixed_count: usize,
        thinking: ThinkingMode,
        policy: ExecutionPolicy,
    ) -> Option<String> {
        self.enqueue_task_with_attachments(
            chat_id,
            agent_id,
            prompt,
            strategy,
            fixed_count,
            thinking,
            policy,
            Vec::new(),
        )
    }

    /// Adds a task (including any attached images/files) to the chat's visible execution queue.
    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_task_with_attachments(
        &self,
        chat_id: &str,
        agent_id: String,
        prompt: String,
        strategy: SpawnStrategy,
        fixed_count: usize,
        thinking: ThinkingMode,
        policy: ExecutionPolicy,
        attachments: Vec<PromptAttachment>,
    ) -> Option<String> {
        let tid = uuid::Uuid::new_v4().to_string()[..8].to_string();
        let task = QueuedTask {
            id: tid.clone(),
            prompt,
            agent_id,
            strategy,
            fixed_count,
            thinking,
            policy,
            attachments,
            created_at: Local::now(),
        };
        let mut chats = self.chats.lock().unwrap();
        let chat = chats.iter_mut().find(|c| c.id == chat_id)?;
        chat.task_queue.push(task);
        drop(chats);
        self.logs.info("chat", format!("Queued task `{tid}` in chat {chat_id}"));
        self.save_persisted_chats();
        Some(tid)
    }

    pub fn remove_queued_task(&self, chat_id: &str, task_id: &str) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            chat.task_queue.retain(|t| t.id != task_id);
        }
        self.save_persisted_chats();
    }

    /// Immediately removes `task_id` from the queue and launches it now (triggered by the `Send Now` button).
    pub fn run_queued_task_now(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        task_id: &str,
        mut settings: RunSettings,
    ) -> bool {
        let task = {
            let mut chats = self.chats.lock().unwrap();
            let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id) else { return false };
            let Some(pos) = chat.task_queue.iter().position(|t| t.id == task_id) else { return false };
            chat.task_queue.remove(pos)
        };
        settings.attachments = task.attachments;
        self.save_persisted_chats();
        self.dispatch_goal(
            rt,
            chat_id.to_string(),
            task.agent_id,
            task.prompt,
            task.strategy,
            task.fixed_count,
            task.thinking,
            task.policy,
            settings,
        );
        true
    }

    /// Auto-drains the next queued task when all active agents in `chat_id` have finished.
    pub(crate) fn maybe_drain_next_queued_task(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        mut settings: RunSettings,
    ) {
        let next = {
            let mut chats = self.chats.lock().unwrap();
            let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id) else { return };
            if chat.active_agent_count() > 0 || chat.task_queue.is_empty() {
                return;
            }
            chat.task_queue.remove(0)
        };
        settings.attachments = next.attachments;
        self.save_persisted_chats();
        self.logs.info("chat", format!("Auto-starting next queued task `{}` in chat {chat_id}", next.id));
        self.dispatch_goal(
            rt,
            chat_id.to_string(),
            next.agent_id,
            next.prompt,
            next.strategy,
            next.fixed_count,
            next.thinking,
            next.policy,
            settings,
        );
    }

    /// Edits the last user message in `chat_id`:
    /// 1) Immediately stops all in-flight agents & subprocesses in the chat.
    /// 2) Removes worker agents spawned for the aborted turn and rewinds the lead agent's
    ///    `timeline` + `api_messages` back before that last user message.
    /// 3) Restarts execution with `new_prompt` using the turn's strategy so all related agents
    ///    run cleanly against the edited request.
    pub fn edit_last_user_message(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        new_prompt: String,
        settings: RunSettings,
    ) -> bool {
        let trimmed = new_prompt.trim().to_string();
        if trimmed.is_empty() {
            return false;
        }
        // 1. Abort all active streams, approvals, and child processes for this chat
        self.stop_chat(chat_id);

        // 2. Remove agents spawned for the aborted turn and rewind lead agent's history
        let restart_meta = {
            let mut chats = self.chats.lock().unwrap();
            let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id) else {
                return false;
            };
            let meta = chat.last_turn.clone().unwrap_or_else(|| {
                let lead = chat.selected_agent();
                LastTurnMeta {
                    turn_id: 0,
                    lead_agent_id: chat.selected_agent_id.clone(),
                    strategy: SpawnStrategy::Single,
                    fixed_count: 1,
                    thinking: lead.map(|a| a.thinking_mode).unwrap_or(ThinkingMode::High),
                    policy: lead.map(|a| a.policy).unwrap_or(ExecutionPolicy::Auto),
                }
            });

            if meta.turn_id > 0 {
                chat.agents
                    .retain(|a| a.id == meta.lead_agent_id || a.spawned_in_turn != meta.turn_id);
            }
            let lead_idx = chat
                .agents
                .iter()
                .position(|a| a.id == meta.lead_agent_id)
                .unwrap_or(0);
            if let Some(lead) = chat.agents.get_mut(lead_idx)
            {
                if let Some(pos) = lead
                    .timeline
                    .iter()
                    .rposition(|it| matches!(it, TimelineItem::User { delegated_by: None, .. }))
                {
                    lead.timeline.truncate(pos);
                }
                if let Some(pos) = lead
                    .api_messages
                    .iter()
                    .rposition(|m| m.get("role").and_then(|r| r.as_str()) == Some("user"))
                {
                    lead.api_messages.truncate(pos);
                }
                lead.status = AgentStatus::Idle;
                lead.last_error = None;
                lead.last_activity = "Restarting with edited prompt...".to_string();
                chat.selected_agent_id = lead.id.clone();
            }
            meta
        };

        self.logs.info("chat", format!("Edited last user message in chat {chat_id} — restarting related agents"));
        self.save_persisted_chats();

        // 3. Re-dispatch with the edited prompt
        self.dispatch_goal(
            rt,
            chat_id.to_string(),
            restart_meta.lead_agent_id,
            trimmed,
            restart_meta.strategy,
            restart_meta.fixed_count,
            restart_meta.thinking,
            restart_meta.policy,
            settings,
        );
        true
    }

    pub fn send_user_message(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: String,
        agent_id: String,
        prompt: String,
        settings: RunSettings,
    ) {
        self.maybe_spawn_llm_chat_title(rt, &chat_id, &prompt, &settings);
        let fleet = self.clone();
        let handle = rt.clone();
        rt.spawn(async move {
            fleet
                .run_agent_loop(handle, chat_id, agent_id, Some(prompt), None, settings)
                .await;
        });
    }

    /// Dispatches an internal delegated task from `from_role` (e.g. `Orchestrator`) to a worker agent.
    /// Marked with `delegated_by = Some(from_role)` so General Chat never displays internal worker
    /// prompts as fake `YOU` user bubbles!
    pub fn send_delegated_task(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: String,
        agent_id: String,
        from_role: String,
        prompt: String,
        settings: RunSettings,
    ) {
        let fleet = self.clone();
        let handle = rt.clone();
        rt.spawn(async move {
            fleet
                .run_agent_loop(handle, chat_id, agent_id, Some(prompt), Some(from_role), settings)
                .await;
        });
    }

    /// Resumes an interrupted (`Error` or `Stopped`) agent cleanly from the exact step where it stopped,
    /// keeping its existing `api_messages` and tool history intact.
    pub fn resume_agent(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: String,
        agent_id: String,
        settings: RunSettings,
    ) {
        let can = self
            .get_chat(&chat_id)
            .and_then(|c| c.agents.into_iter().find(|a| a.id == agent_id))
            .is_some_and(|a| a.can_resume());
        if !can {
            return;
        }
        let fleet = self.clone();
        let handle = rt.clone();
        rt.spawn(async move {
            fleet
                .run_agent_loop(handle, chat_id, agent_id, None, None, settings)
                .await;
        });
    }

    /// Resumes every interrupted (`Error` or `Stopped`) agent in `chat_id` sequentially through the KV-slot queue.
    pub fn resume_interrupted_in_chat(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        settings: RunSettings,
    ) -> usize {
        let targets: Vec<String> = self
            .get_chat(chat_id)
            .map(|c| {
                c.agents
                    .into_iter()
                    .filter(AgentSession::can_resume)
                    .map(|a| a.id)
                    .collect()
            })
            .unwrap_or_default();
        let count = targets.len();
        for aid in targets {
            self.resume_agent(rt, chat_id.to_string(), aid, settings.clone());
        }
        count
    }

}
