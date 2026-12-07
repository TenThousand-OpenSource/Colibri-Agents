mod builtin_tools;
mod dag_executor;
mod orchestrate;
mod setup;
mod stream_apply;
mod tool_dispatch;

pub use stream_apply::is_retryable_llm_error;

use crate::context::{compact_api_messages, estimate_messages_tokens, extract_fallback_tool_calls};
use crate::fleet::AgentFleet;
use crate::graph::GraphStage;
use crate::tools::ToolExecutor;
use crate::types::{
    AgentStatus, ExecutionPolicy, RunSettings, StepStatus, TimelineItem, ToolExecutionCard,
    ToolRunStatus,
};
use chrono::Local;
use colibri_ide_core::{ThinkingMode, TokenUsage, truncate_str};
use colibri_ide_runtime::audio::SoundEvent;
use serde_json::{Value, json};
use setup::PreparedTurn;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use stream_apply::{apply_stream_event, sleep_cancellable};
use tokio::sync::watch;

const MAX_AGENT_STEPS: usize = 24;
const AUTO_COMPACT_BUDGET_TOKENS: usize = 36_000;
const RETRY_BACKOFF_SECS: [u64; 5] = [2, 4, 8, 12, 15];

impl AgentFleet {
    pub(crate) async fn run_agent_loop(
        &self,
        rt: tokio::runtime::Handle,
        chat_id: String,
        agent_id: String,
        new_user_prompt: Option<String>,
        delegated_by: Option<String>,
        settings: RunSettings,
    ) {
        if let Some(prev) = self.cancels.lock().unwrap().remove(&agent_id) {
            let _ = prev.send(true);
        }
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        self.cancels.lock().unwrap().insert(agent_id.clone(), cancel_tx);

        let Some(PreparedTurn {
            role,
            _initial_thinking,
            policy,
            model_id,
            plan_mode,
            start_step,
            has_on_demand_skills,
            fast_casual_turn,
            sec_hooks,
            prompt_for_learning,
            skills_snap,
            prompt_hint,
        }) = self
            .prepare_agent_turn(&chat_id, &agent_id, new_user_prompt, delegated_by, &settings)
            .await
        else {
            return;
        };

        let write_lock = self.workspace_write_lock(&settings.workspace);
        let executor = ToolExecutor::new(
            settings.workspace.clone(),
            self.logs.clone(),
            self.screen.clone(),
            self.browser.clone(),
            self.terminal.clone(),
            Arc::new(Mutex::new(skills_snap)),
            write_lock,
        )
        .with_chat_id(chat_id.clone())
        .with_services(
            self.memory.clone(),
            self.audio.clone(),
            self.input.clone(),
            self.mobile.clone(),
            self.processes.clone(),
            self.checkpoints.clone(),
        );

        let tools_schema = if fast_casual_turn {
            // Instant direct reply for greetings/chitchat — zero tool schema overhead!
            None
        } else if policy == ExecutionPolicy::AskOnly {
            settings
                .web_research
                .then(ToolExecutor::web_research_only_definitions)
        } else {
            let mut defs = ToolExecutor::openai_tool_definitions_contextual(
                &role,
                &prompt_hint,
                !plan_mode,
                plan_mode,
                settings.web_research,
                settings.attach_screen,
            );
            if !has_on_demand_skills {
                defs.retain(|d| d.pointer("/function/name").and_then(Value::as_str) != Some("load_skill"));
            }
            // When a deterministic Task DAG is orchestrating this chat, hide ad-hoc `delegate_task`
            // and `spawn_agent` so workers never re-delegate or duplicate graph nodes!
            let dag_managed = self
                .get_chat(&chat_id)
                .is_some_and(|c| c.workflow.active_dag.as_ref().is_some_and(|d| d.is_active()));
            if dag_managed {
                defs.retain(|d| {
                    !matches!(
                        d.pointer("/function/name").and_then(Value::as_str),
                        Some("delegate_task" | "spawn_agent")
                    )
                });
            }
            Some(defs)
        };

        // Record exact exposed tool names on the worker context snapshot for live UI inspection
        let exposed_tool_names: Vec<String> = tools_schema
            .as_ref()
            .map(|defs| {
                defs.iter()
                    .filter_map(|d| d["function"]["name"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        self.find_agent_mut_with(&chat_id, &agent_id, |s| {
            if let Some(ref mut ctx) = s.last_context {
                ctx.tool_names = exposed_tool_names.clone();
                ctx.api_message_count = s.api_messages.len();
                ctx.est_prompt_tokens = estimate_messages_tokens(&s.api_messages);
            }
        });

        let mut seen_readonly_calls: HashSet<String> = HashSet::new();
        for local_step in 0..MAX_AGENT_STEPS {
            if *cancel_rx.borrow() {
                break;
            }
            // Drain any answers the user clicked on non-blocking `ask_user` cards while we were working!
            let arrived_answers: Vec<String> = self
                .pending_answers
                .lock()
                .unwrap()
                .remove(&agent_id)
                .unwrap_or_default();
            if !arrived_answers.is_empty() {
                self.find_agent_mut_with(&chat_id, &agent_id, |s| {
                    for ans in &arrived_answers {
                        s.api_messages.push(json!({ "role": "user", "content": ans }));
                    }
                    s.refresh_estimated_context_tokens();
                });
            }

            let current_step = start_step + local_step + 1;
            let Some((msgs_snap, turn_idx, step_thinking)) = self.find_agent_mut_with(&chat_id, &agent_id, |s| {
                if estimate_messages_tokens(&s.api_messages) > AUTO_COMPACT_BUDGET_TOKENS {
                    let (compacted, dropped) = compact_api_messages(&s.api_messages, AUTO_COMPACT_BUDGET_TOKENS, 8);
                    if dropped > 0 {
                        s.api_messages = compacted;
                        s.refresh_estimated_context_tokens();
                        s.timeline.push(TimelineItem::Notice {
                            text: format!("Auto-compacted {dropped} older step(s) to fit local context window."),
                            is_error: false,
                            timestamp: Local::now(),
                        });
                    }
                }
                let live_thinking = s.thinking_mode;
                s.step_count = current_step;
                s.status = AgentStatus::Queued;
                s.last_activity = format!("Step {current_step}: Waiting for Colibri slot...");
                s.timeline.push(TimelineItem::Assistant {
                    thinking: String::new(),
                    thinking_collapsed: false,
                    thinking_secs: 0.0,
                    content: String::new(),
                    tools: Vec::new(),
                    usage: TokenUsage::default(),
                    model_id: model_id.clone(),
                    thinking_mode: live_thinking,
                    streaming: false,
                    step_number: current_step,
                    duration_secs: None,
                    timestamp: Local::now(),
                });
                (s.api_messages.clone(), s.timeline.len() - 1, live_thinking)
            }) else {
                return;
            };

            // Automatic retry loop with KV-slot semaphore + cancellable exponential backoff for 429/queue_timeout!
            let mut attempt = 0usize;
            let mut completion = loop {
                if *cancel_rx.borrow() {
                    return;
                }
                let Some(slot_permit) = self.acquire_slot_cancellable(&mut cancel_rx).await else {
                    return;
                };

                self.find_agent_mut_with(&chat_id, &agent_id, |s| {
                    let now = Local::now();
                    if s.run_started_at.is_none() {
                        s.run_started_at = Some(now);
                    }
                    if step_thinking == ThinkingMode::Off {
                        s.status = AgentStatus::Streaming;
                        s.last_activity = format!("Step {current_step}: Generating (Thinking Off)...");
                    } else {
                        s.status = AgentStatus::Thinking;
                        s.last_activity = format!("Step {current_step}: Thinking ({})...", step_thinking.label());
                    }
                    if let Some(TimelineItem::Assistant { thinking, content, streaming, timestamp, .. }) = s.timeline.get_mut(turn_idx) {
                        thinking.clear();
                        content.clear();
                        *streaming = true;
                        *timestamp = now;
                    }
                });

                let step_start = Instant::now();
                let chats_cb = self.chats.clone();
                let mon_cb = self.monitor.clone();
                let cid_cb = chat_id.clone();
                let aid_cb = agent_id.clone();

                let res = self
                    .client
                    .stream_chat_completion_for_provider(
                        settings.provider,
                        &settings.base_url,
                        &settings.api_key,
                        &model_id,
                        &msgs_snap,
                        tools_schema.as_deref(),
                        step_thinking,
                        settings.temperature,
                        settings.max_tokens,
                        cancel_rx.clone(),
                        move |ev| apply_stream_event(&chats_cb, &mon_cb, &cid_cb, &aid_cb, turn_idx, current_step, step_start, ev),
                    )
                    .await;
                drop(slot_permit);

                match res {
                    Ok(c) => break c,
                    Err(err) => {
                        if err.contains("Cancelled") || *cancel_rx.borrow() {
                            self.find_agent_mut_with(&chat_id, &agent_id, |s| {
                                let now = Local::now();
                                if let Some(TimelineItem::Assistant { streaming, duration_secs, timestamp, .. }) = s.timeline.get_mut(turn_idx) {
                                    *streaming = false;
                                    *duration_secs = Some((now - *timestamp).num_milliseconds().max(0) as f32 / 1000.0);
                                }
                                s.status = AgentStatus::Stopped;
                                s.run_finished_at = Some(now);
                                s.last_activity = format!("Stopped at step {current_step}");
                            });
                            self.save_persisted_chats();
                            return;
                        }

                        if is_retryable_llm_error(&err) && attempt < RETRY_BACKOFF_SECS.len() {
                            let delay_s = RETRY_BACKOFF_SECS[attempt];
                            attempt += 1;
                            let msg = format!(
                                "Step {current_step}: Colibri busy (429/queue) — auto-retry #{attempt}/{} in {delay_s}s...",
                                RETRY_BACKOFF_SECS.len()
                            );
                            self.logs.warn("agent", format!("[{role}] {msg}"));
                            self.find_agent_mut_with(&chat_id, &agent_id, |s| {
                                s.status = AgentStatus::Queued;
                                s.last_activity = msg.clone();
                                if let Some(TimelineItem::Assistant { streaming, .. }) = s.timeline.get_mut(turn_idx) {
                                    *streaming = false;
                                }
                            });
                            if !sleep_cancellable(Duration::from_secs(delay_s), &mut cancel_rx).await {
                                return;
                            }
                            continue;
                        }

                        let short_err = truncate_str(&err, 140);
                        self.find_agent_mut_with(&chat_id, &agent_id, |s| {
                            let now = Local::now();
                            if let Some(TimelineItem::Assistant { streaming, duration_secs, timestamp, .. }) = s.timeline.get_mut(turn_idx) {
                                *streaming = false;
                                *duration_secs = Some((now - *timestamp).num_milliseconds().max(0) as f32 / 1000.0);
                            }
                            s.status = AgentStatus::Error;
                            s.run_finished_at = Some(now);
                            s.last_error = Some(short_err.clone());
                            s.last_activity = format!("Failed at step {current_step}: {short_err}");
                            s.timeline.push(TimelineItem::Notice {
                                text: format!("{err} (click ▶ Resume to continue from step {current_step})"),
                                is_error: true,
                                timestamp: now,
                            });
                        });
                        self.logs.error("agent", format!("[{role}] {err}"));
                        self.audio.notify_async(&rt, SoundEvent::Error);
                        self.save_persisted_chats();
                        return;
                    }
                }
            };

            if completion.tool_calls.is_empty() && policy != ExecutionPolicy::AskOnly {
                let recovered = extract_fallback_tool_calls(&completion.content);
                if !recovered.is_empty() {
                    completion.tool_calls = recovered;
                }
            }

            self.find_agent_mut_with(&chat_id, &agent_id, |s| {
                s.total_prompt_tokens += completion.usage.prompt_tokens;
                s.total_completion_tokens += completion.usage.completion_tokens;
                if completion.usage.prompt_tokens > 0 {
                    let turn_total = if completion.usage.total_tokens > 0 {
                        completion.usage.total_tokens
                    } else {
                        completion.usage.prompt_tokens.saturating_add(completion.usage.completion_tokens)
                    };
                    s.last_turn_context_tokens = Some(turn_total);
                }
                if let Some(TimelineItem::Assistant { content, streaming, thinking_collapsed, thinking, tools, duration_secs, timestamp, .. }) = s.timeline.get_mut(turn_idx) {
                    *streaming = false;
                    *duration_secs = Some((Local::now() - *timestamp).num_milliseconds().max(0) as f32 / 1000.0);
                    if thinking.is_empty() && !completion.reasoning.is_empty() {
                        *thinking = completion.reasoning.clone();
                    }
                    if !completion.tool_calls.is_empty() {
                        // Replace raw streamed `<tool_call>` / `<invoke>` XML with clean prose now that tool cards are attached
                        *content = completion.content.clone();
                    }
                    if !thinking.is_empty() && !completion.content.is_empty() {
                        *thinking_collapsed = true;
                    }
                    for tc in &completion.tool_calls {
                        tools.push(ToolExecutionCard {
                            id: tc.id.clone(),
                            name: tc.name.clone(),
                            arguments: tc.arguments.clone(),
                            status: if policy == ExecutionPolicy::Review && ToolExecutor::requires_approval(&tc.name) {
                                ToolRunStatus::PendingApproval
                            } else {
                                ToolRunStatus::Running
                            },
                            output: String::new(),
                            diff: None,
                            touched_file: None,
                            collapsed: false,
                        });
                    }
                }
                let mut msg = json!({ "role": "assistant", "content": completion.content });
                if !completion.reasoning.is_empty() {
                    msg["reasoning_content"] = json!(completion.reasoning);
                }
                if let Some(ref sig) = completion.thinking_signature {
                    msg["thinking_signature"] = json!(sig);
                }
                if !completion.tool_calls.is_empty() {
                    msg["tool_calls"] = Value::Array(
                        completion
                            .tool_calls
                            .iter()
                            .map(|tc| {
                                let mut obj = json!({
                                    "id": tc.id,
                                    "type": "function",
                                    "function": { "name": tc.name, "arguments": tc.arguments }
                                });
                                if let Some(ref extra) = tc.extra_content {
                                    obj["extra_content"] = extra.clone();
                                }
                                obj
                            })
                            .collect(),
                    );
                }
                s.api_messages.push(msg);
                if completion.usage.prompt_tokens > 0 {
                    let turn_total = if completion.usage.total_tokens > 0 {
                        completion.usage.total_tokens
                    } else {
                        completion.usage.prompt_tokens.saturating_add(completion.usage.completion_tokens)
                    };
                    s.last_turn_context_tokens = Some(turn_total);
                } else {
                    s.refresh_estimated_context_tokens();
                }
            });

            if completion.tool_calls.is_empty() {
                // Before finishing, check if the user answered a non-blocking question while we were streaming!
                let late_answers: Vec<String> = self
                    .pending_answers
                    .lock()
                    .unwrap()
                    .remove(&agent_id)
                    .unwrap_or_default();
                if !late_answers.is_empty() {
                    self.find_agent_mut_with(&chat_id, &agent_id, |s| {
                        for ans in &late_answers {
                            s.api_messages.push(json!({ "role": "user", "content": ans }));
                        }
                    });
                    continue;
                }

                if let Some(c) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
                    if plan_mode {
                        c.workflow.active_plan_md = completion.content.clone();
                        c.workflow.transition(GraphStage::AwaitingPlanApproval, "Generated implementation plan");
                    } else {
                        c.workflow.transition(GraphStage::Done, "Completed agent turn");
                    }
                }
                let _ = sec_hooks.run_hooks("OnFinish", "", &settings.workspace).await;
                self.find_agent_mut_with(&chat_id, &agent_id, |s| {
                    let now = Local::now();
                    s.status = AgentStatus::Done;
                    s.run_finished_at = Some(now);
                    s.last_error = None;
                    s.current_focus.clear();
                    for st in &mut s.steps {
                        if st.status == StepStatus::InProgress {
                            st.status = StepStatus::Done;
                            if st.started_at.is_none() {
                                st.started_at = s.run_started_at.or(Some(now));
                            }
                            st.finished_at = Some(now);
                        }
                    }
                    s.last_activity = format!("Completed in {current_step} step(s)");
                });
                self.audio.notify_async(&rt, SoundEvent::AgentDone);
                self.save_persisted_chats();
                if self.is_auto_learn_enabled()
                    && let Some(ref orig_prompt) = prompt_for_learning
                {
                    self.spawn_owner_memory_distillation(&rt, orig_prompt, &completion.content, &settings);
                }
                self.maybe_drain_next_queued_task(&rt, &chat_id, settings);
                return;
            }

            if !self
                .execute_step_tool_calls(
                    &rt,
                    &chat_id,
                    &agent_id,
                    &role,
                    turn_idx,
                    current_step,
                    step_thinking,
                    policy,
                    plan_mode,
                    &sec_hooks,
                    &executor,
                    &settings,
                    &completion.tool_calls,
                    &mut seen_readonly_calls,
                    &mut cancel_rx,
                )
                .await
            {
                return;
            }
        }

        self.find_agent_mut_with(&chat_id, &agent_id, |s| {
            s.status = AgentStatus::Done;
            s.run_finished_at = Some(Local::now());
            s.last_activity = format!("Completed ({} steps)", s.step_count);
        });
        self.save_persisted_chats();
    }
}
