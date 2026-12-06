//! Stream event application, multimodal user API message construction, diff line counting,
//! cancellable sleep, and retryable LLM error classification.

use crate::chat::ChatSession;
use crate::types::{AgentStatus, PromptAttachment, TimelineItem};
use colibri_ide_llm::StreamEvent;
use colibri_ide_runtime::monitor::SystemMonitor;
use colibri_ide_runtime::screen::ScreenFrame;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Returns true for transient Colibri inference queue / network errors that should be
/// automatically retried after backoff instead of aborting the agent.
pub fn is_retryable_llm_error(err: &str) -> bool {
    let lower = err.to_lowercase();
    lower.contains("429")
        || lower.contains("too many requests")
        || lower.contains("queue_timeout")
        || lower.contains("rate_limit")
        || lower.contains("timed out waiting for the inference engine")
        || lower.contains("503")
        || lower.contains("502")
        || lower.contains("504")
        || lower.contains("service unavailable")
        || lower.contains("connection reset")
        || lower.contains("broken pipe")
}

pub(super) async fn sleep_cancellable(dur: Duration, cancel_rx: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(dur) => !*cancel_rx.borrow(),
        _ = cancel_rx.changed() => !*cancel_rx.borrow(),
    }
}

pub(super) fn count_diff_lines(diff: &str) -> (usize, usize) {
    let mut added = 0usize;
    let mut removed = 0usize;
    for line in diff.lines() {
        if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    (added, removed)
}

pub(super) fn build_user_api_message(
    prompt: &str,
    frame: Option<&ScreenFrame>,
    attachments: &[PromptAttachment],
    vision: bool,
) -> Value {
    let mut text = prompt.to_string();
    let mut image_parts: Vec<Value> = Vec::new();

    for att in attachments {
        if att.is_image {
            if let Some(ref b64) = att.data_base64 {
                text.push_str(&format!("\n\n[Attached Image: {} ({})]", att.name, att.path.display()));
                image_parts.push(json!({
                    "type": "image_url",
                    "image_url": { "url": format!("data:{};base64,{b64}", att.mime) }
                }));
            }
        } else if let Some(ref excerpt) = att.text_excerpt {
            text.push_str(&format!(
                "\n\n[Attached File: {}]\n```\n{}\n```",
                att.path.display(),
                excerpt
            ));
        }
    }

    if let Some(f) = frame {
        if vision {
            text.push_str(&format!(
                "\n\n[Attached Screen: app='{}', window='{}', path='{}']",
                f.active_app,
                f.active_window,
                f.saved_path.display()
            ));
            image_parts.push(json!({
                "type": "image_url",
                "image_url": { "url": format!("data:image/jpeg;base64,{}", f.jpeg_base64) }
            }));
        } else {
            text.push_str(&format!(
                "\n\n[Screen Context: #{} ({}x{}), app='{}', window='{}', path='{}']",
                f.id,
                f.width,
                f.height,
                f.active_app,
                f.active_window,
                f.saved_path.display()
            ));
        }
    }

    if !image_parts.is_empty() {
        let mut parts = vec![json!({ "type": "text", "text": text })];
        parts.extend(image_parts);
        json!({ "role": "user", "content": parts })
    } else {
        json!({ "role": "user", "content": text })
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_stream_event(
    chats: &Arc<Mutex<Vec<ChatSession>>>,
    monitor: &SystemMonitor,
    chat_id: &str,
    agent_id: &str,
    turn_idx: usize,
    step_no: usize,
    step_start: Instant,
    ev: StreamEvent,
) {
    let mut guard = chats.lock().unwrap();
    let Some(chat) = guard.iter_mut().find(|c| c.id == chat_id) else { return };
    let Some(s) = chat.agents.iter_mut().find(|a| a.id == agent_id) else { return };
    match ev {
        StreamEvent::ThinkingDelta(d) => {
            s.status = AgentStatus::Thinking;
            s.last_activity = format!("Step {step_no}: Thinking...");
            if let Some(TimelineItem::Assistant { thinking, thinking_secs, .. }) = s.timeline.get_mut(turn_idx) {
                thinking.push_str(&d);
                *thinking_secs = step_start.elapsed().as_secs_f32();
            }
        }
        StreamEvent::ContentDelta(d) => {
            s.status = AgentStatus::Streaming;
            s.last_activity = format!("Step {step_no}: Writing response...");
            if let Some(TimelineItem::Assistant { content, .. }) = s.timeline.get_mut(turn_idx) {
                content.push_str(&d);
            }
        }
        StreamEvent::ToolCallStarted { name, .. } => {
            s.status = AgentStatus::RunningTool;
            s.last_activity = format!("Step {step_no}: Preparing `{name}`...");
            if let Some(TimelineItem::Assistant { thinking_secs, .. }) = s.timeline.get_mut(turn_idx)
                && *thinking_secs == 0.0
            {
                *thinking_secs = step_start.elapsed().as_secs_f32();
            }
        }
        StreamEvent::Usage(u) => {
            s.last_tps = u.tokens_per_sec;
            if u.tokens_per_sec > 0.0 {
                monitor.record_live_tps(u.tokens_per_sec);
            }
            if u.prompt_tokens > 0 || u.total_tokens > 0 {
                let turn_total = if u.total_tokens > 0 {
                    u.total_tokens
                } else {
                    u.prompt_tokens.saturating_add(u.completion_tokens)
                };
                s.last_turn_context_tokens = Some(turn_total);
            }
            if let Some(TimelineItem::Assistant { usage, .. }) = s.timeline.get_mut(turn_idx) {
                *usage = u;
            }
        }
    }
}
