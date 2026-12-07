//! Workspace-aware, role-scoped, and planner-awarded skill filtering & prompt formatting.

use super::{Skill, SkillScope};
use std::path::Path;

/// Returns true when `workspace` looks like a Rust project (root `Cargo.toml` or immediate crate subdir).
pub fn workspace_is_rust_project(workspace: &Path) -> bool {
    if workspace.join("Cargo.toml").is_file() {
        return true;
    }
    let Ok(rd) = std::fs::read_dir(workspace) else {
        return false;
    };
    rd.flatten()
        .take(32)
        .any(|e| e.path().is_dir() && e.path().join("Cargo.toml").is_file())
}

fn skill_applies_to_workspace(skill: &Skill, is_rust_ws: bool) -> bool {
    if skill.scope == SkillScope::Builtin && skill.name.starts_with("rust-") {
        return is_rust_ws;
    }
    true
}

/// Result of filtering workspace skills for a specific agent role and task prompt.
#[derive(Debug, Clone, Default)]
pub struct AgentSkillSelection {
    pub included: Vec<Skill>,
    pub strict_names: Vec<String>,
    pub pinned_names: Vec<String>,
    pub on_demand_names: Vec<String>,
    pub excluded_names: Vec<String>,
}

/// Returns true if a built-in skill is relevant for `(role, prompt_hint, is_rust_ws)`.
/// Keeps non-engineering specialists free of irrelevant Rust / mobile / benchmark / debug skills.
fn builtin_skill_relevant_for_agent(
    skill_name: &str,
    role_lower: &str,
    prompt_lower: &str,
    is_rust_ws: bool,
) -> bool {
    let is_tech_lead = role_lower.contains("lead")
        || role_lower.contains("architect")
        || role_lower.contains("cto");
    let is_orchestrator = role_lower.contains("orchestrator");
    let is_qa = role_lower.contains("qa") || role_lower.contains("test");
    let is_brand_only = role_lower.contains("brand")
        && !role_lower.contains("ui")
        && !role_lower.contains("ux")
        && !role_lower.contains("frontend")
        && !role_lower.contains("engineer");
    let is_frontend_or_uiux = !is_brand_only
        && (role_lower.contains("ui")
            || role_lower.contains("ux")
            || role_lower.contains("frontend"));
    let is_backend_or_systems = role_lower.contains("rust")
        || role_lower.contains("backend")
        || role_lower.contains("fullstack")
        || role_lower.contains("systems")
        || role_lower.contains("devops")
        || role_lower.contains("security")
        || role_lower.contains("engineer");
    let is_non_code_role = role_lower.contains("product")
        || role_lower.contains("copy")
        || role_lower.contains("market")
        || role_lower.contains("seo")
        || role_lower.contains("growth")
        || (role_lower.contains("design") && !role_lower.contains("engineer"));

    let mentions_mobile = [
        "ios", "android", "mobile", "iphone", "ipad", "simulator", "emulator", "adb", "xcode",
        "flutter", "react native", "swift", "kotlin",
    ]
    .iter()
    .any(|k| prompt_lower.contains(k));
    let mentions_testing = [
        "test", "qa", "e2e", "verify", "audit", "bug", "regression", "тест", "провер", "баг",
    ]
    .iter()
    .any(|k| prompt_lower.contains(k));
    let mentions_ui = [
        "ui", "ux", "css", "html", "layout", "design", "landing", "button", "page", "responsive",
        "дизайн", "верст", "лендинг", "интерфейс", "кнопк",
    ]
    .iter()
    .any(|k| prompt_lower.contains(k));
    let mentions_bench = [
        "bench", "benchmark", "tok/s", "throughput", "latency", "colibri", "бенч", "скорост",
    ]
    .iter()
    .any(|k| prompt_lower.contains(k));
    let mentions_debug = [
        "crash", "panic", "backtrace", "stack", "debug", "segfault", "error", "ошибк", "краш",
        "упал", "паник",
    ]
    .iter()
    .any(|k| prompt_lower.contains(k));

    if skill_name.starts_with("rust-") || skill_name == "cargo-check" {
        if !is_rust_ws {
            return false;
        }
        return !is_non_code_role && (is_tech_lead || is_orchestrator || is_backend_or_systems || is_qa);
    }

    match skill_name {
        "mobile-test" => role_lower.contains("mobile") || mentions_mobile,
        "colibri-bench" => mentions_bench || role_lower.contains("performance") || role_lower.contains("ml"),
        "debug-crash" => !is_non_code_role && (is_backend_or_systems || is_qa || mentions_debug),
        "debug-build" => {
            !is_non_code_role
                && (is_qa
                    || is_tech_lead
                    || ["build", "compile", "cargo", "npm", "error", "crash", "fix", "debug", "сборк", "ошибк", "почин", "исправ"]
                        .iter()
                        .any(|k| prompt_lower.contains(k)))
        }
        "code-review" => {
            !is_non_code_role
                && (is_tech_lead
                    || ["review", "refactor", "audit", "diff", "pr", "ревью", "рефактор", "аудит"]
                        .iter()
                        .any(|k| prompt_lower.contains(k)))
        }
        "web-test" => {
            !is_non_code_role
                && (is_qa
                    || is_tech_lead
                    || (role_lower.contains("frontend") && (mentions_testing || mentions_ui))
                    || mentions_testing)
        }
        "ui-ux-testing" => {
            !is_brand_only
                && (is_frontend_or_uiux
                    || is_qa
                    || is_tech_lead
                    || (!is_non_code_role && mentions_ui))
        }
        "test-planner" | "functional-testing" | "e2e-testing" => {
            !is_non_code_role && (is_qa || is_tech_lead || mentions_testing)
        }
        _ => true,
    }
}

