//! Claude Code-style Owner Personalization & Auto-Learning Memory:
//! - Stores every learned owner taste, coding style, workflow habit, and correction BOTH in
//!   SQLite (WAL + FTS5 + binary vector BLOBs under `OWNER_WORKSPACE_KEY`) AND as human-readable
//!   Markdown files inside `<data_dir>/memory/*.md` with an auto-maintained `MEMORY.md` index.
//! - Scales cleanly to 200+ personal memory files by retrieving only the compact core profile
//!   plus the top-K contextually relevant memories per prompt (minimal token usage!).

use crate::embed::{cosine_similarity, offline_embed};
use crate::episodic::{MemoryEntry, MemoryKind};
use chrono::Local;
use colibri_ide_core::truncate_str;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const OWNER_WORKSPACE_KEY: &str = "__owner_profile__";

/// Returns true for internal agent/planner delegation prompts that must NEVER be stored or injected
/// as personal Owner Preferences.
pub fn is_internal_delegation_noise(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    lower.starts_with("the user greeted")
        || lower.starts_with("[delegated from")
        || lower.starts_with("mission goal:")
        || lower.contains("greet them back")
        || lower.contains("owned files (edit only")
}

/// Lightweight heuristic detector for explicit owner preferences/corrections in a prompt
/// (0 tokens, instant, works even when the LLM distiller is skipped or offline).
pub fn detect_explicit_preference_signal(prompt: &str) -> Option<(MemoryKind, String, String, Vec<String>)> {
    let trimmed = prompt.trim();
    if trimmed.len() < 12 || trimmed.len() > 600 || is_internal_delegation_noise(trimmed) {
        return None;
    }
    let lower = trimmed.to_lowercase();

    let feedback_markers = [
        "не надо ",
        "не используй",
        "никогда не ",
        "нахрен не нужно",
        "не ставь",
        "don't use ",
        "never use ",
        "stop using ",
        "avoid using ",
        "вместо этого",
        "лучше без ",
    ];
    let pref_markers = [
        "запомни",
        "всегда делай",
        "всегда используй",
        "я предпочитаю",
        "мой стиль",
        "на чистом ",
        "без webview",
        "remember that",
        "always use ",
        "i prefer ",
        "my preference",
    ];

    let is_feedback = feedback_markers.iter().any(|m| lower.contains(m));
    let is_pref = pref_markers.iter().any(|m| lower.contains(m));
    if !is_feedback && !is_pref {
        return None;
    }

    let kind = if is_feedback {
        MemoryKind::Feedback
    } else {
        MemoryKind::Preference
    };
    let first_line = trimmed.lines().find(|l| !l.trim().is_empty()).unwrap_or(trimmed).trim();
    let title = truncate_str(first_line, 56);
    let mut tags = vec!["auto-captured".to_string()];
    if is_feedback {
        tags.push("correction".to_string());
    } else {
        tags.push("taste".to_string());
    }
    Some((kind, title, trimmed.to_string(), tags))
}

/// Builds the compact LLM distillation prompt to extract lasting owner taste/style/corrections
/// from a `(user_prompt, assistant_reply)` pair.
pub fn build_owner_distillation_prompt(user_prompt: &str, assistant_summary: &str) -> String {
    format!(
        "Analyze this user interaction in a local coding IDE.\n\
         Extract ONLY durable personal preferences, coding taste, architecture habits, language/tone preferences, or corrections to remember about the owner in future chats.\n\
         Ignore one-off bug details or ephemeral task instructions.\n\
         Respond with ONLY valid JSON:\n\
         - If nothing durable about the owner was revealed: {{\"learned\": false}}\n\
         - If a durable preference/correction was revealed:\n\
           {{\"learned\": true, \"kind\": \"preference|feedback\", \"title\": \"3-7 word rule title\", \"rule\": \"1-2 concise sentences capturing the owner's preference/habit\", \"tags\": [\"tag1\", \"tag2\"]}}\n\n\
         User prompt:\n{}\n\n\
         Assistant response summary:\n{}",
        truncate_str(user_prompt, 800),
        truncate_str(assistant_summary, 400)
    )
}

