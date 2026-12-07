//! Native agent-coordination tool handlers (`update_steps`, `update_focus`, `ask_user`,
//! `delegate_task`, `post_team_message`, `consult_agent`).

use crate::context::parse_json_tolerant;
use crate::fleet::AgentFleet;
use crate::planner::build_system_prompt;
use crate::roster::{ORCHESTRATOR_ROLE, build_active_team_and_board_context};
use crate::tools::{DelegateTaskRequest, ToolOutput};
use crate::types::{
    AgentStatus, AgentStep, ExecutionPolicy, RunSettings, StepStatus, TeamMessageKind,
    TimelineItem, ToolRunStatus, UserQuestionCard,
};
use chrono::Local;
use colibri_ide_core::{ThinkingMode, truncate_str};
use colibri_ide_runtime::audio::SoundEvent;
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};

impl AgentFleet {
    pub(super) fn handle_update_steps_tool(&self, chat_id: &str, agent_id: &str, raw_args: &str) -> ToolOutput {
        let args = parse_json_tolerant(raw_args).unwrap_or_else(|_| json!({}));
        let Some(arr) = args.get("steps").and_then(Value::as_array) else {
            return ToolOutput { ok: false, output: "Missing `steps` array".into(), diff: None, touched_file: None, spawn_request: None };
        };
        let parsed_raw: Vec<(String, StepStatus)> = arr
            .iter()
            .filter_map(|item| {
                let title = item.get("title")?.as_str()?.trim().to_string();
                let status = item.get("status").and_then(Value::as_str).map(StepStatus::from_str_loose).unwrap_or(StepStatus::Pending);
                (!title.is_empty()).then_some((title, status))
            })
            .take(12)
            .collect();
        let n = parsed_raw.len();
        let now = Local::now();
        self.find_agent_mut_with(chat_id, agent_id, |s| {
            let prev = std::mem::take(&mut s.steps);
            s.steps = parsed_raw
                .into_iter()
                .map(|(title, status)| {
                    let old = prev.iter().find(|p| p.title == title);
                    let started_at = match (old.and_then(|p| p.started_at), status) {
                        (Some(t0), _) => Some(t0),
                        (None, StepStatus::InProgress | StepStatus::Done | StepStatus::Failed) => Some(now),
                        (None, StepStatus::Pending) => None,
                    };
                    let finished_at = match status {
                        StepStatus::Done | StepStatus::Failed => old.and_then(|p| p.finished_at).or(Some(now)),
                        StepStatus::Pending | StepStatus::InProgress => None,
                    };
                    AgentStep {
                        title,
                        status,
                        started_at,
                        finished_at,
                    }
                })
                .collect();
        });
        ToolOutput { ok: true, output: format!("Updated live checklist ({n} steps)"), diff: None, touched_file: None, spawn_request: None }
    }

    pub(super) fn handle_update_focus_tool(&self, chat_id: &str, agent_id: &str, raw_args: &str) -> ToolOutput {
        let args = parse_json_tolerant(raw_args).unwrap_or_else(|_| json!({}));
        let focus = args.get("focus").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if focus.is_empty() {
            return ToolOutput { ok: false, output: "Missing `focus` string".into(), diff: None, touched_file: None, spawn_request: None };
        }
        self.find_agent_mut_with(chat_id, agent_id, |s| {
            s.current_focus = focus.clone();
            s.last_activity = focus.clone();
        });
        ToolOutput { ok: true, output: format!("Focus updated: {focus}"), diff: None, touched_file: None, spawn_request: None }
    }

    pub(super) async fn handle_ask_user_tool(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        agent_id: &str,
        raw_args: &str,
    ) -> ToolOutput {
        let args = parse_json_tolerant(raw_args).unwrap_or_else(|_| json!({}));
        let Some(question) = args.get("question").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput { ok: false, output: "Missing required `question`".into(), diff: None, touched_file: None, spawn_request: None };
        };
        let recommendation = args
            .get("recommendation")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let options: Vec<String> = args
            .get("options")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default();
        let allow_custom = args.get("allow_custom").and_then(Value::as_bool).unwrap_or(true);
        let blocking = args.get("blocking").and_then(Value::as_bool).unwrap_or(false);

