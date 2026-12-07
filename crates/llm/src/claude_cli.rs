//! Official Claude Code CLI (`claude`) subscription authentication and streaming adapter.
//! Enables using a user's Claude Pro / Max / Ultra subscription via Anthropic's sanctioned
//! `claude auth login` / `claude auth status` / `claude -p --output-format stream-json` interface,
//! strictly isolated from `ANTHROPIC_API_KEY`.

use crate::stream::{CompletionResult, StreamEvent};
use colibri_ide_core::{ColibriModel, LogStore, ThinkingMode, TokenUsage, ToolCall};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::watch;

#[derive(Debug, Clone, Default)]
pub struct ClaudeCliAuthStatus {
    pub cli_installed: bool,
    pub cli_path: Option<String>,
    pub logged_in: bool,
    pub email: Option<String>,
    pub subscription_type: Option<String>,
    pub auth_method: Option<String>,
    pub raw_note: String,
}

impl ClaudeCliAuthStatus {
    pub fn summary_badge(&self) -> String {
        if !self.cli_installed {
            return "Claude CLI not installed".to_string();
        }
        if !self.logged_in {
            return "Not signed in".to_string();
        }
        match (&self.email, &self.subscription_type) {
            (Some(e), Some(plan)) if !plan.is_empty() => format!("{e} ({plan})"),
            (Some(e), _) => e.clone(),
            (None, Some(plan)) if !plan.is_empty() => format!("Signed in ({plan})"),
            _ => "Signed in via Claude Code".to_string(),
        }
    }
}

/// Locates the official `claude` CLI binary across `PATH` and standard macOS/Linux install paths.
pub fn find_claude_cli_binary() -> Option<PathBuf> {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join("claude");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let mut extra: Vec<PathBuf> = vec![
        PathBuf::from("/opt/homebrew/bin/claude"),
        PathBuf::from("/usr/local/bin/claude"),
    ];
    if let Some(home) = dirs::home_dir() {
        extra.push(home.join(".local/bin/claude"));
        extra.push(home.join(".claude/local/claude"));
        extra.push(home.join(".npm-global/bin/claude"));
        extra.push(home.join(".volta/bin/claude"));
        extra.push(home.join(".bun/bin/claude"));
    }
    extra.into_iter().find(|p| p.is_file())
}

/// Checks current Claude Code subscription login status via `claude auth status`.
pub async fn check_claude_cli_auth() -> ClaudeCliAuthStatus {
    let Some(bin) = find_claude_cli_binary() else {
        return ClaudeCliAuthStatus {
            cli_installed: false,
            raw_note: "Claude Code CLI (`claude`) not found. Install it with: curl -fsSL https://claude.ai/install.sh | bash".to_string(),
            ..Default::default()
        };
    };

    let cli_path = bin.display().to_string();
    let res = tokio::time::timeout(
        Duration::from_secs(8),
        tokio::process::Command::new(&bin)
            .args(["auth", "status"])
            .env_remove("ANTHROPIC_API_KEY")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output(),
    )
    .await;

    match res {
        Ok(Ok(out)) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let combined = if !stdout.is_empty() { stdout } else { stderr };
            parse_claude_auth_status_json(&combined, out.status.success(), cli_path)
        }
        Ok(Err(e)) => ClaudeCliAuthStatus {
            cli_installed: true,
            cli_path: Some(cli_path),
            logged_in: false,
            raw_note: format!("Failed to run `claude auth status`: {e}"),
            ..Default::default()
        },
        Err(_) => ClaudeCliAuthStatus {
            cli_installed: true,
            cli_path: Some(cli_path),
            logged_in: false,
            raw_note: "Timed out checking `claude auth status`.".to_string(),
            ..Default::default()
        },
    }
}

