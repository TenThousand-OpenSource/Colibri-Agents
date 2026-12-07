//! Native Anthropic Messages API (`/v1/messages`) streaming adapter supporting both
//! Anthropic API keys (`x-api-key`) and Claude Code OAuth/Bearer tokens, tool use, vision, and extended thinking.

use crate::stream::{CompletionResult, StreamEvent};
use colibri_ide_core::{ColibriModel, LogStore, ThinkingMode, TokenUsage, ToolCall};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tokio::sync::watch;

const ANTHROPIC_VERSION: &str = "2023-06-01";

fn apply_anthropic_auth(req: reqwest::RequestBuilder, api_key: &str) -> reqwest::RequestBuilder {
    let key = api_key.trim();
    let req = req.header("anthropic-version", ANTHROPIC_VERSION);
    if key.is_empty() {
        return req;
    }
    if key.starts_with("sk-ant-api") {
        req.header("x-api-key", key)
    } else if key.starts_with("sk-ant-oat") || key.contains('.') {
        // Claude Code OAuth / JWT Bearer token
        req.bearer_auth(key)
            .header("anthropic-beta", "oauth-2025-04-20")
    } else {
        req.header("x-api-key", key)
    }
}

fn anthropic_endpoint(base_url: &str, suffix: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.ends_with("/v1") {
        format!("{base}/{suffix}")
    } else {
        format!("{base}/v1/{suffix}")
    }
}

pub async fn fetch_anthropic_models(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> Result<Vec<ColibriModel>, String> {
    if api_key.trim().is_empty() {
        return Err("Anthropic / Claude Code token is empty".into());
    }
    let url = anthropic_endpoint(base_url, "models");
    let resp = apply_anthropic_auth(http.get(&url).timeout(Duration::from_secs(6)), api_key)
        .send()
        .await
        .map_err(|e| format!("Failed reaching Claude API at {url}: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("Claude API HTTP {status}: {body}"));
    }
    let body: Value = resp.json().await.map_err(|e| format!("Invalid JSON from Claude /models: {e}"))?;
    let mut out = Vec::new();
    if let Some(arr) = body.get("data").and_then(Value::as_array) {
        for item in arr {
            let Some(id) = item.get("id").and_then(Value::as_str) else { continue };
            let display = item
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string();
            let ctx = item
                .get("max_input_tokens")
                .or_else(|| item.get("context_length"))
                .and_then(Value::as_u64)
                .filter(|&c| c > 0);
            out.push(ColibriModel {
                id: id.to_string(),
                display_name: display,
                local_path: None,
                family: "claude".to_string(),
                size_bytes: 0,
                context_length: ctx,
                supports_vision: true,
                supports_tools: true,
                is_loaded: true,
                is_gguf: false,
            });
        }
    }
    Ok(out)
}

pub fn curated_claude_models() -> Vec<ColibriModel> {
    [
        ("claude-fable-5-2", "Claude Fable 5.2"),
        ("claude-opus-5-5", "Claude Opus 5.5"),
        ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
        ("claude-haiku-5-5", "Claude Haiku 5.5"),
        ("claude-opus-5", "Claude Opus 5"),
        ("claude-sonnet-5", "Claude Sonnet 5"),
    ]
    .into_iter()
    .map(|(id, name)| ColibriModel {
        id: id.to_string(),
        display_name: name.to_string(),
        local_path: None,
        family: "claude".to_string(),
        size_bytes: 0,
        context_length: None,
        supports_vision: true,
        supports_tools: true,
        is_loaded: true,
        is_gguf: false,
    })
    .collect()
}

/// Converts OpenAI-format conversation messages into Anthropic `(system_text, messages_array)`.
pub(crate) fn translate_messages_to_anthropic(messages: &[Value]) -> (String, Vec<Value>) {
    let mut system_parts = Vec::new();
    let mut out: Vec<Value> = Vec::new();

    for msg in messages {
        let role = msg.get("role").and_then(Value::as_str).unwrap_or("user");
        match role {
            "system" => {
                if let Some(txt) = msg.get("content").and_then(Value::as_str)
                    && !txt.trim().is_empty()
                {
                    system_parts.push(txt.to_string());
                }
            }
            "user" => {
                let blocks = translate_user_content(msg.get("content"));
                push_or_merge_role(&mut out, "user", blocks);
            }
            "assistant" => {
                let mut blocks = Vec::new();
                if let (Some(thinking_txt), Some(sig)) = (
                    msg.get("reasoning_content").and_then(Value::as_str).filter(|s| !s.is_empty()),
                    msg.get("thinking_signature").and_then(Value::as_str).filter(|s| !s.is_empty()),
                ) {
                    blocks.push(json!({
                        "type": "thinking",
                        "thinking": thinking_txt,
                        "signature": sig,
                    }));
                }
                if let Some(txt) = msg.get("content").and_then(Value::as_str)
                    && !txt.is_empty()
                {
                    blocks.push(json!({ "type": "text", "text": txt }));
                }
                if let Some(tcs) = msg.get("tool_calls").and_then(Value::as_array) {
                    for tc in tcs {
                        let id = tc.get("id").and_then(Value::as_str).unwrap_or("call_1");
                        let name = tc.pointer("/function/name").and_then(Value::as_str).unwrap_or("");
                        let raw_args = tc.pointer("/function/arguments").and_then(Value::as_str).unwrap_or("{}");
                        let input: Value = serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}));
                        if !name.is_empty() {
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": id,
                                "name": name,
                                "input": input,
                            }));
                        }
                    }
                }
                if !blocks.is_empty() {
                    push_or_merge_role(&mut out, "assistant", blocks);
                }
            }
            "tool" => {
                let tool_use_id = msg.get("tool_call_id").and_then(Value::as_str).unwrap_or("");
                let content = msg.get("content").and_then(Value::as_str).unwrap_or("");
                let matches_prev = out.last().is_some_and(|prev| {
                    prev.get("role").and_then(Value::as_str) == Some("assistant")
                        && prev.get("content").and_then(Value::as_array).is_some_and(|blocks| {
                            blocks.iter().any(|b| {
                                b.get("type").and_then(Value::as_str) == Some("tool_use")
                                    && b.get("id").and_then(Value::as_str) == Some(tool_use_id)
                            })
                        })
                });
                let block = if matches_prev && !tool_use_id.is_empty() {
                    json!({
                        "type": "tool_result",
                        "tool_use_id": tool_use_id,
                        "content": content,
                    })
                } else {
                    let name = msg.get("name").and_then(Value::as_str).unwrap_or("previous_tool");
                    json!({
                        "type": "text",
                        "text": format!("[Earlier tool `{name}` output]: {content}"),
                    })
                };
                push_or_merge_role(&mut out, "user", vec![block]);
            }
            _ => {}
        }
    }

    (system_parts.join("\n\n"), out)
}