        let qid = format!("q-{}", &uuid::Uuid::new_v4().to_string()[..8]);
        let card = UserQuestionCard {
            id: qid.clone(),
            agent_id: agent_id.to_string(),
            question: question.to_string(),
            recommendation,
            options,
            allow_custom,
            answered: None,
            timestamp: Local::now(),
        };
        self.find_agent_mut_with(chat_id, agent_id, |s| {
            s.timeline.push(TimelineItem::Question(card));
        });
        self.audio.notify_async(rt, SoundEvent::ApprovalNeeded);
        self.save_persisted_chats();

        if blocking {
            let (tx, rx) = oneshot::channel();
            self.question_waiters
                .lock()
                .unwrap()
                .insert(qid.clone(), (chat_id.to_string(), tx));
            self.find_agent_mut_with(chat_id, agent_id, |s| {
                s.status = AgentStatus::AwaitingApproval;
                s.last_activity = format!("Waiting for your choice: {}", truncate_str(question, 42));
            });
            match rx.await {
                Ok(ans) => ToolOutput {
                    ok: true,
                    output: format!("User answered `{question}`: {ans}"),
                    diff: None,
                    touched_file: None,
                    spawn_request: None,
                },
                Err(_) => ToolOutput {
                    ok: false,
                    output: "Question cancelled before user answered.".into(),
                    diff: None,
                    touched_file: None,
                    spawn_request: None,
                },
            }
        } else {
            ToolOutput {
                ok: true,
                output: format!(
                    "Interactive choice card `{qid}` posted to chat (NON-BLOCKING). Immediately proceed with all unambiguous work now — you will receive the user's choice automatically as soon as they click an option or type a custom answer."
                ),
                diff: None,
                touched_file: None,
                spawn_request: None,
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_delegate_task_tool(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        from_agent_id: &str,
        raw_args: &str,
        default_thinking: ThinkingMode,
        policy: ExecutionPolicy,
        settings: RunSettings,
    ) -> ToolOutput {
        let args = parse_json_tolerant(raw_args).unwrap_or_else(|_| json!({}));
        let Some(target_role) = args.get("target_role").and_then(Value::as_str) else {
            return ToolOutput { ok: false, output: "Missing `target_role`".into(), diff: None, touched_file: None, spawn_request: None };
        };
        let Some(prompt) = args.get("prompt").and_then(Value::as_str) else {
            return ToolOutput { ok: false, output: "Missing `prompt`".into(), diff: None, touched_file: None, spawn_request: None };
        };
        let reason = args.get("reason").and_then(Value::as_str).unwrap_or("").to_string();
        let thinking_mode = args.get("thinking_mode").and_then(Value::as_str).map(str::to_string);
        let owned_files: Vec<String> = args
            .get("owned_files")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let req = DelegateTaskRequest {
            target_role: target_role.to_string(),
            prompt: prompt.to_string(),
            reason,
            thinking_mode,
            owned_files,
        };
        match self.delegate_task_in_chat(rt, chat_id, from_agent_id, req, default_thinking, policy, settings) {
            Some((tid, role, created)) => ToolOutput {
                ok: true,
                output: format!(
                    "Task delegated to `{role}` (agent `{tid}`, {}). They are now executing it in parallel.",
                    if created { "recruited on-demand from Company Directory" } else { "existing matching colleague" }
                ),
                diff: None,
                touched_file: None,
                spawn_request: None,
            },
            None => ToolOutput {
                ok: false,
                output: "Delegation skipped: either that specialist is already actively executing a task, or the local model's kv_slots / RAM parallel agent limit has been reached. Do NOT re-delegate — complete the step yourself or wait for active workers to finish.".into(),
                diff: None,
                touched_file: None,
                spawn_request: None,
            },
        }
    }

    pub(super) fn handle_post_team_message_tool(&self, chat_id: &str, from_agent_id: &str, raw_args: &str) -> ToolOutput {
        let args = parse_json_tolerant(raw_args).unwrap_or_else(|_| json!({}));
        let Some(message) = args.get("message").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput { ok: false, output: "Missing `message`".into(), diff: None, touched_file: None, spawn_request: None };
        };
        let to_role = args.get("to_role").and_then(Value::as_str).unwrap_or("all");
        let kind = args
            .get("kind")
            .and_then(Value::as_str)
            .map(TeamMessageKind::from_str_loose)
            .unwrap_or(TeamMessageKind::Proposal);
        match self.post_team_board_message(chat_id, from_agent_id, to_role, kind, message) {
            Some(m) => ToolOutput {
                ok: true,
                output: format!("Posted [{}] message to `{}` on Team Discussion Board.", m.kind.label(), m.to_role),
                diff: None,
                touched_file: None,
                spawn_request: None,
            },
            None => ToolOutput { ok: false, output: "Failed posting team message".into(), diff: None, touched_file: None, spawn_request: None },
        }
    }

    pub(super) fn handle_read_team_board_tool(&self, chat_id: &str, raw_args: &str) -> ToolOutput {
        let args = parse_json_tolerant(raw_args).unwrap_or_else(|_| json!({}));
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(20)
            .clamp(1, 50) as usize;
        let Some(chat) = self.get_chat(chat_id) else {
            return ToolOutput {
                ok: false,
                output: "Chat not found".into(),
                diff: None,
                touched_file: None,
                spawn_request: None,
            };
        };

        let mut lines = Vec::new();
        let roster_summary: Vec<String> = chat
            .agents
            .iter()
            .map(|a| format!("{} ({})", a.role, a.status.label()))
            .collect();
        lines.push(format!(
            "Active specialists ({}): {}",
            chat.agents.len(),
            if roster_summary.is_empty() {
                "none".to_string()
            } else {
                roster_summary.join(", ")
            }
        ));
        if chat.team_board.is_empty() {
            lines.push("Team Discussion Board is currently empty.".to_string());
        } else {
            lines.push(format!("Recent Team Discussion Board messages (latest {limit}):"));
            let start = chat.team_board.len().saturating_sub(limit);
            for m in &chat.team_board[start..] {
                lines.push(format!(
                    "- [{} {} -> {} ({})]: {}",
                    m.timestamp.format("%H:%M:%S"),
                    m.from_role,
                    m.to_role,
                    m.kind.label(),
                    m.content
                ));
            }
        }
        ToolOutput {
            ok: true,
            output: lines.join("\n"),
            diff: None,
            touched_file: None,
            spawn_request: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn handle_consult_agent_tool(
        &self,
        chat_id: &str,
        from_agent_id: &str,
        raw_args: &str,
        default_thinking: ThinkingMode,
        policy: ExecutionPolicy,
        settings: RunSettings,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> ToolOutput {
        let args = parse_json_tolerant(raw_args).unwrap_or_else(|_| json!({}));
        let Some(target_role) = args.get("target_role").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput { ok: false, output: "Missing `target_role`".into(), diff: None, touched_file: None, spawn_request: None };
        };
        let Some(question) = args.get("question").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput { ok: false, output: "Missing `question`".into(), diff: None, touched_file: None, spawn_request: None };
        };
        let extra_ctx = args.get("context").and_then(Value::as_str).unwrap_or("").trim();

        let Some((colleague_id, resolved_role, _created)) =
            self.ensure_specialist_in_chat(chat_id, Some(from_agent_id), target_role, default_thinking, policy)
        else {
            return ToolOutput { ok: false, output: "Could not recruit target specialist".into(), diff: None, touched_file: None, spawn_request: None };
        };

        let from_role = self
            .get_chat(chat_id)
            .and_then(|c| c.agents.into_iter().find(|a| a.id == from_agent_id))
            .map(|a| a.role)
            .unwrap_or_else(|| ORCHESTRATOR_ROLE.to_string());

        // Record the outgoing question on the Team Discussion Board
        self.post_team_board_message(
            chat_id,
            from_agent_id,
            &resolved_role,
            TeamMessageKind::Question,
            question,
        );

        let board_ctx = self
            .get_chat(chat_id)
            .map(|c| build_active_team_and_board_context(&c.agents, &colleague_id, &c.team_board))
            .unwrap_or_default();

        let sys = build_system_prompt(&resolved_role, &settings.workspace, ExecutionPolicy::AskOnly, &[]);
        let user_q = if extra_ctx.is_empty() {
            format!("Colleague `{from_role}` asks you for your specialist input on the plan:\n{question}\n{board_ctx}\nReply concisely and concretely (bullet points, clear recommendation).")
        } else {
            format!("Colleague `{from_role}` asks you:\n{question}\n\nContext:\n{extra_ctx}\n{board_ctx}\nReply concisely and concretely.")
        };

        if settings.base_url.trim().is_empty() {
            let reply = format!("[{resolved_role} offline stub] Noted question from {from_role}.");
            self.post_team_board_message(chat_id, &colleague_id, &from_role, TeamMessageKind::Proposal, &reply);
            return ToolOutput { ok: true, output: format!("Reply from `{resolved_role}`:\n{reply}"), diff: None, touched_file: None, spawn_request: None };
        }

        self.find_agent_mut_with(chat_id, &colleague_id, |s| {
            s.status = AgentStatus::Thinking;
            s.last_activity = format!("Consulting with {from_role}...");
        });
        let Some(_permit) = self.acquire_slot_cancellable(cancel_rx).await else {
            return ToolOutput { ok: false, output: "Consultation cancelled.".into(), diff: None, touched_file: None, spawn_request: None };
        };
        let msgs = vec![
            json!({"role": "system", "content": sys}),
            json!({"role": "user", "content": user_q}),
        ];
        let consult_thinking = if default_thinking == ThinkingMode::Off {
            ThinkingMode::Off
        } else {
            ThinkingMode::Low
        };
        let res = self
            .client
            .stream_chat_completion_for_provider(
                settings.provider,
                &settings.base_url,
                &settings.api_key,
                &settings.model_id,
                &msgs,
                None,
                consult_thinking,
                0.3,
                Some(650),
                cancel_rx.clone(),
                |_| {},
            )
            .await;
        drop(_permit);

        self.find_agent_mut_with(chat_id, &colleague_id, |s| {
            s.status = AgentStatus::Idle;
            s.last_activity = format!("Consulted with {from_role}");
        });

        match res {
            Ok(done) => {
                let reply = done.content.trim().to_string();
                self.post_team_board_message(
                    chat_id,
                    &colleague_id,
                    &from_role,
                    TeamMessageKind::Proposal,
                    &reply,
                );
                ToolOutput {
                    ok: true,
                    output: format!("Specialist `{resolved_role}` replied:\n{reply}"),
                    diff: None,
                    touched_file: None,
                    spawn_request: None,
                }
            }
            Err(e) => ToolOutput {
                ok: false,
                output: format!("Failed consulting `{resolved_role}`: {e}"),
                diff: None,
                touched_file: None,
                spawn_request: None,
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_denied_tool(
        &self,
        chat_id: &str,
        agent_id: &str,
        turn_idx: usize,
        tc_idx: usize,
        tc_id: &str,
        tc_name: &str,
        reason: String,
    ) {
        self.find_agent_mut_with(chat_id, agent_id, |s| {
            if let Some(TimelineItem::Assistant { tools, .. }) = s.timeline.get_mut(turn_idx)
                && let Some(card) = tools.get_mut(tc_idx)
            {
                card.status = ToolRunStatus::Denied;
                card.output = reason.clone();
            }
            s.api_messages.push(json!({ "role": "tool", "tool_call_id": tc_id, "name": tc_name, "content": reason }));
        });
    }
}