/// Launches Anthropic's official browser login flow (`claude auth login`) for Claude Pro/Max subscription.
pub async fn run_claude_cli_login() -> Result<ClaudeCliAuthStatus, String> {
    let Some(bin) = find_claude_cli_binary() else {
        return Err(
            "Claude Code CLI (`claude`) is not installed. Run: curl -fsSL https://claude.ai/install.sh | bash"
                .to_string(),
        );
    };

    let out = tokio::time::timeout(
        Duration::from_secs(180),
        tokio::process::Command::new(&bin)
            .args(["auth", "login"])
            .env_remove("ANTHROPIC_API_KEY")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output(),
    )
    .await
    .map_err(|_| "Claude Code login timed out after 3 minutes. Please try again.".to_string())?
    .map_err(|e| format!("Failed to start `claude auth login`: {e}"))?;

    let status = check_claude_cli_auth().await;
    if status.logged_in {
        Ok(status)
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        Err(if detail.is_empty() {
            "Claude Code login was not completed.".to_string()
        } else {
            format!("Claude Code login did not complete: {detail}")
        })
    }
}

/// Signs out of Claude Code CLI (`claude auth logout`).
pub async fn run_claude_cli_logout() -> Result<ClaudeCliAuthStatus, String> {
    let Some(bin) = find_claude_cli_binary() else {
        return Ok(ClaudeCliAuthStatus::default());
    };
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new(&bin)
            .args(["auth", "logout"])
            .env_remove("ANTHROPIC_API_KEY")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output(),
    )
    .await;
    Ok(check_claude_cli_auth().await)
}

pub fn curated_claude_subscription_models() -> Vec<ColibriModel> {
    let mut models: Vec<ColibriModel> = [
        ("claude-fable-5-2", "Fable 5.2 (Subscription)"),
        ("claude-opus-5-5", "Opus 5.5 (Subscription)"),
        ("claude-sonnet-5-5", "Sonnet 5.5 (Subscription)"),
        ("claude-haiku-5-5", "Haiku 5.5 (Subscription)"),
        ("best", "Claude Best (Auto Latest)"),
        ("opus", "Claude Opus (Auto Latest)"),
        ("sonnet", "Claude Sonnet (Auto Latest)"),
        ("haiku", "Claude Haiku (Auto Latest)"),
        ("default", "Claude Account Default"),
    ]
    .into_iter()
    .map(|(id, name)| make_claude_sub_model(id, name))
    .collect();

    // Also dynamically merge any exact Claude model IDs discovered in local `~/.claude/*` config/cache
    for discovered in discover_local_claude_cli_model_ids() {
        if !models.iter().any(|m| m.id.eq_ignore_ascii_case(&discovered)) {
            let pretty = colibri_ide_core::prettify_model_id(&discovered);
            models.push(make_claude_sub_model(&discovered, &format!("{pretty} (Subscription)")));
        }
    }
    models
}

fn make_claude_sub_model(id: &str, display_name: &str) -> ColibriModel {
    ColibriModel {
        id: id.to_string(),
        display_name: display_name.to_string(),
        local_path: None,
        family: "claude-code".to_string(),
        size_bytes: 0,
        context_length: Some(200_000),
        supports_vision: false,
        supports_tools: true,
        is_loaded: true,
        is_gguf: false,
    }
}

/// Discovers exact model IDs recently used or configured by the local `claude` CLI
/// from `~/.claude/settings.json` and `~/.claude/stats-cache.json`.
fn discover_local_claude_cli_model_ids() -> Vec<String> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut push_if_claude = |id: &str| {
        let clean = id.trim();
        if clean.starts_with("claude-")
            && !clean.contains(' ')
            && !found.iter().any(|x: &String| x.eq_ignore_ascii_case(clean))
        {
            found.push(clean.to_string());
        }
    };

    if let Ok(raw) = std::fs::read_to_string(home.join(".claude/settings.json"))
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
    {
        if let Some(m) = val.get("model").and_then(Value::as_str) {
            push_if_claude(m);
        }
        if let Some(arr) = val.get("availableModels").and_then(Value::as_array) {
            for item in arr {
                if let Some(m) = item.as_str() {
                    push_if_claude(m);
                }
            }
        }
    }

    if let Ok(raw) = std::fs::read_to_string(home.join(".claude/stats-cache.json"))
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && let Some(map) = val.get("modelUsage").and_then(Value::as_object)
    {
        for key in map.keys() {
            push_if_claude(key);
        }
    }

    found.sort_by(|a, b| b.cmp(a));
    found
}

