use crate::anthropic::stream_anthropic_messages;
use crate::client::{ColibriClient, openai_endpoint};
use colibri_ide_core::{LlmProvider, ThinkingMode, TokenUsage, ToolCall};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::time::Instant;
use tokio::sync::watch;

#[derive(Debug, Clone)]
pub enum StreamEvent {
    ThinkingDelta(String),
    ContentDelta(String),
    ToolCallStarted { name: String },
    Usage(TokenUsage),
}

#[derive(Debug, Clone)]
pub struct CompletionResult {
    pub reasoning: String,
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: TokenUsage,
    pub finish_reason: Option<String>,
}

impl ColibriClient {
    #[allow(clippy::too_many_arguments)]
    pub async fn stream_chat_completion<F>(
        &self,
        base_url: &str,
        api_key: &str,
        model: &str,
        messages: &[Value],
        tools: Option<&[Value]>,
        thinking: ThinkingMode,
        temperature: f32,
        max_tokens: Option<u64>,
        cancel_rx: watch::Receiver<bool>,
        on_event: F,
    ) -> Result<CompletionResult, String>
    where
        F: FnMut(StreamEvent),
    {
        self.stream_chat_completion_for_provider(
            LlmProvider::Colibri,
            base_url,
            api_key,
            model,
            messages,
            tools,
            thinking,
            temperature,
            max_tokens,
            cancel_rx,
            on_event,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn stream_chat_completion_for_provider<F>(
        &self,
        provider: LlmProvider,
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
        if provider == LlmProvider::AnthropicClaude {
            return stream_anthropic_messages(
                &self.http,
                &self.logs,
                base_url,
                api_key,
                model,
                messages,
                tools,
                thinking,
                temperature,
                max_tokens,
                cancel_rx,
                on_event,
            )
            .await;
        }

        let send_thinking = matches!(
            provider,
            LlmProvider::Colibri | LlmProvider::LlamaCpp | LlmProvider::Ollama | LlmProvider::LmStudio | LlmProvider::CustomLocal | LlmProvider::Gemini | LlmProvider::OpenAi
        );

        match self
            .stream_once(
                provider,
                base_url,
                api_key,
                model,
                messages,
                tools,
                thinking,
                send_thinking,
                temperature,
                max_tokens,
                cancel_rx.clone(),
                &mut on_event,
            )
            .await
        {
            Ok(res) => Ok(res),
            Err(err)
                if send_thinking
                    && (err.contains("enable_thinking")
                        || err.contains("reasoning_effort")
                        || err.contains("chat_template_kwargs")
                        || err.contains("Unrecognized request argument")
                        || err.contains("Unsupported parameter")) =>
            {
                self.logs.warn(
                    "llm",
                    format!("Model '{model}' ({}) rejected thinking params; retrying without them", provider.short_name()),
                );
                self.stream_once(
                    provider,
                    base_url,
                    api_key,
                    model,
                    messages,
                    tools,
                    ThinkingMode::Off,
                    false,
                    temperature,
                    max_tokens,
                    cancel_rx,
                    &mut on_event,
                )
                .await
            }
            Err(err) => Err(err),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream_once<F>(
        &self,
        provider: LlmProvider,
        base_url: &str,
        api_key: &str,
        model: &str,
        messages: &[Value],
        tools: Option<&[Value]>,
        thinking: ThinkingMode,
        send_thinking: bool,
        temperature: f32,
        max_tokens: Option<u64>,
        cancel_rx: watch::Receiver<bool>,
        on_event: &mut F,
    ) -> Result<CompletionResult, String>
    where
        F: FnMut(StreamEvent),
    {
        let url = openai_endpoint(base_url, "chat/completions");
        let mut body = json!({
            "model": model,
            "messages": messages,
            "stream": true,
            "stream_options": { "include_usage": true },
        });
        // Reasoning-only OpenAI models (o1/o3/o4) reject custom `temperature`
        let is_openai_o_series = provider == LlmProvider::OpenAi
            && (model.starts_with("o1") || model.starts_with("o3") || model.starts_with("o4"));
        if !is_openai_o_series {
            body["temperature"] = json!(temperature);
        }
        if send_thinking {
            match provider {
                LlmProvider::Colibri | LlmProvider::LlamaCpp | LlmProvider::Ollama | LlmProvider::LmStudio | LlmProvider::CustomLocal => {
                    let enabled = thinking.enable_thinking();
                    body["enable_thinking"] = json!(enabled);
                    body["reasoning_effort"] = json!(thinking.reasoning_effort());
                    body["chat_template_kwargs"] = json!({ "enable_thinking": enabled });
                }
                LlmProvider::Gemini => {
                    let eff = match thinking {
                        ThinkingMode::Off => "none",
                        ThinkingMode::Low => "low",
                        ThinkingMode::Medium => "medium",
                        ThinkingMode::High | ThinkingMode::XHigh => "high",
                    };
                    body["reasoning_effort"] = json!(eff);
                }
                LlmProvider::OpenAi => {
                    if is_openai_o_series || model.starts_with("gpt-5") {
                        let eff = match thinking {
                            ThinkingMode::Off => "minimal",
                            ThinkingMode::Low => "low",
                            ThinkingMode::Medium => "medium",
                            ThinkingMode::High | ThinkingMode::XHigh => "high",
                        };
                        body["reasoning_effort"] = json!(eff);
                    }
                }
                LlmProvider::DeepSeek | LlmProvider::AnthropicClaude => {}
            }
        }
        if let Some(mt) = max_tokens
            && mt > 0
        {
            body["max_completion_tokens"] = json!(mt);
        }
        if let Some(t) = tools
            && !t.is_empty()
        {
            body["tools"] = Value::Array(t.to_vec());
            body["tool_choice"] = json!("auto");
        }

        self.logs.debug(
            "llm",
            format!(
                "POST {url} [{}] model={model} effort={} msgs={} tools={}",
                provider.short_name(),
                thinking.reasoning_effort(),
                messages.len(),
                tools.map(|t| t.len()).unwrap_or(0)
            ),
        );

        let mut req = self.http.post(&url).json(&body);
        if !api_key.trim().is_empty() {
            req = req.bearer_auth(api_key.trim());
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("Failed to reach {} at {url}: {e}", provider.short_name()))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("{} HTTP {status}: {text}", provider.short_name()));
        }

        let mut stream = resp.bytes_stream();
        let mut line_buf = String::new();
        let mut reasoning = String::new();
        let mut content = String::new();
        let mut finish_reason = None;
        let mut usage = TokenUsage::default();
        let mut tool_acc: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
        let mut announced: HashSet<usize> = HashSet::new();
        let mut approx_chunks = 0u64;
        let started_at = Instant::now();
        let mut first_token_at: Option<Instant> = None;
        let mut in_inline_think = false;

        while let Some(chunk_res) = stream.next().await {
            if *cancel_rx.borrow() {
                self.logs.info("colibri", "Stream cancelled by user");
                return Err("Cancelled by user".to_string());
            }
            let bytes = chunk_res.map_err(|e| format!("Stream read error: {e}"))?;
            line_buf.push_str(&String::from_utf8_lossy(&bytes));

            while let Some(pos) = line_buf.find('\n') {
                let raw = line_buf[..pos].trim_end_matches('\r').to_string();
                line_buf.drain(..=pos);
                let line = raw.trim();
                if line.is_empty() || line.starts_with(':') {
                    continue;
                }
                let Some(payload) = line.strip_prefix("data:").map(str::trim) else {
                    continue;
                };
                if payload == "[DONE]" {
                    break;
                }
                let Ok(val) = serde_json::from_str::<Value>(payload) else {
                    continue;
                };

                if let Some(u) = val.get("usage").filter(|u| u.is_object()) {
                    usage.prompt_tokens = u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0);
                    usage.completion_tokens = u.get("completion_tokens").and_then(Value::as_u64).unwrap_or(0);
                    usage.total_tokens = u
                        .get("total_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(usage.prompt_tokens + usage.completion_tokens);
                    let elapsed = first_token_at.unwrap_or(started_at).elapsed().as_secs_f64().max(0.05);
                    if usage.completion_tokens > 0 {
                        usage.tokens_per_sec = usage.completion_tokens as f64 / elapsed;
                    }
                    on_event(StreamEvent::Usage(usage.clone()));
                }

                let Some(choice) = val.get("choices").and_then(Value::as_array).and_then(|a| a.first()) else {
                    continue;
                };
                if let Some(fr) = choice.get("finish_reason").and_then(Value::as_str) {
                    finish_reason = Some(fr.to_string());
                }
                let Some(delta) = choice.get("delta") else {
                    continue;
                };

                if let Some(r) = delta
                    .get("reasoning_content")
                    .or_else(|| delta.get("reasoning"))
                    .and_then(Value::as_str)
                    && !r.is_empty()
                {
                    first_token_at.get_or_insert_with(Instant::now);
                    approx_chunks += 1;
                    reasoning.push_str(r);
                    on_event(StreamEvent::ThinkingDelta(r.to_string()));
                }

                if let Some(c) = delta.get("content").and_then(Value::as_str)
                    && !c.is_empty()
                {
                    first_token_at.get_or_insert_with(Instant::now);
                    approx_chunks += 1;
                    split_inline_think(
                        c,
                        &mut in_inline_think,
                        &mut reasoning,
                        &mut content,
                        on_event,
                    );
                }

                if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                    for tc in tcs {
                        first_token_at.get_or_insert_with(Instant::now);
                        approx_chunks += 1;
                        let idx = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        let entry = tool_acc.entry(idx).or_insert_with(|| {
                            (
                                format!("call_{}", uuid::Uuid::new_v4().simple()),
                                String::new(),
                                String::new(),
                            )
                        });
                        if let Some(id) = tc.get("id").and_then(Value::as_str)
                            && !id.is_empty()
                        {
                            entry.0 = id.to_string();
                        }
                        if let Some(func) = tc.get("function") {
                            if let Some(name) = func.get("name").and_then(Value::as_str)
                                && !name.is_empty()
                            {
                                entry.1.push_str(name);
                                if announced.insert(idx) {
                                    on_event(StreamEvent::ToolCallStarted {
                                        name: entry.1.clone(),
                                    });
                                }
                            }
                            if let Some(args) = func.get("arguments").and_then(Value::as_str) {
                                entry.2.push_str(args);
                            }
                        }
                    }
                }
            }
        }

        if usage.completion_tokens == 0 && approx_chunks > 0 {
            let elapsed = first_token_at.unwrap_or(started_at).elapsed().as_secs_f64().max(0.05);
            usage.completion_tokens = approx_chunks;
            usage.tokens_per_sec = approx_chunks as f64 / elapsed;
            on_event(StreamEvent::Usage(usage.clone()));
        }

        let tool_calls = tool_acc
            .into_values()
            .filter(|(_, name, _)| !name.is_empty())
            .map(|(id, name, arguments)| ToolCall { id, name, arguments })
            .collect();

        Ok(CompletionResult {
            reasoning,
            content,
            tool_calls,
            usage,
            finish_reason,
        })
    }
}

fn split_inline_think<F: FnMut(StreamEvent)>(
    chunk: &str,
    in_think: &mut bool,
    reasoning: &mut String,
    content: &mut String,
    on_event: &mut F,
) {
    if !*in_think && !chunk.contains("<think>") && !chunk.contains("</think>") {
        content.push_str(chunk);
        on_event(StreamEvent::ContentDelta(chunk.to_string()));
        return;
    }
    let mut rest = chunk;
    while !rest.is_empty() {
        if !*in_think {
            if let Some(idx) = rest.find("<think>") {
                if idx > 0 {
                    content.push_str(&rest[..idx]);
                    on_event(StreamEvent::ContentDelta(rest[..idx].to_string()));
                }
                *in_think = true;
                rest = &rest[idx + "<think>".len()..];
            } else {
                content.push_str(rest);
                on_event(StreamEvent::ContentDelta(rest.to_string()));
                break;
            }
        } else if let Some(idx) = rest.find("</think>") {
            if idx > 0 {
                reasoning.push_str(&rest[..idx]);
                on_event(StreamEvent::ThinkingDelta(rest[..idx].to_string()));
            }
            *in_think = false;
            rest = &rest[idx + "</think>".len()..];
        } else {
            reasoning.push_str(rest);
            on_event(StreamEvent::ThinkingDelta(rest.to_string()));
            break;
        }
    }
}