fn translate_user_content(content: Option<&Value>) -> Vec<Value> {
    match content {
        Some(Value::String(s)) => vec![json!({ "type": "text", "text": s })],
        Some(Value::Array(parts)) => {
            let mut blocks = Vec::new();
            for p in parts {
                let kind = p.get("type").and_then(Value::as_str).unwrap_or("");
                if kind == "text"
                    && let Some(t) = p.get("text").and_then(Value::as_str)
                {
                    blocks.push(json!({ "type": "text", "text": t }));
                } else if kind == "image_url"
                    && let Some(url) = p.pointer("/image_url/url").and_then(Value::as_str)
                    && let Some(rest) = url.strip_prefix("data:")
                    && let Some((meta, b64)) = rest.split_once(',')
                {
                    let mime = meta.split(';').next().unwrap_or("image/png");
                    blocks.push(json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": mime,
                            "data": b64,
                        }
                    }));
                }
            }
            if blocks.is_empty() {
                blocks.push(json!({ "type": "text", "text": "" }));
            }
            blocks
        }
        _ => vec![json!({ "type": "text", "text": "" })],
    }
}

fn push_or_merge_role(out: &mut Vec<Value>, role: &str, mut blocks: Vec<Value>) {
    if let Some(last) = out.last_mut()
        && last.get("role").and_then(Value::as_str) == Some(role)
        && let Some(arr) = last.get_mut("content").and_then(Value::as_array_mut)
    {
        arr.append(&mut blocks);
        return;
    }
    out.push(json!({ "role": role, "content": blocks }));
}

