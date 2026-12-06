mod builtins;
mod selection;

pub use selection::{
    AgentSkillSelection, build_skills_prompt_section, build_skills_prompt_section_for_workspace,
    build_strict_guardrails_section, select_skills_for_agent, select_skills_with_awarded,
    workspace_is_rust_project, workspace_skill_catalog_for_planner,
};

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillScope {
    Workspace,
    Global,
    Builtin,
}

impl SkillScope {
    pub fn label(&self) -> &'static str {
        match self {
            SkillScope::Workspace => "Workspace",
            SkillScope::Global => "Global",
            SkillScope::Builtin => "Built-in",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSkillOverride {
    pub enabled: bool,
    pub pinned: bool,
    pub strict: bool,
}

/// Applies per-chat skill overrides on top of the global/workspace skill catalog.
pub fn apply_chat_overrides(
    global_skills: &[Skill],
    overrides: &std::collections::HashMap<String, ChatSkillOverride>,
) -> Vec<Skill> {
    let mut out: Vec<Skill> = global_skills
        .iter()
        .cloned()
        .map(|mut s| {
            if let Some(ov) = overrides.get(&s.name) {
                s.enabled = ov.enabled;
                s.pinned = ov.pinned;
                s.strict = ov.strict;
            }
            s
        })
        .collect();
    out.sort_by(|a, b| {
        b.strict
            .cmp(&a.strict)
            .then_with(|| b.pinned.cmp(&a.pinned))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub body: String,
    pub path: Option<PathBuf>,
    pub scope: SkillScope,
    pub allowed_tools: Vec<String>,
    pub enabled: bool,
    pub pinned: bool,
    /// When `strict && enabled`, injected as mandatory non-negotiable engineering guardrails
    /// into every agent system prompt and the Auto-Scale Swarm Orchestrator.
    pub strict: bool,
}

impl Skill {
    pub fn slash_command(&self) -> String {
        format!("/{}", self.name)
    }
}

/// Discovers Claude-compatible `SKILL.md` files (and `.claude/commands/*.md`)
/// across workspace and global directories, plus embedded Rust architecture skills.
pub fn discover_skills(workspace: &Path) -> Vec<Skill> {
    let mut skills = Vec::new();
    let mut seen = HashSet::new();

    for root in [
        workspace.join(".claude").join("skills"),
        workspace.join(".colibri").join("skills"),
        workspace.join(".agents").join("skills"),
    ] {
        scan_skill_dir(&root, SkillScope::Workspace, &mut skills, &mut seen);
    }
    scan_command_md_dir(
        &workspace.join(".claude").join("commands"),
        SkillScope::Workspace,
        &mut skills,
        &mut seen,
    );

    if let Some(home) = dirs::home_dir() {
        for root in [
            home.join(".claude").join("skills"),
            home.join(".colibri").join("skills"),
            home.join(".agents").join("skills"),
        ] {
            scan_skill_dir(&root, SkillScope::Global, &mut skills, &mut seen);
        }
        scan_command_md_dir(
            &home.join(".claude").join("commands"),
            SkillScope::Global,
            &mut skills,
            &mut seen,
        );
    }

    for builtin in builtins::builtin_skills() {
        if seen.insert(builtin.name.to_lowercase()) {
            skills.push(builtin);
        }
    }

    // Sort: strict & pinned skills first, then alphabetical
    skills.sort_by(|a, b| {
        b.strict
            .cmp(&a.strict)
            .then_with(|| b.pinned.cmp(&a.pinned))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    skills
}

fn scan_skill_dir(root: &Path, scope: SkillScope, out: &mut Vec<Skill>, seen: &mut HashSet<String>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let file = p.join("SKILL.md");
            if file.is_file()
                && let Ok(raw) = std::fs::read_to_string(&file)
            {
                let fallback = p.file_name().and_then(|n| n.to_str()).unwrap_or("unnamed-skill").to_string();
                let skill = parse_skill_md(&raw, &fallback, Some(file), scope.clone());
                if seen.insert(skill.name.to_lowercase()) {
                    out.push(skill);
                }
            }
        } else if p.extension().and_then(|e| e.to_str()) == Some("md")
            && let Ok(raw) = std::fs::read_to_string(&p)
        {
            let fallback = p.file_stem().and_then(|n| n.to_str()).unwrap_or("unnamed-skill").to_string();
            let skill = parse_skill_md(&raw, &fallback, Some(p), scope.clone());
            if seen.insert(skill.name.to_lowercase()) {
                out.push(skill);
            }
        }
    }
}

fn scan_command_md_dir(root: &Path, scope: SkillScope, out: &mut Vec<Skill>, seen: &mut HashSet<String>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.extension().and_then(|e| e.to_str()) == Some("md")
            && let Ok(raw) = std::fs::read_to_string(&p)
        {
            let fallback = p.file_stem().and_then(|n| n.to_str()).unwrap_or("cmd").to_string();
            let skill = parse_skill_md(&raw, &fallback, Some(p), scope.clone());
            if seen.insert(skill.name.to_lowercase()) {
                out.push(skill);
            }
        }
    }
}

pub fn parse_skill_md(raw: &str, fallback_name: &str, path: Option<PathBuf>, scope: SkillScope) -> Skill {
    let trimmed = raw.trim_start_matches('\u{feff}');
    let mut name = sanitize_skill_name(fallback_name);
    let mut description = String::new();
    let mut allowed_tools = Vec::new();
    let mut pinned = false;
    let mut strict = false;
    let mut body = trimmed.to_string();

    if let Some(after_open) = trimmed.strip_prefix("---\n").or_else(|| trimmed.strip_prefix("---\r\n"))
        && let Some(close_idx) = after_open.find("\n---")
    {
        let fm = &after_open[..close_idx];
        body = after_open[close_idx + "\n---".len()..]
            .trim_start_matches(['\r', '\n'])
            .to_string();

        for line in fm.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if let Some((k, v)) = line.split_once(':') {
                let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                match k.trim().to_lowercase().as_str() {
                    "name" if !val.is_empty() => name = sanitize_skill_name(&val),
                    "description" => description = val,
                    "pinned" | "always-apply" | "always_apply" => pinned = parse_bool(&val),
                    "strict" | "enforce" => {
                        strict = parse_bool(&val);
                        if strict {
                            pinned = true;
                        }
                    }
                    "allowed-tools" | "allowed_tools" | "tools" => {
                        allowed_tools = val
                            .trim_matches(|c| c == '[' || c == ']')
                            .split(',')
                            .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                    }
                    _ => {}
                }
            }
        }
    }

    if description.is_empty() {
        description = body
            .lines()
            .find(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))
            .unwrap_or("Custom agent skill")
            .trim()
            .chars()
            .take(140)
            .collect();
    }

    Skill {
        name,
        description,
        body,
        path,
        scope,
        allowed_tools,
        enabled: true,
        pinned,
        strict,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn save_skill_to_disk(
    workspace: &Path,
    global: bool,
    name: &str,
    description: &str,
    allowed_tools: &str,
    body: &str,
    pinned: bool,
    strict: bool,
) -> Result<PathBuf, String> {
    let clean = sanitize_skill_name(name);
    if clean.is_empty() {
        return Err("Skill name cannot be empty".to_string());
    }
    let root = if global {
        dirs::home_dir()
            .ok_or_else(|| "Could not determine home directory".to_string())?
            .join(".claude")
            .join("skills")
    } else {
        workspace.join(".claude").join("skills")
    };
    let dir = root.join(&clean);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;
    let file = dir.join("SKILL.md");

    let mut content = format!("---\nname: {clean}\ndescription: {}\n", description.trim());
    if !allowed_tools.trim().is_empty() {
        content.push_str(&format!("allowed-tools: {}\n", allowed_tools.trim()));
    }
    if pinned || strict {
        content.push_str("pinned: true\n");
    }
    if strict {
        content.push_str("strict: true\n");
    }
    content.push_str("---\n\n");
    content.push_str(body.trim());
    content.push('\n');

    std::fs::write(&file, content).map_err(|e| format!("Failed to write {}: {e}", file.display()))?;
    Ok(file)
}

pub fn expand_slash_skill(prompt: &str, skills: &[Skill]) -> (String, Option<String>) {
    let trimmed = prompt.trim_start();
    if !trimmed.starts_with('/') {
        return (prompt.to_string(), None);
    }
    let mut parts = trimmed[1..].splitn(2, char::is_whitespace);
    let cmd = parts.next().unwrap_or("").trim().to_lowercase();
    let rest = parts.next().unwrap_or("").trim();

    if let Some(skill) = skills.iter().find(|s| s.enabled && s.name.to_lowercase() == cmd) {
        let req = if rest.is_empty() {
            "Execute this skill for the current workspace."
        } else {
            rest
        };
        let expanded = format!(
            "[Activated Skill: /{}]\nFollow these skill instructions strictly:\n---\n{}\n---\n\nUser Request:\n{req}",
            skill.name,
            skill.body.trim()
        );
        return (expanded, Some(skill.name.clone()));
    }
    (prompt.to_string(), None)
}

pub fn sanitize_skill_name(raw: &str) -> String {
    raw.trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn parse_bool(s: &str) -> bool {
    matches!(s.trim().to_lowercase().as_str(), "true" | "yes" | "1" | "on")
}