pub fn parse_claude_auth_status_json(
    raw: &str,
    exit_ok: bool,
    cli_path: String,
) -> ClaudeCliAuthStatus {
    if let Ok(val) = serde_json::from_str::<Value>(raw) {
        let logged_in = val
            .get("loggedIn")
            .or_else(|| val.get("logged_in"))
            .and_then(Value::as_bool)
            .unwrap_or(exit_ok);
        let email = val
            .get("email")
            .or_else(|| val.pointer("/account/email"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let subscription_type = val
            .get("subscriptionType")
            .or_else(|| val.get("subscription_type"))
            .or_else(|| val.get("plan"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let auth_method = val
            .get("authMethod")
            .or_else(|| val.get("auth_method"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        return ClaudeCliAuthStatus {
            cli_installed: true,
            cli_path: Some(cli_path),
            logged_in,
            email,
            subscription_type,
            auth_method,
            raw_note: raw.to_string(),
        };
    }

    let lower = raw.to_lowercase();
    let logged_in = exit_ok && !lower.contains("not logged in") && !lower.contains("logged out");
    ClaudeCliAuthStatus {
        cli_installed: true,
        cli_path: Some(cli_path),
        logged_in,
        email: None,
        subscription_type: None,
        auth_method: logged_in.then(|| "claude.ai".to_string()),
        raw_note: raw.to_string(),
    }
}

/// Streams a completion via the official `claude` CLI using the user's Claude Code subscription.
#[allow(clippy::too_many_arguments)]
pub async fn stream_claude_cli_completion<F>(
    logs: &LogStore,
    model: &str,
    messages: &[Value],
    tools: Option<&[Value]>,
    thinking: ThinkingMode,
    cancel_rx: watch::Receiver<bool>,
    mut on_event: F,
) -> Result<CompletionResult, String>
where
    F: FnMut(StreamEvent),
{
    let Some(bin) = find_claude_cli_binary() else {
        return Err(
            "Claude Code CLI (`claude`) is not installed. Install it or switch to Anthropic API Key in Settings."
                .to_string(),
        );
    };

    let (mut system_prompt, user_transcript) = format_messages_for_claude_cli(messages);
    if let Some(tool_defs) = tools
        && !tool_defs.is_empty()
    {
        system_prompt.push_str(&format_tools_protocol_for_cli(tool_defs));
    }

    let mut cmd = tokio::process::Command::new(&bin);
    cmd.env_remove("ANTHROPIC_API_KEY")
        .args([
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--tools",
            "",
            "--strict-mcp-config",
            "--mcp-config",
            "{\"mcpServers\":{}}",
            "--max-turns",
            "1",
        ]);
    if !model.trim().is_empty() {
        cmd.args(["--model", model.trim()]);
    }
    if !system_prompt.trim().is_empty() {
        cmd.args(["--system-prompt", system_prompt.trim()]);
    }
    match thinking {
        ThinkingMode::Off => {
            cmd.env("MAX_THINKING_TOKENS", "0");
        }
        ThinkingMode::Low => {
            cmd.args(["--effort", "low"]);
            cmd.env("MAX_THINKING_TOKENS", "4000");
        }
        ThinkingMode::Medium => {
            cmd.args(["--effort", "medium"]);
            cmd.env("MAX_THINKING_TOKENS", "10000");
        }
        ThinkingMode::High => {
            cmd.args(["--effort", "high"]);
            cmd.env("MAX_THINKING_TOKENS", "20000");
        }
        ThinkingMode::XHigh => {
            cmd.args(["--effort", "high"]);
            cmd.env("MAX_THINKING_TOKENS", "32000");
        }
    }

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    logs.debug(
        "claude-code",
        format!(
            "SPAWN claude -p model={} effort={} msgs={} tools={}",
            model,
            thinking.label(),
            messages.len(),
            tools.map(|t| t.len()).unwrap_or(0)
        ),
    );

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed spawning Claude Code CLI: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(user_transcript.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Claude Code CLI stdout unavailable".to_string())?;
    let stderr = child.stderr.take();
    let stderr_task = tokio::spawn(async move {
        let mut buf = String::new();
        if let Some(mut err_r) = stderr {
            let mut r = BufReader::new(&mut err_r);
            let mut line = String::new();
            while r.read_line(&mut line).await.unwrap_or(0) > 0 {
                buf.push_str(&line);
                line.clear();
            }
        }
        buf
    });

    let mut lines = BufReader::new(stdout).lines();
    let mut reasoning = String::new();
    let mut content = String::new();
    let mut streamed_partial_text = false;
    let mut streamed_partial_thinking = false;
    let mut got_result = false;
    let mut usage = TokenUsage::default();
    let mut finish_reason = None;
    let mut cli_error: Option<String> = None;
    let started_at = Instant::now();
    let mut first_token_at: Option<Instant> = None;
    let mut cancel_watch = cancel_rx.clone();

    loop {
        if *cancel_watch.borrow() {
            let _ = child.kill().await;
            return Err("Cancelled by user".to_string());
        }
        let next_line = tokio::select! {
            _ = cancel_watch.changed() => {
                if *cancel_watch.borrow() {
                    let _ = child.kill().await;
                    return Err("Cancelled by user".to_string());
                }
                continue;
            }
            res = lines.next_line() => res,
        };
        let Ok(Some(line)) = next_line else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");
        match ev_type {
            "stream_event" => {
                if let Some(cb) = val.pointer("/event/content_block")
                    && cb.get("type").and_then(Value::as_str) == Some("thinking")
                    && let Some(t) = cb.get("thinking").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    first_token_at.get_or_insert_with(Instant::now);
                    streamed_partial_thinking = true;
                    reasoning.push_str(t);
                    on_event(StreamEvent::ThinkingDelta(t.to_string()));
                }
                if let Some(delta) = val.pointer("/event/delta") {
                    match delta.get("type").and_then(Value::as_str).unwrap_or("") {
                        "text_delta" => {
                            if let Some(t) = delta.get("text").and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                first_token_at.get_or_insert_with(Instant::now);
                                streamed_partial_text = true;
                                content.push_str(t);
                                // Avoid flooding the UI with raw tool-call XML or degenerate repetition tails
                                if !content.contains("<tool_call>")
                                    && !content.contains("<invoke ")
                                    && !content.contains("<antml:invoke ")
                                    && !content.contains("<function_calls>")
                                    && !content.contains(TOOL_CALL_STOP_SENTINEL)
                                {
                                    on_event(StreamEvent::ContentDelta(t.to_string()));
                                }
                                if should_early_stop_after_tool_calls(&content) {
                                    got_result = true;
                                    finish_reason = Some("tool_calls".to_string());
                                    break;
                                }
                            }
                        }
                        "thinking_delta" => {
                            if let Some(t) = delta.get("thinking").and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                first_token_at.get_or_insert_with(Instant::now);
                                streamed_partial_thinking = true;
                                reasoning.push_str(t);
                                on_event(StreamEvent::ThinkingDelta(t.to_string()));
                            }
                        }
                        _ => {}
                    }
                }
            }
            "assistant" => {
                if let Some(blocks) = val.pointer("/message/content").and_then(Value::as_array) {
                    for b in blocks {
                        let bt = b.get("type").and_then(Value::as_str).unwrap_or("");
                        if bt == "text"
                            && !streamed_partial_text
                            && let Some(t) = b.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            first_token_at.get_or_insert_with(Instant::now);
                            content.push_str(t);
                            on_event(StreamEvent::ContentDelta(t.to_string()));
                        } else if bt == "thinking"
                            && !streamed_partial_thinking
                            && let Some(t) = b.get("thinking").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            first_token_at.get_or_insert_with(Instant::now);
                            streamed_partial_thinking = true;
                            reasoning.push_str(t);
                            on_event(StreamEvent::ThinkingDelta(t.to_string()));
                        }
                    }
                }
            }
            "result" => {
                got_result = true;
                if val.get("is_error").and_then(Value::as_bool) == Some(true) {
                    let msg = val
                        .get("result")
                        .and_then(Value::as_str)
                        .unwrap_or("Claude Code CLI returned an error");
                    cli_error = Some(msg.to_string());
                } else if !streamed_partial_text
                    && content.is_empty()
                    && let Some(res_txt) = val.get("result").and_then(Value::as_str)
                    && !res_txt.is_empty()
                {
                    content.push_str(res_txt);
                    on_event(StreamEvent::ContentDelta(res_txt.to_string()));
                }
                if let Some(u) = val.get("usage") {
                    let inp = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                    let cache_r = u.get("cache_read_input_tokens").and_then(Value::as_u64).unwrap_or(0);
                    let cache_c = u.get("cache_creation_input_tokens").and_then(Value::as_u64).unwrap_or(0);
                    let out_t = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
                    usage.prompt_tokens = inp.saturating_add(cache_r).saturating_add(cache_c);
                    usage.completion_tokens = out_t;
                    usage.total_tokens = usage.prompt_tokens.saturating_add(out_t);
                    let elapsed = first_token_at
                        .map(|t| t.elapsed().as_secs_f64())
                        .filter(|&e| e >= 0.15)
                        .unwrap_or_else(|| started_at.elapsed().as_secs_f64())
                        .max(0.1);
                    if out_t > 0 {
                        usage.tokens_per_sec = out_t as f64 / elapsed;
                    }
                    on_event(StreamEvent::Usage(usage.clone()));
                }
                finish_reason = Some("stop".to_string());
                // Stop reading immediately once final `result` arrives so lingering subprocess
                // handles can NEVER stall the agent turn!
                break;
            }
            _ => {}
        }
    }

    // Reap child quickly; if it already emitted `result` and lingers, terminate immediately.
    let status = match tokio::time::timeout(Duration::from_millis(1500), child.wait()).await {
        Ok(Ok(st)) => Some(st),
        Ok(Err(e)) => return Err(format!("Claude Code CLI wait error: {e}")),
        Err(_) => {
            let _ = child.kill().await;
            None
        }
    };
    let stderr_txt = tokio::time::timeout(Duration::from_millis(400), stderr_task)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();

    if let Some(err) = cli_error {
        return Err(format!("Claude Code error: {err}"));
    }
    if !got_result
        && status.is_some_and(|st| !st.success())
        && content.is_empty()
    {
        let detail = stderr_txt.trim();
        let st_lbl = status.map(|s| s.to_string()).unwrap_or_else(|| "unknown".into());
        return Err(if detail.is_empty() {
            format!("Claude Code CLI exited with status {st_lbl}")
        } else {
            format!("Claude Code CLI error ({st_lbl}): {detail}")
        });
    }

    let (clean_content, tool_calls) = extract_cli_tool_calls(&content);
    for tc in &tool_calls {
        on_event(StreamEvent::ToolCallStarted {
            name: tc.name.clone(),
        });
    }

    Ok(CompletionResult {
        reasoning,
        thinking_signature: None,
        content: clean_content,
        tool_calls,
        usage,
        finish_reason,
    })
}

fn format_messages_for_claude_cli(messages: &[Value]) -> (String, String) {
    let mut system_parts = Vec::new();
    let mut turns = Vec::new();

    for msg in messages {
        let role = msg.get("role").and_then(Value::as_str).unwrap_or("user");
        let text = match msg.get("content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|p| {
                    if p.get("type").and_then(Value::as_str) == Some("text") {
                        p.get("text").and_then(Value::as_str).map(str::to_string)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        match role {
            "system" => {
                if !text.trim().is_empty() {
                    system_parts.push(text);
                }
            }
            "user" => {
                turns.push(format!("User:\n{text}"));
            }
            "assistant" => {
                let mut block = String::new();
                if !text.trim().is_empty() {
                    block.push_str(&text);
                }
                if let Some(tcs) = msg.get("tool_calls").and_then(Value::as_array) {
                    for tc in tcs {
                        let name = tc.pointer("/function/name").and_then(Value::as_str).unwrap_or("");
                        let args = tc.pointer("/function/arguments").and_then(Value::as_str).unwrap_or("{}");
                        if !name.is_empty() {
                            if !block.is_empty() {
                                block.push('\n');
                            }
                            block.push_str(&format!("<tool_call>{{\"name\":\"{name}\",\"arguments\":{args}}}</tool_call>"));
                        }
                    }
                }
                if !block.is_empty() {
                    turns.push(format!("Assistant:\n{block}"));
                }
            }
            "tool" => {
                let name = msg.get("name").and_then(Value::as_str).unwrap_or("tool");
                turns.push(format!("Tool Result (`{name}`):\n{text}"));
            }
            _ => {}
        }
    }

    let prompt = if turns.len() == 1 && turns[0].starts_with("User:\n") {
        turns[0].trim_start_matches("User:\n").to_string()
    } else {
        turns.join("\n\n---\n\n")
    };

    (system_parts.join("\n\n"), prompt)
}

const TOOL_CALL_STOP_SENTINEL: &str = "<<<END_TOOL_CALLS>>>";

fn format_tools_protocol_for_cli(tools: &[Value]) -> String {
    let mut out = String::from(
        "\n\n## YOUR ACTIVE COLIBRI IDE TOOLS (ALWAYS AVAILABLE VIA IDE BRIDGE)\n\
         You HAVE full live access to EVERY local Colibri Agents IDE tool listed below (files, commands, team board, delegation, browser, memory).\n\
         IGNORE any external claude.ai web connectors (such as Google Drive or Claude Docs) and NEVER tell the user you lack local file or team tools!\n\
         To call any IDE tool below, emit ONLY `<tool_call>` blocks with valid JSON:\n\
         `<tool_call>{\"name\":\"tool_name\",\"arguments\":{...}}</tool_call>`\n\
         STRICT RULES:\n\
         1. NEVER output `<invoke>`, `<parameter>`, or `<function_calls>` XML tags — ONLY `<tool_call>{...}</tool_call>`.\n\
         2. You may emit multiple `<tool_call>` blocks in one turn if they are independent.\n\
         3. IMMEDIATELY after your last `</tool_call>` block, output `<<<END_TOOL_CALLS>>>` on its own line and STOP generating. The Colibri IDE bridge executes your tool(s) on the user's machine and returns the real `Tool Result` on the next turn.\n\n",
    );
    for t in tools {
        let Some(f) = t.get("function") else { continue };
        let Some(name) = f.get("name").and_then(Value::as_str) else { continue };
        let desc = f.get("description").and_then(Value::as_str).unwrap_or("");
        let params = f.get("parameters").map(|p| p.to_string()).unwrap_or_else(|| "{}".into());
        out.push_str(&format!("- `{name}`: {desc} | params: {params}\n"));
    }
    out
}

/// Detects when Claude CLI has finished emitting tool call(s) and should stop immediately
/// instead of continuing to generate filler or degenerating into repeated tokens (`ipc\nipc\n...`).
fn should_early_stop_after_tool_calls(content: &str) -> bool {
    let has_complete_call = content.contains("</tool_call>")
        || content.contains("</invoke>")
        || content.contains("</antml:invoke>");
    if !has_complete_call {
        return false;
    }
    if content.contains(TOOL_CALL_STOP_SENTINEL)
        || content.contains("</function_calls>")
        || content.contains("</antml:function_calls>")
    {
        return true;
    }
    // Guard against token degeneration after a closing tool tag (e.g. `ipc\nipc\nipc\n...`)
    let tail = content
        .rfind("</tool_call>")
        .map(|p| &content[p + "</tool_call>".len()..])
        .or_else(|| content.rfind("</invoke>").map(|p| &content[p + "</invoke>".len()..]))
        .or_else(|| {
            content
                .rfind("</antml:invoke>")
                .map(|p| &content[p + "</antml:invoke>".len()..])
        })
        .unwrap_or("");
    let non_empty: Vec<&str> = tail
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if non_empty.len() >= 3 {
        let last = non_empty[non_empty.len() - 1];
        let prev1 = non_empty[non_empty.len() - 2];
        let prev2 = non_empty[non_empty.len() - 3];
        if last.len() <= 24 && last == prev1 && prev1 == prev2 {
            return true;
        }
    }
    false
}

/// Strips `<<<END_TOOL_CALLS>>>` and any trailing degenerate short-line repetition (e.g. `ipc\nipc\n...`).
fn strip_degenerate_tool_tail(s: &str) -> String {
    let without_sentinel = s.replace(TOOL_CALL_STOP_SENTINEL, "");
    let mut lines: Vec<&str> = without_sentinel.lines().collect();
    // Trim trailing repeated short tokens (like `ipc\nipc\nipc`) left over between/after tool calls
    let mut cleaned: Vec<&str> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let cur = lines[i].trim();
        if !cur.is_empty() && cur.len() <= 16 && !cur.contains(' ') {
            let mut run = 1usize;
            while i + run < lines.len() && lines[i + run].trim() == cur {
                run += 1;
            }
            if run >= 3 {
                i += run;
                continue;
            }
        }
        cleaned.push(lines[i]);
        i += 1;
    }
    lines.clear();
    cleaned.join("\n").trim().to_string()
}

fn extract_cli_tool_calls(content: &str) -> (String, Vec<ToolCall>) {
    let mut tool_calls = Vec::new();
    let mut clean = String::new();
    let mut rest = content;
    let mut idx = 0usize;

    // 1. Parse `<tool_call>{"name":"...","arguments":{...}}</tool_call>` blocks
    while let Some(start) = rest.find("<tool_call>") {
        clean.push_str(&rest[..start]);
        let after_open = &rest[start + "<tool_call>".len()..];
        let Some(end) = after_open.find("</tool_call>") else {
            clean.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let raw_json = after_open[..end].trim();
        if let Ok(v) = serde_json::from_str::<Value>(raw_json)
            && let Some(name) = v.get("name").and_then(Value::as_str)
            && !name.trim().is_empty()
        {
            let args = match v.get("arguments") {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => "{}".to_string(),
            };
            idx += 1;
            tool_calls.push(ToolCall {
                id: format!("claude_cli_tc_{idx}"),
                name: name.trim().to_string(),
                arguments: args,
                extra_content: None,
            });
        }
        rest = &after_open[end + "</tool_call>".len()..];
    }
    clean.push_str(rest);

    // 2. Also parse Anthropic XML `<invoke name="..."><parameter name="...">...</parameter></invoke>`
    //    blocks (which Claude models sometimes emit natively alongside or instead of `<tool_call>`).
    if clean.contains("<invoke ") || clean.contains("<antml:invoke ") {
        let (stripped, xml_calls) = extract_anthropic_xml_invokes(&clean, idx);
        if !xml_calls.is_empty() {
            clean = stripped;
            tool_calls.extend(xml_calls);
        }
    }

    (strip_degenerate_tool_tail(&clean), tool_calls)
}

fn extract_anthropic_xml_invokes(content: &str, start_idx: usize) -> (String, Vec<ToolCall>) {
    let mut calls = Vec::new();
    let mut clean = String::new();
    let mut rest = content;
    let mut idx = start_idx;

    loop {
        let open_pos = rest
            .find("<invoke ")
            .map(|p| (p, "</invoke>"))
            .or_else(|| rest.find("<antml:invoke ").map(|p| (p, "</antml:invoke>")));
        let Some((start, close_tag)) = open_pos else {
            clean.push_str(rest);
            break;
        };
        clean.push_str(&rest[..start]);
        let after_start = &rest[start..];
        let Some(tag_end) = after_start.find('>') else {
            clean.push_str(after_start);
            break;
        };
        let header = &after_start[..tag_end];
        let body_start = &after_start[tag_end + 1..];
        let Some(close_pos) = body_start.find(close_tag) else {
            clean.push_str(after_start);
            break;
        };
        let body = &body_start[..close_pos];
        if let Some(name) = extract_xml_attr(header, "name") {
            let mut args_map = serde_json::Map::new();
            let mut p_rest = body;
            while let Some(ps) = p_rest
                .find("<parameter ")
                .or_else(|| p_rest.find("<antml:parameter "))
            {
                let p_after = &p_rest[ps..];
                let Some(p_gt) = p_after.find('>') else { break };
                let p_hdr = &p_after[..p_gt];
                let p_body = &p_after[p_gt + 1..];
                let p_close = if p_hdr.starts_with("<antml:") {
                    "</antml:parameter>"
                } else {
                    "</parameter>"
                };
                let Some(pe) = p_body.find(p_close) else { break };
                if let Some(param_name) = extract_xml_attr(p_hdr, "name") {
                    let raw_val = p_body[..pe].trim();
                    let json_val = serde_json::from_str::<Value>(raw_val)
                        .unwrap_or_else(|_| Value::String(raw_val.to_string()));
                    args_map.insert(param_name, json_val);
                }
                p_rest = &p_body[pe + p_close.len()..];
            }
            idx += 1;
            calls.push(ToolCall {
                id: format!("claude_cli_tc_{idx}"),
                name,
                arguments: Value::Object(args_map).to_string(),
                extra_content: None,
            });
        }
        rest = &body_start[close_pos + close_tag.len()..];
    }

    let cleaned = clean
        .replace("<function_calls>", "")
        .replace("</function_calls>", "")
        .replace("<antml:function_calls>", "")
        .replace("</antml:function_calls>", "");
    (cleaned, calls)
}

fn extract_xml_attr(tag_header: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = tag_header.find(&needle)? + needle.len();
    let end = tag_header[start..].find('"')?;
    let val = tag_header[start..start + end].trim();
    (!val.is_empty()).then(|| val.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_claude_auth_status_json_payload() {
        let raw = r#"{"loggedIn":true,"authMethod":"claude.ai","email":"dev@tenthousand.io","subscriptionType":"max"}"#;
        let st = parse_claude_auth_status_json(raw, true, "/usr/local/bin/claude".into());
        assert!(st.cli_installed);
        assert!(st.logged_in);
        assert_eq!(st.email.as_deref(), Some("dev@tenthousand.io"));
        assert_eq!(st.subscription_type.as_deref(), Some("max"));
        assert_eq!(st.summary_badge(), "dev@tenthousand.io (max)");
    }

    #[test]
    fn extracts_xml_tool_calls_from_claude_cli_stream() {
        let text = "Inspecting workspace:\n<tool_call>{\"name\":\"list_dir\",\"arguments\":{\"path\":\".\"}}</tool_call>\nDone.";
        let (clean, tcs) = extract_cli_tool_calls(text);
        assert_eq!(tcs.len(), 1);
        assert_eq!(tcs[0].name, "list_dir");
        assert_eq!(tcs[0].arguments, "{\"path\":\".\"}");
        assert!(!clean.contains("<tool_call>"));

        let invoke_xml = "Checking docs:\n<function_calls><invoke name=\"memory_search\"><parameter name=\"query\">Meridian Labs design spec</parameter><parameter name=\"limit\">5</parameter></invoke></function_calls>";
        let (clean2, tcs2) = extract_cli_tool_calls(invoke_xml);
        assert_eq!(tcs2.len(), 1);
        assert_eq!(tcs2[0].name, "memory_search");
        let parsed: Value = serde_json::from_str(&tcs2[0].arguments).unwrap();
        assert_eq!(parsed["query"], "Meridian Labs design spec");
        assert_eq!(parsed["limit"], 5);
        assert!(!clean2.contains("<parameter"));
    }

    #[test]
    fn early_stop_detects_sentinel_and_ipc_degeneration() {
        assert!(!should_early_stop_after_tool_calls("Thinking about it..."));
        assert!(should_early_stop_after_tool_calls(
            "<tool_call>{\"name\":\"read_file\",\"arguments\":{\"path\":\"a.md\"}}</tool_call>\n<<<END_TOOL_CALLS>>>"
        ));
        let ipc_spam = "<invoke name=\"read_file\"><parameter name=\"path\">docs/notes.md</parameter></invoke>\nipc\nipc\nipc\n";
        assert!(should_early_stop_after_tool_calls(ipc_spam));
        let (clean, tcs) = extract_cli_tool_calls(ipc_spam);
        assert_eq!(tcs.len(), 1);
        assert_eq!(tcs[0].name, "read_file");
        assert!(!clean.contains("ipc"), "degenerate ipc lines should be stripped: {clean:?}");
    }

    #[test]
    fn formats_system_and_multi_turn_history_for_cli() {
        let msgs = vec![
            json!({"role": "system", "content": "You are Frontend Engineer."}),
            json!({"role": "user", "content": "Fix header"}),
        ];
        let (sys, prompt) = format_messages_for_claude_cli(&msgs);
        assert_eq!(sys, "You are Frontend Engineer.");
        assert_eq!(prompt, "Fix header");
    }
}