/// Keyword relevance check for custom user/workspace `SKILL.md` skills so they auto-attach
/// ONLY when their name or description matches the agent's role or concrete task prompt.
fn custom_skill_matches_task(skill: &Skill, role_lower: &str, prompt_lower: &str) -> bool {
    if prompt_lower.trim().is_empty() {
        return true;
    }
    let name_tokens = skill
        .name
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_string)
        .collect::<Vec<_>>();
    if name_tokens
        .iter()
        .any(|tok| prompt_lower.contains(tok) || role_lower.contains(tok))
    {
        return true;
    }
    const STOP: &[&str] = &[
        "with", "from", "that", "this", "when", "your", "into", "using", "used", "only", "must",
        "should", "every", "rules", "skill", "workflow", "guide", "tasks", "task", "agent",
    ];
    skill
        .description
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4 && !STOP.contains(w))
        .any(|tok| prompt_lower.contains(tok) || role_lower.contains(tok))
}

fn skill_auto_matches_agent(
    sk: &Skill,
    role_lower: &str,
    prompt_lower: &str,
    is_rust_ws: bool,
) -> bool {
    if sk.scope == SkillScope::Builtin {
        builtin_skill_relevant_for_agent(&sk.name, role_lower, prompt_lower, is_rust_ws)
    } else {
        if sk.name.starts_with("rust-") && !is_rust_ws {
            return false;
        }
        sk.pinned || custom_skill_matches_task(sk, role_lower, prompt_lower)
    }
}

/// Selects ONLY the skills relevant for a specific worker `(role, workspace, prompt_hint, activated_skill)`.
pub fn select_skills_for_agent(
    skills: &[Skill],
    workspace: &Path,
    role: &str,
    prompt_hint: &str,
    activated_skill: Option<&str>,
) -> AgentSkillSelection {
    select_skills_with_awarded(skills, workspace, role, prompt_hint, activated_skill, None)
}

/// Selects enabled skills that exist in the system for a specific worker turn:
/// - Explicit `/skill-name` invocation is always included.
/// - Built-in `rust-*` skills only apply inside Rust workspaces.
/// - Any enabled skill marked `Strict` (other than non-applicable `rust-*`) is ALWAYS attached.
/// - When `awarded_skills` is `Some(&[])` (explicit direct-chat opt-out), only `Strict` + `/slash` apply.
/// - When `awarded_skills` is `Some(non_empty)`, includes planner-awarded skills + automatic task matches + `Strict`.
/// - When `awarded_skills` is `None`, automatically attaches only skills genuinely needed for `(role, prompt_hint)` + `Strict`.
pub fn select_skills_with_awarded(
    skills: &[Skill],
    workspace: &Path,
    role: &str,
    prompt_hint: &str,
    activated_skill: Option<&str>,
    awarded_skills: Option<&[String]>,
) -> AgentSkillSelection {
    let is_rust_ws = workspace_is_rust_project(workspace);
    let role_lower = role.to_lowercase();
    // Strip downstream DAG `### WORKFLOW GRAPH STATE` and `OWNED FILES` metadata so a designer's
    // skill matching is never polluted by keywords from downstream QA/Engineering teammates!
    let own_prompt = strip_workflow_metadata_for_matching(prompt_hint);
    let prompt_lower = own_prompt.to_lowercase();
    let mut sel = AgentSkillSelection::default();

    for sk in skills.iter().filter(|s| s.enabled) {
        let explicitly_invoked = activated_skill
            .is_some_and(|act| act.eq_ignore_ascii_case(&sk.name));

        let keep = if explicitly_invoked {
            true
        } else if !skill_applies_to_workspace(sk, is_rust_ws) {
            false
        } else if sk.strict {
            // Built-in domain skills (Rust / QA / Testing / Debugging) NEVER leak onto unrelated
            // non-code roles like Brand Designer or Copywriter even when flagged `Strict`.
            // Custom user/workspace `Strict` skills apply unconditionally across all roles.
            if sk.scope == SkillScope::Builtin {
                builtin_skill_relevant_for_agent(&sk.name, &role_lower, &prompt_lower, is_rust_ws)
            } else {
                true
            }
        } else if let Some(awarded) = awarded_skills {
            if awarded.is_empty() {
                false
            } else {
                let in_awarded = awarded.iter().any(|a| a.eq_ignore_ascii_case(&sk.name));
                in_awarded || skill_auto_matches_agent(sk, &role_lower, &prompt_lower, is_rust_ws)
            }
        } else {
            skill_auto_matches_agent(sk, &role_lower, &prompt_lower, is_rust_ws)
        };

        if keep {
            if sk.strict {
                sel.strict_names.push(sk.name.clone());
            } else if sk.pinned || explicitly_invoked {
                sel.pinned_names.push(sk.name.clone());
            } else {
                sel.on_demand_names.push(sk.name.clone());
            }
            sel.included.push(sk.clone());
        } else {
            sel.excluded_names.push(sk.name.clone());
        }
    }
    sel
}

