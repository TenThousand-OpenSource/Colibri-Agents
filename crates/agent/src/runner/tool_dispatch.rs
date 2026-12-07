//! Tool call dispatch loop for a single agent step: Plan Mode read-only guard, security hooks,
//! human approval gate, native coordination tools, workspace diff recording, and timeline updates.

use super::stream_apply::count_diff_lines;
use crate::fleet::AgentFleet;
use crate::hooks::{PermissionDecision, SecurityAndHooksConfig};
use crate::tools::{SpawnAgentRequest, ToolExecutor};
use crate::types::{
    AgentStatus, ExecutionPolicy, ModifiedFileRecord, RunSettings, TimelineItem, ToolRunStatus,
};
use chrono::Local;
use colibri_ide_core::{ThinkingMode, ToolCall};
use colibri_ide_runtime::audio::SoundEvent;
use serde_json::{Value, json};
use std::collections::HashSet;
use tokio::sync::{oneshot, watch};

impl AgentFleet {
    /// Executes all tool calls emitted in a single LLM turn.
    /// Returns `false` if cancelled mid-execution.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_step_tool_calls(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: &str,
        agent_id: &str,
        role: &str,
        turn_idx: usize,
        current_step: usize,
        step_thinking: ThinkingMode,
        policy: ExecutionPolicy,
        plan_mode: bool,
        sec_hooks: &SecurityAndHooksConfig,
        executor: &ToolExecutor,
        settings: &RunSettings,
        tool_calls: &[ToolCall],
        seen_readonly_calls: &mut HashSet<String>,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> bool {
        for (tc_idx, tc) in tool_calls.iter().enumerate() {
            if *cancel_rx.borrow() {
                return false;
            }

            if plan_mode && !ToolExecutor::is_read_only_tool(&tc.name) {
                let blocked = format!(
                    "Blocked `{}`: Plan Mode is active (read-only until user approves plan).",
                    tc.name
                );
                self.record_denied_tool(chat_id, agent_id, turn_idx, tc_idx, &tc.id, &tc.name, blocked);
                continue;
            }

            // Duplicate Tool Loop Guard: prevent agents from re-reading identical files/URLs
            // in an endless loop without modifying anything!
            if is_deduplicable_readonly_tool(&tc.name) {
                let key = canonical_tool_call_key(&tc.name, &tc.arguments);
                if !seen_readonly_calls.insert(key) {
                    let guard_msg = format!(
                        "[Loop Guard] You already executed `{}` with identical arguments earlier in this run (no file edits happened since). Do NOT re-read the same content — use what you already know and proceed directly to writing/editing or finishing your deliverable.",
                        tc.name
                    );
                    self.find_agent_mut_with(chat_id, agent_id, |s| {
                        if let Some(TimelineItem::Assistant { tools, .. }) = s.timeline.get_mut(turn_idx)
                            && let Some(card) = tools.get_mut(tc_idx)
                        {
                            card.status = ToolRunStatus::Done;
                            card.output = guard_msg.clone();
                            card.collapsed = true;
                        }
                        s.api_messages.push(json!({
                            "role": "tool",
                            "tool_call_id": tc.id,
                            "name": tc.name,
                            "content": guard_msg
                        }));
                        s.refresh_estimated_context_tokens();
                    });
                    continue;
                }
            } else if matches!(tc.name.as_str(), "write_file" | "edit_file" | "multi_edit" | "run_command") {
                // After any file mutation or shell command, allow fresh re-reads to verify changes!
                seen_readonly_calls.clear();
            }

            let perm = sec_hooks.evaluate_tool(&tc.name, &tc.arguments);
            if perm == PermissionDecision::Deny {
                let blocked = format!("Blocked `{}` by security deny-rule.", tc.name);
                self.record_denied_tool(chat_id, agent_id, turn_idx, tc_idx, &tc.id, &tc.name, blocked);
                continue;
            }

            let needs_approval = perm == PermissionDecision::Ask
                || (policy == ExecutionPolicy::Review && ToolExecutor::requires_approval(&tc.name));

            if needs_approval {
                let (tx, rx) = oneshot::channel();
                self.approvals
                    .lock()
                    .unwrap()
                    .insert(tc.id.clone(), (chat_id.to_string(), tx));
                self.find_agent_mut_with(chat_id, agent_id, |s| {
                    s.status = AgentStatus::AwaitingApproval;
                    s.last_activity = format!("Step {current_step}: Waiting approval for `{}`", tc.name);
                    if let Some(TimelineItem::Assistant { tools, .. }) = s.timeline.get_mut(turn_idx)
                        && let Some(card) = tools.get_mut(tc_idx)
                    {
                        card.status = ToolRunStatus::PendingApproval;
                    }
                });
                self.audio.notify_async(rt, SoundEvent::ApprovalNeeded);
                if !rx.await.unwrap_or(false) {
                    let deny = format!("User denied execution of `{}`.", tc.name);
                    self.record_denied_tool(chat_id, agent_id, turn_idx, tc_idx, &tc.id, &tc.name, deny);
                    continue;
                }
            }

            self.find_agent_mut_with(chat_id, agent_id, |s| {
                s.status = AgentStatus::RunningTool;
                s.last_activity = format!("Step {current_step}: Running `{}`...", tc.name);
                if s.current_focus.is_empty()
                    || s.current_focus.starts_with("Running `")
                    || s.current_focus.starts_with("Waiting for")
                {
                    s.current_focus = format!("Running `{}`", tc.name);
                }
                if let Some(TimelineItem::Assistant { tools, .. }) = s.timeline.get_mut(turn_idx)
                    && let Some(card) = tools.get_mut(tc_idx)
                {
                    card.status = ToolRunStatus::Running;
                }
            });

            let pre_edit_snapshot = if matches!(tc.name.as_str(), "write_file" | "edit_file" | "multi_edit") {
                crate::context::parse_json_tolerant(&tc.arguments)
                    .ok()
                    .and_then(|v| v.get("path").and_then(Value::as_str).map(str::to_string))
                    .map(|raw_p| {
                        let resolved = executor.resolve_path(&raw_p);
                        std::fs::read_to_string(&resolved).ok()
                    })
            } else {
                None
            };

            let out = if tc.name == "update_steps" {
                self.handle_update_steps_tool(chat_id, agent_id, &tc.arguments)
            } else if tc.name == "update_focus" {
                self.handle_update_focus_tool(chat_id, agent_id, &tc.arguments)
            } else if tc.name == "ask_user" {
                self.handle_ask_user_tool(rt, chat_id, agent_id, &tc.arguments).await
            } else if tc.name == "post_team_message" {
                self.handle_post_team_message_tool(chat_id, agent_id, &tc.arguments)
            } else if tc.name == "read_team_board" {
                self.handle_read_team_board_tool(chat_id, &tc.arguments)
            } else if tc.name == "consult_agent" {
                self.handle_consult_agent_tool(
                    chat_id,
                    agent_id,
                    &tc.arguments,
                    step_thinking,
                    policy,
                    settings.clone(),
                    cancel_rx,
                )
                .await
            } else if tc.name == "delegate_task" {
                self.handle_delegate_task_tool(
                    rt,
                    chat_id,
                    agent_id,
                    &tc.arguments,
                    step_thinking,
                    policy,
                    settings.clone(),
                )
            } else {
                let _ = sec_hooks.run_hooks("PreToolUse", &tc.name, &settings.workspace).await;
                let mut res = executor.execute(&tc.name, &tc.arguments).await;
                let post_notes = sec_hooks.run_hooks("PostToolUse", &tc.name, &settings.workspace).await;
                if !post_notes.is_empty() {
                    res.output.push('\n');
                    res.output.push_str(&post_notes.join("\n"));
                }
                res
            };

            if *cancel_rx.borrow() {
                return false;
            }
            if let Some(SpawnAgentRequest { role: sr, prompt: sp, thinking_mode: sm }) = out.spawn_request.clone() {
                let mode = if step_thinking == ThinkingMode::Off {
                    ThinkingMode::Off
                } else {
                    sm.as_deref()
                        .and_then(ThinkingMode::from_str_loose)
                        .unwrap_or(step_thinking)
                };
                if let Some(cid) = self.create_agent_in_chat(chat_id, sr, mode, policy) {
                    self.send_delegated_task(
                        rt,
                        chat_id.to_string(),
                        cid,
                        role.to_string(),
                        sp,
                        settings.clone(),
                    );
                }
            }
            if let (Some(diff), Some(path)) = (&out.diff, &out.touched_file)
                && let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id)
            {
                let (added, removed) = count_diff_lines(diff);
                let review_status = chat.diff_review_mode.evaluate_status(path, added, removed);
                chat.modified_files.push(ModifiedFileRecord {
                    id: format!("df-{}", &uuid::Uuid::new_v4().to_string()[..8]),
                    path: path.clone(),
                    diff: diff.clone(),
                    agent_role: role.to_string(),
                    previous_content: pre_edit_snapshot.flatten(),
                    review_status,
                    added_lines: added,
                    removed_lines: removed,
                    timestamp: Local::now(),
                });
            }
            self.find_agent_mut_with(chat_id, agent_id, |s| {
                if let Some(TimelineItem::Assistant { tools, .. }) = s.timeline.get_mut(turn_idx)
                    && let Some(card) = tools.get_mut(tc_idx)
                {
                    card.status = if out.ok { ToolRunStatus::Done } else { ToolRunStatus::Error };
                    card.output = out.output.clone();
                    card.diff = out.diff.clone();
                    card.touched_file = out.touched_file.clone();
                    card.collapsed = out.diff.is_none() && out.ok;
                }
                s.api_messages.push(json!({
                    "role": "tool",
                    "tool_call_id": tc.id,
                    "name": tc.name,
                    "content": out.output
                }));
                s.refresh_estimated_context_tokens();
            });
        }
        true
    }
}

fn is_deduplicable_readonly_tool(name: &str) -> bool {
    matches!(
        name,
        "read_file"
            | "outline_file"
            | "list_dir"
            | "find_files"
            | "grep_search"
            | "browser_navigate"
            | "web_search"
    )
}

fn canonical_tool_call_key(name: &str, raw_args: &str) -> String {
    let norm = crate::context::parse_json_tolerant(raw_args)
        .ok()
        .and_then(|v| serde_json::to_string(&v).ok())
        .unwrap_or_else(|| raw_args.trim().to_string());
    format!("{name}:{norm}")
}
