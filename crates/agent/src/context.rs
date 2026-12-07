//! Context window management, `CLAUDE.md`/`AGENTS.md` project rule discovery,
//! automatic compaction for local LLMs, and malformed JSON / `<tool_call>` fallback recovery.

use colibri_ide_core::{ToolCall, truncate_str};
use regex::Regex;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::OnceLock;

/// Fast conservative token estimator (~3.6 chars/token across code + Russian/English prose).
pub fn estimate_tokens(text: &str) -> usize {
    (text.chars().count() / 3).max(1)
}

pub fn estimate_messages_tokens(messages: &[Value]) -> usize {
    messages
        .iter()
        .map(|m| estimate_tokens(&m.to_string()) + 6)
        .sum()
}

/// Discovers project-level persistent agent rules (`CLAUDE.md`, `AGENTS.md`, `.colibri/rules/*.md`).
pub fn discover_project_instructions(workspace: &Path) -> String {
    let mut parts = Vec::new();
    for rel in ["CLAUDE.md", "AGENTS.md", ".colibri/INSTRUCTIONS.md"] {
        let p = workspace.join(rel);
        if let Ok(raw) = std::fs::read_to_string(&p) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                parts.push(format!("### Project Instructions (`{rel}`)\n{}", truncate_str(trimmed, 3500)));
            }
        }
    }
    let rules_dir = workspace.join(".colibri").join("rules");
    if let Ok(rd) = std::fs::read_dir(&rules_dir) {
        let mut files: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "md")).collect();
        files.sort();
        for p in files.into_iter().take(6) {
            if let Ok(raw) = std::fs::read_to_string(&p) {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("rule.md");
                parts.push(format!("### Rule (`{name}`)\n{}", truncate_str(raw.trim(), 1500)));
            }
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("\n{}\n", parts.join("\n\n"))
    }
}

/// Compacts `messages` to stay well inside `budget_tokens` while keeping:
/// 1) index 0 (`system` prompt) byte-identical for **KV-cache prefix reuse**;
/// 2) a compact bullet digest of dropped middle turns;
/// 3) the newest `keep_tail` messages intact.
///
/// Returns `(compacted_messages, dropped_count)`.
pub fn compact_api_messages(messages: &[Value], budget_tokens: usize, keep_tail: usize) -> (Vec<Value>, usize) {
    let current = estimate_messages_tokens(messages);
    if current <= budget_tokens || messages.len() <= keep_tail + 2 {
        return (messages.to_vec(), 0);
    }

    let mut out = Vec::with_capacity(keep_tail + 2);
    let has_system = messages
        .first()
        .and_then(|m| m.get("role"))
        .and_then(|r| r.as_str())
        == Some("system");
    let middle_start = if has_system {
        out.push(messages[0].clone());
        1
    } else {
        0
    };

    let mut tail_start = messages.len().saturating_sub(keep_tail.max(2));
    // Never start the kept tail with orphan `role: "tool"` messages whose matching
    // `assistant` (`tool_calls`) was compacted away — Gemini/OpenAI/Anthropic reject HTTP 400.
    while tail_start < messages.len()
        && messages[tail_start].get("role").and_then(Value::as_str) == Some("tool")
    {
        tail_start += 1;
    }
    if tail_start <= middle_start {
        return (messages.to_vec(), 0);
    }

    let dropped = &messages[middle_start..tail_start];
    let mut digest = format!(
        "[Compacted {} earlier conversation step(s) to preserve local context window:]\n",
        dropped.len()
    );
    for m in dropped {
        let role = m.get("role").and_then(|r| r.as_str()).unwrap_or("msg");
        let name = m.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let text = match m.get("content") {
            Some(Value::String(s)) => truncate_str(s.trim(), 160),
            Some(v) => truncate_str(&v.to_string(), 140),
            None => String::new(),
        };
        if !text.is_empty() {
            if name.is_empty() {
                digest.push_str(&format!("- {role}: {text}\n"));
            } else {
                digest.push_str(&format!("- tool `{name}`: {text}\n"));
            }
        }
        if digest.len() > 3600 {
            digest.push_str("- ... (older tool outputs omitted)\n");
            break;
        }
    }
    out.push(json!({ "role": "user", "content": digest }));
    out.extend_from_slice(&messages[tail_start..]);
    (out, dropped.len())
}

/// Parses JSON arguments tolerantly, repairing common local-LLM syntax hiccups
/// (markdown code fences, trailing commas, leading/trailing chatter).
pub fn parse_json_tolerant(raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(json!({}));
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Ok(v);
    }
    // Strip markdown fences if present
    let stripped = trimmed
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if let Ok(v) = serde_json::from_str::<Value>(stripped) {
        return Ok(v);
    }
    // Extract first `{...}` object and strip trailing commas before `}` or `]`
    if let (Some(a), Some(b)) = (stripped.find('{'), stripped.rfind('}'))
        && a < b
    {
        let slice = &stripped[a..=b];
        static TRAILING_COMMA: OnceLock<Regex> = OnceLock::new();
        let re = TRAILING_COMMA.get_or_init(|| Regex::new(r",\s*([}\]])").unwrap());
        let repaired = re.replace_all(slice, "$1");
        if let Ok(v) = serde_json::from_str::<Value>(&repaired) {
            return Ok(v);
        }
    }
    Err(format!("Invalid JSON arguments: {}", truncate_str(trimmed, 160)))
}

/// Recovers inline `<tool_call>{"name": "...", "arguments": {...}}</tool_call>` blocks
/// when a local model emits tool calls in plain text instead of OpenAI `delta.tool_calls`.
pub fn extract_fallback_tool_calls(content: &str) -> Vec<ToolCall> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?s)<tool_call>\s*(\{.*?\})\s*</tool_call>").unwrap());
    let mut out = Vec::new();
    for (idx, caps) in re.captures_iter(content).enumerate() {
        let Some(m) = caps.get(1) else { continue };
        let Ok(v) = parse_json_tolerant(m.as_str()) else { continue };
        let Some(name) = v.get("name").and_then(|n| n.as_str()) else { continue };
        let args = match v.get("arguments") {
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
            None => "{}".to_string(),
        };
        out.push(ToolCall {
            id: format!("fallback_tc_{idx}"),
            name: name.to_string(),
            arguments: args,
            extra_content: None,
        });
    }
    out
}