/// Parses the JSON returned by the background LLM preference distiller.
pub fn parse_distilled_memory(raw: &str) -> Option<(MemoryKind, String, String, Vec<String>)> {
    let a = raw.find('{')?;
    let b = raw.rfind('}')?;
    if a >= b {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(&raw[a..=b]).ok()?;
    if val.get("learned").and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    let title = val.get("title")?.as_str()?.trim().to_string();
    let rule = val.get("rule")?.as_str()?.trim().to_string();
    if title.len() < 3 || rule.len() < 8 {
        return None;
    }
    let kind = val
        .get("kind")
        .and_then(|v| v.as_str())
        .map(MemoryKind::from_str_loose)
        .unwrap_or(MemoryKind::Preference);
    let tags = val
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_lowercase()))
                .filter(|s| !s.is_empty())
                .take(6)
                .collect()
        })
        .unwrap_or_default();
    Some((kind, title, rule, tags))
}

/// Checks if a nearly identical owner memory already exists (by slug/title or cosine > 0.86)
/// so auto-learning never creates duplicate clutter across hundreds of prompts.
pub fn is_duplicate_memory(existing: &[MemoryEntry], title: &str, content: &str) -> bool {
    let slug = memory_slug(title);
    let candidate_vec = offline_embed(&format!("{title} {content}"));
    existing.iter().any(|e| {
        memory_slug(&e.title) == slug
            || e.content.eq_ignore_ascii_case(content.trim())
            || cosine_similarity(&candidate_vec, &e.vector) > 0.86
    })
}

/// Creates a `MemoryEntry` scoped globally to the owner profile (`OWNER_WORKSPACE_KEY`).
pub fn make_owner_entry(
    kind: MemoryKind,
    title: impl Into<String>,
    content: impl Into<String>,
    tags: Vec<String>,
) -> MemoryEntry {
    let title = title.into();
    let content = content.into();
    let combined = format!("{} {} {} {}", kind.label(), title, content, tags.join(" "));
    MemoryEntry {
        id: format!("own-{}", &Uuid::new_v4().to_string()[..8]),
        workspace_key: OWNER_WORKSPACE_KEY.to_string(),
        kind,
        title,
        content,
        tags,
        files: Vec::new(),
        created_at: Local::now(),
        vector: offline_embed(&combined),
    }
}

/// Writes an owner memory entry as a clean Claude-compatible Markdown file into `<data_dir>/memory/<slug>.md`
/// and refreshes the `<data_dir>/memory/MEMORY.md` index!
pub fn sync_owner_markdown_mirror(memory_dir: &Path, entries: &[MemoryEntry]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(memory_dir).map_err(|e| format!("create memory dir failed: {e}"))?;

    let mut index_md = format!(
        "# Owner Memory Index ({} memories)\n\n\
         Automatically learned from your prompts, corrections, and preferences.\n\
         Every entry is indexed in SQLite (WAL + FTS5 + binary vectors) for instant low-token recall.\n\n",
        entries.len()
    );

    for e in entries {
        let slug = format!("{}_{}", memory_slug(&e.title), e.id.replace("own-", ""));
        let filename = format!("{slug}.md");
        let file_path = memory_dir.join(&filename);
        let tags_line = if e.tags.is_empty() {
            String::new()
        } else {
            format!("tags: [{}]\n", e.tags.join(", "))
        };
        let md = format!(
            "---\n\
             id: {}\n\
             name: {}\n\
             type: {}\n\
             created_at: {}\n\
             {tags_line}---\n\n\
             {}\n",
            e.id,
            e.title,
            e.kind.label(),
            e.created_at.format("%Y-%m-%d %H:%M"),
            e.content
        );
        let _ = std::fs::write(&file_path, md);
        index_md.push_str(&format!(
            "- [{}]({}) — [{}] {}\n",
            e.title,
            filename,
            e.kind.label(),
            truncate_str(&e.content, 120)
        ));
    }

    let index_path = memory_dir.join("MEMORY.md");
    std::fs::write(&index_path, index_md).map_err(|e| format!("write MEMORY.md failed: {e}"))?;
    Ok(index_path)
}

pub fn memory_slug(title: &str) -> String {
    let mut s: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_lowercase().next().unwrap_or('_')
            } else {
                '_'
            }
        })
        .collect();
    while s.contains("__") {
        s = s.replace("__", "_");
    }
    let trimmed = s.trim_matches('_');
    let clipped: String = trimmed.chars().take(36).collect();
    if clipped.is_empty() {
        "memory".to_string()
    } else {
        clipped
    }
}