/// Removes DAG handoff footers (`### WORKFLOW GRAPH STATE`, `OWNED FILES`) so skill matching
/// inspects ONLY this specialist's own assigned deliverable.
fn strip_workflow_metadata_for_matching(prompt: &str) -> &str {
    let mut s = prompt;
    for marker in ["\n### WORKFLOW GRAPH STATE", "### WORKFLOW GRAPH STATE", "\nOWNED FILES ("] {
        if let Some(pos) = s.find(marker) {
            s = &s[..pos];
        }
    }
    s.trim()
}

/// Returns compact 1-line `(name, short_desc)` catalog of workspace-applicable skills for the planner.
pub fn workspace_skill_catalog_for_planner(skills: &[Skill], workspace: &Path) -> Vec<(String, String)> {
    let is_rust_ws = workspace_is_rust_project(workspace);
    skills
        .iter()
        .filter(|s| s.enabled && !s.strict && skill_applies_to_workspace(s, is_rust_ws))
        .map(|s| {
            let short_desc: String = s.description.chars().take(72).collect();
            (s.name.clone(), short_desc)
        })
        .collect()
}

/// Builds the non-negotiable architectural guardrails block for all enabled `strict` skills.
pub fn build_strict_guardrails_section(skills: &[Skill]) -> String {
    let strict_skills: Vec<&Skill> = skills.iter().filter(|s| s.enabled && s.strict).collect();
    if strict_skills.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\n\n## MANDATORY ARCHITECTURE GUARDRAILS (STRICT COMPLIANCE REQUIRED)\n\
         You MUST strictly follow EVERY rule below when architecting, writing, editing, reviewing, or testing code. Never violate these constraints:\n",
    );
    for s in strict_skills {
        out.push_str(&format!("\n### [STRICT] {}\n{}\n", s.name, s.body.trim()));
    }
    out
}

/// Formats enabled skills into the agent system prompt:
/// 1. Mandatory `strict` guardrails
/// 2. Regular `pinned` skills
/// 3. On-demand skills catalog (`load_skill`)
pub fn build_skills_prompt_section(skills: &[Skill]) -> String {
    let enabled: Vec<&Skill> = skills.iter().filter(|s| s.enabled).collect();
    if enabled.is_empty() {
        return String::new();
    }
    let mut out = build_strict_guardrails_section(skills);

    let regular_pinned: Vec<&Skill> = enabled.iter().copied().filter(|s| s.pinned && !s.strict).collect();
    if !regular_pinned.is_empty() {
        out.push_str("\n### Pinned Active Skills:\n");
        for s in regular_pinned {
            out.push_str(&format!("\n#### Skill: {}\n{}\n", s.name, s.body.trim()));
        }
    }

    let on_demand: Vec<&Skill> = enabled.into_iter().filter(|s| !s.pinned && !s.strict).collect();
    if !on_demand.is_empty() {
        out.push_str("\n\n## On-Demand Skills (call `load_skill` when relevant)\n");
        for s in on_demand {
            out.push_str(&format!("- `{}`: {}\n", s.name, s.description));
        }
    }
    out
}

/// Workspace-aware skills prompt section (excludes built-in `rust-*` skills outside Rust projects).
pub fn build_skills_prompt_section_for_workspace(skills: &[Skill], workspace: &Path) -> String {
    let is_rust = workspace_is_rust_project(workspace);
    let filtered: Vec<Skill> = skills
        .iter()
        .filter(|s| skill_applies_to_workspace(s, is_rust))
        .cloned()
        .collect();
    build_skills_prompt_section(&filtered)
}
