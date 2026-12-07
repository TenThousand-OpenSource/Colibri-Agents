//! OpenAI-compatible SSE tool-call accumulation and provider-aware request message sanitization.
//! Handles parallel tool calls across Gemini (omitted/reused `index`, `extra_content.google.thought_signature`),
//! OpenAI, DeepSeek, Ollama, llama.cpp, LM Studio, and Colibri.

use colibri_ide_core::{LlmProvider, ToolCall};
use serde_json::{Value, json};
use std::collections::HashMap;

struct AccumulatedCall {
    id: String,
    name: String,
    arguments: String,
    extra_content: Option<Value>,
    announced: bool,
}

/// Robustly accumulates streamed OpenAI-compatible `delta.tool_calls` chunks.
///
/// Unlike a naive `BTreeMap<index, ...>` keyed by `index.unwrap_or(0)` (which merges
/// parallel Gemini/Ollama tool calls whenever `index` is omitted or reset to `0`),
/// this tracks calls by explicit `id` first, then by `index` with recycled-index detection.
#[derive(Default)]
pub struct ToolCallAccumulator {
    calls: Vec<AccumulatedCall>,
    by_id: HashMap<String, usize>,
    by_index: HashMap<usize, usize>,
}

impl ToolCallAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Processes a single `delta.tool_calls[i]` JSON object.
    /// Returns `Some(tool_name)` the first time this call becomes ready to announce.
    pub fn push_delta(&mut self, tc: &Value, delta_extra: Option<&Value>) -> Option<String> {
        let explicit_index = tc.get("index").and_then(Value::as_u64).map(|n| n as usize);
        let id = tc.get("id").and_then(Value::as_str).filter(|s| !s.is_empty());
        let func = tc.get("function");
        let name = func
            .and_then(|f| f.get("name"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let args = func.and_then(|f| f.get("arguments")).and_then(Value::as_str);
        let extra = tc
            .get("extra_content")
            .filter(|v| !v.is_null())
            .or_else(|| delta_extra.filter(|v| !v.is_null()));

        let slot = self.resolve_slot(explicit_index, id, name);
        let entry = &mut self.calls[slot];

        if let Some(id_str) = id {
            entry.id = id_str.to_string();
            self.by_id.insert(id_str.to_string(), slot);
        }
        if let Some(n) = name {
            // Avoid duplicating full name when a server echoes `function.name` on every delta chunk
            if entry.name != n {
                entry.name.push_str(n);
            }
        }
        if let Some(a) = args {
            entry.arguments.push_str(a);
        }
        if let Some(ex) = extra
            && entry.extra_content.is_none()
        {
            entry.extra_content = Some(ex.clone());
        }

        if !entry.announced && !entry.name.is_empty() {
            entry.announced = true;
            return Some(entry.name.clone());
        }
        None
    }

    fn resolve_slot(
        &mut self,
        explicit_index: Option<usize>,
        id: Option<&str>,
        name: Option<&str>,
    ) -> usize {
        // 1. Non-empty `id` is the most authoritative signal: an unseen `id` ALWAYS starts a new call
        //    (fixes Gemini OpenAI-compat sending parallel calls with `index: 0` or missing `index`).
        if let Some(id_str) = id {
            if let Some(&slot) = self.by_id.get(id_str) {
                return slot;
            }
            let slot = self.alloc_slot(id_str.to_string());
            self.by_id.insert(id_str.to_string(), slot);
            if let Some(idx) = explicit_index {
                self.by_index.insert(idx, slot);
            }
            return slot;
        }

        // 2. Continuation or id-less call with an explicit `index`.
        if let Some(idx) = explicit_index {
            if let Some(&slot) = self.by_index.get(&idx) {
                let existing = &self.calls[slot];
                // Some OpenAI-compat servers emit multiple id-less calls all with `index: 0`.
                // If a new `function.name` arrives after the previous call already has complete JSON args,
                // start a new slot instead of concatenating tool names together.
                if name.is_some()
                    && !existing.name.is_empty()
                    && is_complete_json_object(&existing.arguments)
                {
                    let new_slot = self.alloc_slot(fresh_call_id());
                    self.by_index.insert(idx, new_slot);
                    return new_slot;
                }
                return slot;
            }
            let slot = self.alloc_slot(fresh_call_id());
            self.by_index.insert(idx, slot);
            return slot;
        }

        // 3. Neither `id` nor `index` present (e.g., Gemini sending bare `{function: ...}` items).
        if name.is_some()
            && self
                .calls
                .last()
                .is_some_and(|c| !c.name.is_empty())
        {
            return self.alloc_slot(fresh_call_id());
        }
        if self.calls.is_empty() {
            return self.alloc_slot(fresh_call_id());
        }
        self.calls.len() - 1
    }

    fn alloc_slot(&mut self, id: String) -> usize {
        let slot = self.calls.len();
        self.calls.push(AccumulatedCall {
            id,
            name: String::new(),
            arguments: String::new(),
            extra_content: None,
            announced: false,
        });
        slot
    }

    pub fn finish(self) -> Vec<ToolCall> {
        self.calls
            .into_iter()
            .filter(|c| !c.name.trim().is_empty())
            .map(|c| {
                let args = if c.arguments.trim().is_empty() {
                    "{}".to_string()
                } else {
                    c.arguments
                };
                ToolCall {
                    id: c.id,
                    name: c.name,
                    arguments: args,
                    extra_content: c.extra_content,
                }
            })
            .collect()
    }
}

fn fresh_call_id() -> String {
    format!("call_{}", uuid::Uuid::new_v4().simple())
}

fn is_complete_json_object(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with('{')
        && trimmed.ends_with('}')
        && serde_json::from_str::<Value>(trimmed).is_ok()
}

/// Sanitizes OpenAI-format conversation history for strict cloud providers (Gemini, OpenAI, DeepSeek)
/// and guarantees structurally valid `assistant.tool_calls` ↔ `tool` response pairing:
/// - Removes internal `thinking_signature` (Anthropic-only).
/// - Removes `reasoning_content` for Gemini and OpenAI (both reject unknown assistant keys).
/// - Converts empty `content: ""` to `null` when an assistant message has `tool_calls`.
/// - Ensures every `tool_calls[i].function.arguments` is valid JSON (recovers broken persisted chats).
/// - Strips `extra_content` for non-Gemini providers while preserving it verbatim for Gemini.
/// - Ensures `role: "tool"` messages always have a non-empty `content` and valid `name` matching
///   the immediately preceding `assistant.tool_calls`.
/// - Converts any orphan `role: "tool"` message (e.g. left over from an older compacted chat) into
///   a harmless `role: "user"` note so Gemini never fails with `function_response.name: Name cannot be empty`.
/// - Closes any dangling unanswered `assistant.tool_calls` before a subsequent non-tool turn.
pub fn sanitize_messages_for_provider(provider: LlmProvider, messages: &[Value]) -> Vec<Value> {
    let strict_cloud = matches!(provider, LlmProvider::Gemini | LlmProvider::OpenAi);
    let keep_extra_content = provider == LlmProvider::Gemini;

    let mut out: Vec<Value> = Vec::with_capacity(messages.len());
    // Pending `(tool_call_id, tool_name)` from the immediately preceding assistant turn.
    let mut pending_calls: Vec<(String, String)> = Vec::new();

    for orig in messages {
        let mut msg = orig.clone();
        let Some(obj) = msg.as_object_mut() else {
            out.push(msg);
            continue;
        };

        obj.remove("thinking_signature");

        let role = obj
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        if role != "tool" && !pending_calls.is_empty() {
            // Close any interrupted/unanswered tool calls so strict APIs never reject dangling `tool_calls`.
            for (tc_id, tc_name) in pending_calls.drain(..) {
                out.push(json!({
                    "role": "tool",
                    "tool_call_id": tc_id,
                    "name": tc_name,
                    "content": "(interrupted before tool completed)"
                }));
            }
        }

        if role == "assistant" {
            if strict_cloud {
                obj.remove("reasoning_content");
            }
            let mut next_pending: Vec<(String, String)> = Vec::new();
            let has_tool_calls = obj
                .get("tool_calls")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty());

            if has_tool_calls {
                if let Some(tcs) = obj.get_mut("tool_calls").and_then(Value::as_array_mut) {
                    for tc in tcs.iter_mut() {
                        if let Some(tc_obj) = tc.as_object_mut() {
                            if !keep_extra_content {
                                tc_obj.remove("extra_content");
                            }
                            let tc_id = tc_obj
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let mut tc_name = String::new();
                            if let Some(func) =
                                tc_obj.get_mut("function").and_then(Value::as_object_mut)
                            {
                                tc_name = func
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("tool")
                                    .to_string();
                                if tc_name.trim().is_empty() {
                                    tc_name = "tool".to_string();
                                    func.insert("name".to_string(), Value::String(tc_name.clone()));
                                }
                                let valid_args = func
                                    .get("arguments")
                                    .and_then(Value::as_str)
                                    .map(sanitize_json_arguments)
                                    .unwrap_or_else(|| "{}".to_string());
                                func.insert("arguments".to_string(), Value::String(valid_args));
                            }
                            if !tc_id.is_empty() {
                                next_pending.push((tc_id, tc_name));
                            }
                        }
                    }
                }
                if strict_cloud
                    && obj
                        .get("content")
                        .and_then(Value::as_str)
                        .is_some_and(str::is_empty)
                {
                    obj.insert("content".to_string(), Value::Null);
                }
            }
            pending_calls = next_pending;
            out.push(msg);
        } else if role == "tool" {
            let empty_content = match obj.get("content") {
                None | Some(Value::Null) => true,
                Some(Value::String(s)) => s.is_empty(),
                _ => false,
            };
            if empty_content {
                obj.insert("content".to_string(), json!("(empty output)"));
            }

            let tc_id = obj
                .get("tool_call_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();

            if let Some(pos) = pending_calls.iter().position(|(id, _)| id == &tc_id) {
                let (_, expected_name) = pending_calls.remove(pos);
                let missing_name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.trim().is_empty());
                if missing_name {
                    obj.insert("name".to_string(), Value::String(expected_name));
                }
                out.push(msg);
            } else {
                // Orphan `role: "tool"` (e.g. compaction dropped its preceding `assistant.tool_calls`).
                // Fold into a harmless `user` note so Gemini/OpenAI never fail with HTTP 400!
                let tool_name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("previous_tool");
                let text = obj
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("(empty output)");
                let note = format!("[Earlier tool `{tool_name}` output]: {text}");
                if let Some(prev) = out.last_mut()
                    && prev.get("role").and_then(Value::as_str) == Some("user")
                    && let Some(Value::String(prev_s)) = prev.get_mut("content")
                {
                    prev_s.push('\n');
                    prev_s.push_str(&note);
                } else {
                    out.push(json!({ "role": "user", "content": note }));
                }
            }
        } else {
            out.push(msg);
        }
    }

    if !pending_calls.is_empty() {
        for (tc_id, tc_name) in pending_calls.drain(..) {
            out.push(json!({
                "role": "tool",
                "tool_call_id": tc_id,
                "name": tc_name,
                "content": "(interrupted before tool completed)"
            }));
        }
    }

    out
}