pub(crate) fn translate_tools_to_anthropic(tools: &[Value]) -> Vec<Value> {
    tools
        .iter()
        .filter_map(|t| {
            let f = t.get("function")?;
            let name = f.get("name")?.as_str()?;
            let desc = f.get("description").and_then(Value::as_str).unwrap_or("");
            let schema = f.get("parameters").cloned().unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
            Some(json!({
                "name": name,
                "description": desc,
                "input_schema": schema,
            }))
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub async fn stream_anthropic_messages<F>(
    http: &reqwest::Client,
    logs: &LogStore,
    base_url: &str,
    api_key: &str,
    model: &str,
    messages: &[Value],
    tools: Option<&[Value]>,
    thinking: ThinkingMode,
    temperature: f32,
    max_tokens: Option<u64>,
    cancel_rx: watch::Receiver<bool>,
    mut on_event: F,
) -> Result<CompletionResult, String>
where
    F: FnMut(StreamEvent),
{
    if api_key.trim().is_empty() {
        return Err("Anthropic / Claude Code token is not configured (open ⚙ Settings to add your token)".into());
    }
    let url = anthropic_endpoint(base_url, "messages");
    let (system_text, anth_msgs) = translate_messages_to_anthropic(messages);

    let thinking_budget: Option<u64> = match thinking {
        ThinkingMode::Off => None,
        ThinkingMode::Low => Some(2048),
        ThinkingMode::Medium => Some(6144),
        ThinkingMode::High => Some(12_288),
        ThinkingMode::XHigh => Some(24_576),
    };
    // Anthropic requires every prior assistant `tool_use` turn to begin with a signed `thinking`
    // block whenever extended thinking is enabled. If history lacks a signature (e.g. switched
    // providers mid-chat), omit `thinking` for this turn rather than triggering HTTP 400.
    let history_missing_thinking_sig = anth_msgs.iter().any(|m| {
        m.get("role").and_then(Value::as_str) == Some("assistant")
            && m.get("content").and_then(Value::as_array).is_some_and(|blocks| {
                let has_tool = blocks
                    .iter()
                    .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"));
                let has_thinking = blocks
                    .iter()
                    .any(|b| matches!(b.get("type").and_then(Value::as_str), Some("thinking" | "redacted_thinking")));
                has_tool && !has_thinking
            })
    });
    let effective_thinking_budget = if history_missing_thinking_sig {
        None
    } else {
        thinking_budget
    };
    let eff_max_tokens = match (max_tokens.filter(|&m| m > 0), effective_thinking_budget) {
        (Some(m), Some(b)) => m.max(b + 2048),
        (Some(m), None) => m,
        (None, Some(b)) => b + 8192,
        (None, None) => 8192,
    };

    let mut body = json!({
        "model": model,
        "messages": anth_msgs,
        "max_tokens": eff_max_tokens,
        "stream": true,
    });
    if !system_text.is_empty() {
        body["system"] = json!(system_text);
    }
    if let Some(budget) = effective_thinking_budget {
        // Anthropic extended thinking requires temperature == 1 (omitted)
        body["thinking"] = json!({ "type": "enabled", "budget_tokens": budget });
    } else {
        body["temperature"] = json!(temperature.clamp(0.0, 1.0));
    }
    if let Some(t) = tools
        && !t.is_empty()
    {
        body["tools"] = Value::Array(translate_tools_to_anthropic(t));
    }

    logs.debug(
        "claude",
        format!("POST {url} model={model} thinking={} msgs={}", thinking.label(), messages.len()),
    );

    let resp = apply_anthropic_auth(http.post(&url).json(&body), api_key)
        .send()
        .await
        .map_err(|e| format!("Failed to reach Claude API at {url}: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("Claude API HTTP {status}: {text}"));
    }

    let mut stream = resp.bytes_stream();
    let mut line_buf = String::new();
    let mut reasoning = String::new();
    let mut thinking_signature = String::new();
    let mut content = String::new();
    let mut finish_reason = None;
    let mut usage = TokenUsage::default();
    let mut tool_acc: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let started_at = Instant::now();
    let mut first_token_at: Option<Instant> = None;

    while let Some(chunk_res) = stream.next().await {
        if *cancel_rx.borrow() {
            logs.info("claude", "Stream cancelled by user");
            return Err("Cancelled by user".to_string());
        }
        let bytes = chunk_res.map_err(|e| format!("Claude stream read error: {e}"))?;
        line_buf.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(pos) = line_buf.find('\n') {
            let raw = line_buf[..pos].trim_end_matches('\r').to_string();
            line_buf.drain(..=pos);
            let line = raw.trim();
            let Some(payload) = line.strip_prefix("data:").map(str::trim) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(payload) else {
                continue;
            };
            let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");
            match ev_type {
                "message_start" => {
                    if let Some(u) = val.pointer("/message/usage") {
                        let input = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                        let cache_read = u.get("cache_read_input_tokens").and_then(Value::as_u64).unwrap_or(0);
                        let cache_create = u.get("cache_creation_input_tokens").and_then(Value::as_u64).unwrap_or(0);
                        usage.prompt_tokens = input.saturating_add(cache_read).saturating_add(cache_create);
                        usage.total_tokens = usage.prompt_tokens.saturating_add(usage.completion_tokens);
                    }
                }
                "content_block_start" => {
                    let idx = val.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    if let Some(cb) = val.get("content_block")
                        && cb.get("type").and_then(Value::as_str) == Some("tool_use")
                    {
                        let id = cb
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("call_claude")
                            .to_string();
                        let name = cb.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                        if !name.is_empty() {
                            first_token_at.get_or_insert_with(Instant::now);
                            on_event(StreamEvent::ToolCallStarted { name: name.clone() });
                        }
                        tool_acc.insert(idx, (id, name, String::new()));
                    }
                }
                "content_block_delta" => {
                    let idx = val.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    if let Some(delta) = val.get("delta") {
                        match delta.get("type").and_then(Value::as_str).unwrap_or("") {
                            "text_delta" => {
                                if let Some(t) = delta.get("text").and_then(Value::as_str)
                                    && !t.is_empty()
                                {
                                    first_token_at.get_or_insert_with(Instant::now);
                                    content.push_str(t);
                                    on_event(StreamEvent::ContentDelta(t.to_string()));
                                }
                            }
                            "thinking_delta" => {
                                if let Some(t) = delta.get("thinking").and_then(Value::as_str)
                                    && !t.is_empty()
                                {
                                    first_token_at.get_or_insert_with(Instant::now);
                                    reasoning.push_str(t);
                                    on_event(StreamEvent::ThinkingDelta(t.to_string()));
                                }
                            }
                            "signature_delta" => {
                                if let Some(sig) = delta.get("signature").and_then(Value::as_str)
                                    && !sig.is_empty()
                                {
                                    thinking_signature.push_str(sig);
                                }
                            }
                            "input_json_delta" => {
                                if let Some(part) = delta.get("partial_json").and_then(Value::as_str)
                                    && let Some(entry) = tool_acc.get_mut(&idx)
                                {
                                    entry.2.push_str(part);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "message_delta" => {
                    if let Some(sr) = val.pointer("/delta/stop_reason").and_then(Value::as_str) {
                        finish_reason = Some(sr.to_string());
                    }
                    if let Some(out_tok) = val.pointer("/usage/output_tokens").and_then(Value::as_u64) {
                        usage.completion_tokens = out_tok;
                        usage.total_tokens = usage.prompt_tokens.saturating_add(out_tok);
                        let elapsed = first_token_at.unwrap_or(started_at).elapsed().as_secs_f64().max(0.05);
                        if out_tok > 0 {
                            usage.tokens_per_sec = out_tok as f64 / elapsed;
                        }
                        on_event(StreamEvent::Usage(usage.clone()));
                    }
                }
                "error" => {
                    let msg = val
                        .pointer("/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or("Anthropic stream error");
                    return Err(format!("Claude API error: {msg}"));
                }
                _ => {}
            }
        }
    }

    let tool_calls = tool_acc
        .into_values()
        .filter(|(_, name, _)| !name.is_empty())
        .map(|(id, name, args)| ToolCall {
            id,
            name,
            arguments: if args.trim().is_empty() { "{}".to_string() } else { args },
            extra_content: None,
        })
        .collect();

    Ok(CompletionResult {
        reasoning,
        thinking_signature: (!thinking_signature.is_empty()).then_some(thinking_signature),
        content,
        tool_calls,
        usage,
        finish_reason,
    })
}