/// Ensures tool call `arguments` is a valid JSON object string (never malformed concatenated JSON).
fn sanitize_json_arguments(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "{}".to_string();
    }
    if serde_json::from_str::<Value>(trimmed).is_ok() {
        return trimmed.to_string();
    }
    // Recover first valid JSON object if older history had concatenated `{...}{...}` objects.
    let mut de = serde_json::Deserializer::from_str(trimmed).into_iter::<Value>();
    if let Some(Ok(val)) = de.next()
        && let Ok(s) = serde_json::to_string(&val)
    {
        return s;
    }
    "{}".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_parallel_tool_calls_without_index_stay_separate() {
        let mut acc = ToolCallAccumulator::new();
        let d1 = json!({
            "id": "call_a",
            "type": "function",
            "function": {"name": "update_steps", "arguments": "{\"steps\":[]}"},
            "extra_content": {"google": {"thought_signature": "sig123"}}
        });
        let d2 = json!({
            "id": "call_b",
            "type": "function",
            "function": {"name": "update_focus", "arguments": "{\"focus\":\"Listing\"}"}
        });
        let d3 = json!({
            "id": "call_c",
            "type": "function",
            "function": {"name": "list_dir", "arguments": "{\"path\":\".\"}"}
        });
        assert_eq!(acc.push_delta(&d1, None).as_deref(), Some("update_steps"));
        assert_eq!(acc.push_delta(&d2, None).as_deref(), Some("update_focus"));
        assert_eq!(acc.push_delta(&d3, None).as_deref(), Some("list_dir"));

        let calls = acc.finish();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].name, "update_steps");
        assert_eq!(
            calls[0]
                .extra_content
                .as_ref()
                .and_then(|v| v.pointer("/google/thought_signature"))
                .and_then(Value::as_str),
            Some("sig123")
        );
        assert_eq!(calls[1].name, "update_focus");
        assert_eq!(calls[2].name, "list_dir");
    }

    #[test]
    fn gemini_parallel_tool_calls_with_repeated_index_zero_stay_separate() {
        let mut acc = ToolCallAccumulator::new();
        let c1 = json!({"index": 0, "id": "fn_1", "function": {"name": "read_file", "arguments": "{\"path\":\"a.rs\"}"}});
        let c2 = json!({"index": 0, "id": "fn_2", "function": {"name": "read_file", "arguments": "{\"path\":\"b.rs\"}"}});
        acc.push_delta(&c1, None);
        acc.push_delta(&c2, None);

        let calls = acc.finish();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, "fn_1");
        assert_eq!(calls[0].arguments, "{\"path\":\"a.rs\"}");
        assert_eq!(calls[1].id, "fn_2");
        assert_eq!(calls[1].arguments, "{\"path\":\"b.rs\"}");
    }

    #[test]
    fn openai_chunked_streaming_tool_calls_accumulate_correctly() {
        let mut acc = ToolCallAccumulator::new();
        assert_eq!(
            acc.push_delta(
                &json!({"index": 0, "id": "call_1", "function": {"name": "read_file", "arguments": "{\"pa"}}),
                None
            )
            .as_deref(),
            Some("read_file")
        );
        assert_eq!(
            acc.push_delta(
                &json!({"index": 0, "function": {"arguments": "th\":\"Cargo.toml\"}"}}),
                None
            ),
            None
        );
        assert_eq!(
            acc.push_delta(
                &json!({"index": 1, "id": "call_2", "function": {"name": "list_dir", "arguments": "{\"path\":\".\"}"}}),
                None
            )
            .as_deref(),
            Some("list_dir")
        );
        let calls = acc.finish();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].arguments, "{\"path\":\"Cargo.toml\"}");
        assert_eq!(calls[1].name, "list_dir");
    }

    #[test]
    fn sanitize_strips_reasoning_and_fixes_corrupted_args_for_gemini() {
        let msgs = vec![
            json!({
                "role": "assistant",
                "content": "",
                "reasoning_content": "secret chain",
                "thinking_signature": "anth_sig",
                "tool_calls": [{
                    "id": "c1",
                    "type": "function",
                    "function": {"name": "list_dir", "arguments": "{\"path\":\".\"}{\"extra\":1}"},
                    "extra_content": {"google": {"thought_signature": "g_sig"}}
                }]
            }),
            json!({"role": "tool", "tool_call_id": "c1", "name": "list_dir", "content": ""}),
        ];

        let gem = sanitize_messages_for_provider(LlmProvider::Gemini, &msgs);
        assert!(gem[0].get("reasoning_content").is_none());
        assert!(gem[0].get("thinking_signature").is_none());
        assert!(gem[0]["content"].is_null());
        assert_eq!(gem[0]["tool_calls"][0]["function"]["arguments"], "{\"path\":\".\"}");
        assert!(gem[0]["tool_calls"][0].get("extra_content").is_some());
        assert_eq!(gem[1]["content"], "(empty output)");

        let oai = sanitize_messages_for_provider(LlmProvider::OpenAi, &msgs);
        assert!(oai[0]["tool_calls"][0].get("extra_content").is_none());
    }

    #[test]
    fn sanitize_repairs_orphan_tool_responses_and_dangling_tool_calls() {
        let msgs = vec![
            json!({"role": "system", "content": "sys"}),
            json!({"role": "user", "content": "[Compacted earlier turns]"}),
            // Orphan `role: "tool"` left over after compaction (the exact Gemini contents[1] 400 bug!)
            json!({"role": "tool", "tool_call_id": "orphan_1", "name": "read_file", "content": "file body"}),
            // Interrupted assistant call with no following tool response before next user message
            json!({
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": "call_interrupted",
                    "type": "function",
                    "function": {"name": "list_dir", "arguments": "{\"path\":\".\"}"}
                }]
            }),
            json!({"role": "user", "content": "Try again"}),
        ];

        let gem = sanitize_messages_for_provider(LlmProvider::Gemini, &msgs);
        // No orphan `role: "tool"` right after user compaction message:
        assert_eq!(gem[0]["role"], "system");
        assert_eq!(gem[1]["role"], "user");
        assert!(gem[1]["content"].as_str().unwrap().contains("file body"));
        assert_eq!(gem[2]["role"], "assistant");
        // Synthetic tool response closes the interrupted assistant tool_call cleanly:
        assert_eq!(gem[3]["role"], "tool");
        assert_eq!(gem[3]["tool_call_id"], "call_interrupted");
        assert_eq!(gem[3]["name"], "list_dir");
        assert_eq!(gem[4]["role"], "user");
        assert_eq!(gem[4]["content"], "Try again");
    }
}
