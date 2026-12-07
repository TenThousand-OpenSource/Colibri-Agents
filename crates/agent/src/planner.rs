use crate::roster::{
    ORCHESTRATOR_ROLE, build_company_directory_prompt, department_for_role, is_coordinator_role,
    resolve_specialist,
};
use crate::types::ExecutionPolicy;
use colibri_ide_core::ThinkingMode;
use colibri_ide_runtime::skills::{
    AgentSkillSelection, Skill, build_skills_prompt_section, select_skills_with_awarded,
    workspace_skill_catalog_for_planner,
};
use serde_json::Value;
use std::path::Path;

/// Returns `true` when the prompt is conversational / Q&A / explanation / brainstorming
/// (NO workspace work task, NO file/URL/code action) so the chat replies directly with
/// **0 agents, 0 skills, 0 tools, and a ~15-token system prompt**.
pub fn is_casual_or_simple_prompt(prompt: &str) -> bool {
    let trimmed = prompt.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains("http://")
        || trimmed.contains("https://")
        || trimmed.contains("www.")
    {
        return false;
    }
    let lower = trimmed.to_lowercase();
    let clean: String = lower
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect();
    let norm = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let exact_greetings = [
        "yo", "hi", "hey", "hello", "hola", "sup", "ping", "test", "ok", "okay", "thanks", "thx", "ty",
        "привет", "хай", "ку", "здарова", "здорово", "здравствуй", "здравствуйте", "добрый день",
        "добрый вечер", "доброе утро", "салют", "йо", "йоу", "ок", "окей", "спасибо", "спс",
        "тест", "как дела", "что умеешь", "кто ты", "how are you", "who are you", "what can you do",
    ];
    if exact_greetings.contains(&norm.as_str()) {
        return true;
    }
    // References to files, code blocks, mentions, or web domains indicate a real work task
    let has_file_or_ref = trimmed.contains('@')
        || trimmed.contains('`')
        || trimmed.contains('{')
        || [
            ".html", ".css", ".js", ".ts", ".tsx", ".rs", ".py", ".go", ".md", ".json", ".toml",
            ".yaml", ".yml", ".sql", ".sh", ".io", ".com", ".org", ".net", ".dev", ".app", "src/",
            "crates/", "css/", "js/",
        ]
        .iter()
        .any(|ext| lower.contains(ext));
    if has_file_or_ref {
        return false;
    }
    // Any conversational / Q&A / explanation message without a concrete workspace work action
    // runs directly in chat without activating agents or skills!
    !contains_action_keyword(&lower)
}

/// Returns `true` when `Auto-Scale Swarm` should invoke the LLM staffing planner instead of
/// answering directly in chat with 0 agents.
pub fn should_invoke_swarm_planner(prompt: &str) -> bool {
    if is_casual_or_simple_prompt(prompt) {
        return false;
    }
    !prompt.trim().starts_with('/')
}

fn contains_action_keyword(lower: &str) -> bool {
    const ACTION_HINTS: &[&str] = &[
        "create ", "build ", "make ", "fix ", "edit ", "write ", "implement", "refactor", "delete ",
        "remove ", "add ", "update ", "run ", "test ", "deploy", "audit", "review ", "analyze",
        "redesign", "restyle", "inspect ", "open ", "search ", "find ", "check ", "debug",
        "assemble", "delegate", "continue", "proceed", "ship ",
        "landing", "website", "webpage", "component", "endpoint", "database", "migration", "bug",
        "error", "crash", "file", "folder", "repo", "git ", "cargo", "npm", "docker", "browser",
        "создай", "сделай", "построй", "исправ", "почин", "отредактир", "напиши", "удали",
        "добав", "обнов", "запусти", "протест", "проверь", "изучи", "открой", "найди", "поищи",
        "проанализ", "оформ", "сверст", "переделай", "перепиш", "собер", "собир", "собрат",
        "передай", "делегир", "выполн", "продолж", "реализ", "доделай", "доработ",
        "сайт", "лендинг", "мой проект", "в проекте", "в файле", "в коде", "верстк", "рефактор",
    ];
    ACTION_HINTS.iter().any(|k| lower.contains(k))
}

#[derive(Debug, Clone)]
pub struct PlannedAssignment {
    pub id: String,
    pub title: String,
    pub role: String,
    pub thinking: ThinkingMode,
    pub prompt: String,
    pub depends_on: Vec<String>,
    pub owned_files: Vec<String>,
    pub skills: Vec<String>,
}

pub fn build_system_prompt(
    role: &str,
    workspace: &Path,
    policy: ExecutionPolicy,
    skills: &[Skill],
) -> String {
    build_system_prompt_scoped(role, workspace, policy, skills, "", None, None).0
}

/// Builds a role- and task-scoped system prompt, returning both the prompt string
/// and the exact `AgentSkillSelection` (strict/pinned/on-demand/excluded) for live inspection.
pub fn build_system_prompt_scoped(
    role: &str,
    workspace: &Path,
    policy: ExecutionPolicy,
    skills: &[Skill],
    prompt_hint: &str,
    activated_skill: Option<&str>,
    awarded_skills: Option<&[String]>,
) -> (String, AgentSkillSelection) {
    let profile = resolve_specialist(role);
    let dept = department_for_role(role);
    let mut base = format!(
        "You are **{role}** ({}) working inside **Colibri Agents**, a cross-functional autonomous AI team powered by a local LLM via Colibri.\n\
         Active workspace: {}\n\
         Host OS: {}\n",
        dept.label(),
        workspace.display(),
        std::env::consts::OS
    );

    if let Some(p) = profile {
        base.push_str("\n### YOUR SPECIALIST PERSONA\n");
        base.push_str(p.instructions);
        base.push('\n');
    }

    if policy == ExecutionPolicy::AskOnly {
        base.push_str("\nYou are in Chat Only mode. Answer clearly and concisely.");
    } else if is_coordinator_role(role) {
        base.push_str(
            "\n### RULES\n\
             - For simple greetings or quick questions, answer directly and concisely — do NOT call tools or recruit specialists unnecessarily.\n\
             - For multi-file or cross-department tasks, delegate non-overlapping `owned_files` via `delegate_task` and share key decisions on `post_team_message`.\n\
             - Call `ask_user(..., blocking: false)` if a user preference is ambiguous while continuing clear work.\n\
             - Ground answers in actual tool output; be concise.",
        );
    } else {
        base.push_str(
            "\n### RULES\n\
             - Focus strictly on your assigned scope and `owned_files`; share finalized deliverables via `post_team_message`.\n\
             - Call `ask_user(..., blocking: false)` only if a critical requirement is ambiguous.\n\
             - Ground answers in actual tool output; be concise.",
        );
    }

    if is_coordinator_role(role) && policy != ExecutionPolicy::AskOnly {
        base.push_str(&build_company_directory_prompt());
    }
    let skill_sel = if policy != ExecutionPolicy::AskOnly {
        let sel = select_skills_with_awarded(
            skills,
            workspace,
            role,
            prompt_hint,
            activated_skill,
            awarded_skills,
        );
        base.push_str(&build_skills_prompt_section(&sel.included));
        sel
    } else {
        AgentSkillSelection {
            excluded_names: skills.iter().filter(|s| s.enabled).map(|s| s.name.clone()).collect(),
            ..Default::default()
        }
    };
    (base, skill_sel)
}

pub fn build_planner_prompt(
    goal: &str,
    workspace: &Path,
    max_n: usize,
    kv_slots: usize,
    skills: &[Skill],
) -> String {
    let directory = build_company_directory_prompt();
    let catalog = workspace_skill_catalog_for_planner(skills, workspace);
    let skills_block = if catalog.is_empty() {
        String::new()
    } else {
        let mut s = String::from("\nAvailable skills in the system (award exact skill names from this list whenever genuinely useful for that specialist's task):\n");
        for (name, desc) in catalog {
            s.push_str(&format!("- `{name}`: {desc}\n"));
        }
        s
    };
    format!(
        "You are the **Router** of Colibri Agents. Decide if this request needs a Task DAG of specialists (1..={max_n}; kv_slots={kv_slots}) OR can be answered directly in chat with 0 agents.\n\
         RULES:\n\
         1. General question, conversation, explanation, opinion, or translation -> return `{{\"rationale\":\"Direct chat\",\"agents\":[]}}` (0 specialists!).\n\
         2. Non-coding work task (design, copy, product, marketing) -> recruit ONLY needed Product/Design/Marketing specialists (no engineers, no `Orchestrator`).\n\
         3. Multi-step / cross-discipline work task -> build a clean Task DAG (1..={max_n} nodes) with short IDs (`t1`, `t2`, ...), non-overlapping `owned_files`, and explicit `depends_on` whenever one step builds on another (e.g. Brand/Research `t1` -> UI/UX/Implementation `t2` with `depends_on: [\"t1\"]` -> Copy/QA `t3` with `depends_on: [\"t2\"]`). Do NOT include `Orchestrator`.\n\
         4. For `skills`: award ONLY exact skill names from the Available skills catalog above that genuinely help that specialist complete their task (e.g. `ui-ux-testing` for UI/UX or frontend visual polish, `web-test` for web QA, `debug-build` for compile/fix tasks, `code-review` for audits). Use `[]` if none of the listed skills apply — never invent skill names.\n\
         Output ONLY valid JSON:\n\
         {{\"rationale\":\"1-sentence plan\",\"agents\":[{{\"id\":\"t1\",\"title\":\"Short step title\",\"role\":\"Exact Role\",\"thinking\":\"low|medium|high\",\"depends_on\":[],\"skills\":[],\"owned_files\":[],\"prompt\":\"actionable deliverable\"}}]}}\
         {directory}{skills_block}\n\
         Workspace: {}\n\
         Goal:\n{goal}",
        workspace.display()
    )
}

pub fn parse_orchestrator_plan(
    raw: &str,
    max_n: usize,
    default_thinking: ThinkingMode,
) -> Option<(String, Vec<PlannedAssignment>)> {
    let slice = &raw[raw.find('{')?..=raw.rfind('}')?];
    let val: Value = serde_json::from_str(slice).ok()?;
    let rationale = val
        .get("rationale")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let agents = val.get("agents")?.as_array()?;
    // Explicit `agents: []` means: answer directly in chat with 0 specialists!
    if agents.is_empty() {
        return Some((rationale, Vec::new()));
    }
    let mut out = Vec::new();
    for (idx, item) in agents.iter().take(max_n).enumerate() {
        let raw_role = item
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or(ORCHESTRATOR_ROLE)
            .trim();
        let prompt = item
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if prompt.is_empty() {
            continue;
        }
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("t{}", idx + 1));
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| colibri_ide_core::truncate_str(prompt.lines().next().unwrap_or(raw_role), 48));
        let resolved = resolve_specialist(raw_role);
        let role = resolved
            .map(|p| p.role.to_string())
            .unwrap_or_else(|| raw_role.to_string());
        let mode = item
            .get("thinking")
            .and_then(Value::as_str)
            .and_then(ThinkingMode::from_str_loose)
            .or_else(|| resolved.map(|p| p.default_thinking))
            .unwrap_or(default_thinking);
        let depends_on: Vec<String> = item
            .get("depends_on")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_lowercase()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let owned_files: Vec<String> = item
            .get("owned_files")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let skills: Vec<String> = item
            .get("skills")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().trim_start_matches('/').to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        out.push(PlannedAssignment {
            id,
            title,
            role,
            thinking: mode,
            prompt,
            depends_on,
            owned_files,
            skills,
        });
    }
    (!out.is_empty()).then_some((rationale, out))
}

/// Domain-aware heuristic fallback planner used when the planner LLM call is unavailable.
/// Recruits ONLY relevant specialists across Product, Design, Marketing, Engineering, and QA/DevOps.
pub fn heuristic_plan(
    goal: &str,
    max_n: usize,
    default_thinking: ThinkingMode,
) -> (String, Vec<PlannedAssignment>) {
    let lower = goal.to_lowercase();
    let has_any = |keys: &[&str]| keys.iter().any(|k| lower.contains(k));

    let wants_product = has_any(&["prd", "roadmap", "mvp", "продукт", "product", "pricing", "тариф", "оффер", "метрик", "kpi"]);
    let wants_marketing = has_any(&["marketing", "маркетинг", "gtm", "seo", "launch", "запуск", "продвиж", "реклам", "воронк", "аудитор", "позиционир"]);
    let wants_copy = has_any(&["copy", "копирайт", "текст", "headline", "заголов", "стать", "письм", "email", "слоган"]);
    let wants_design = has_any(&["design", "дизайн", "ui", "ux", "стил", "цвет", "макет", "brand", "бренд", "css", "лендинг", "landing"]);
    let wants_frontend = has_any(&["frontend", "фронтенд", "html", "css", "js", "react", "vue", "сайт", "лендинг", "landing", "web", "верст"]);
    let wants_backend = has_any(&["backend", "бэкенд", "api", "rust", "python", "node", "sql", "баз", "сервер", "auth", "microservice", "код", "refactor"]);
    let wants_mobile = has_any(&["ios", "android", "mobile", "мобил", "flutter", "swift", "kotlin"]);
    let wants_qa = has_any(&["test", "тест", "qa", "провер", "браузер", "audit", "аудит", "баг", "bug"]);
    let wants_devops = has_any(&["docker", "ci/cd", "deploy", "деплой", "devops", "k8s", "nginx", "infra", "сервер"]);

    let mut picks: Vec<(&str, ThinkingMode, &str)> = Vec::new();
    if wants_product {
        picks.push(("Product Owner", default_thinking, "Define product positioning, user needs, scope, and acceptance criteria; share on Team Board."));
    }
    if wants_marketing {
        picks.push(("Marketing Strategist", default_thinking, "Develop GTM strategy, ICP, positioning, channels, and conversion funnel; align on Team Board."));
    }
    if wants_copy {
        picks.push(("Copywriter", default_thinking, "Write crisp, persuasive copy, headlines, and CTAs aligned with Product/Marketing."));
    }
    if wants_design {
        picks.push(("UI/UX Designer", default_thinking, "Design visual system, layout hierarchy, typography, colors, and responsive UX specs/CSS."));
    }
    if wants_frontend {
        picks.push(("Frontend Engineer", default_thinking, "Implement semantic HTML, interactive JS, and responsive frontend components."));
    }
    if wants_backend {
        picks.push(("Backend Engineer", default_thinking, "Implement backend architecture, APIs, data models, and core logic."));
    }
    if wants_mobile {
        picks.push(("Mobile Engineer", default_thinking, "Implement mobile screens/flows and verify on iOS/Android simulators."));
    }
    if wants_qa {
        picks.push(("QA Engineer", default_thinking, "Verify behavior end-to-end (tests, live browser/mobile checks, edge cases) and report findings."));
    }
    if wants_devops {
        picks.push(("DevOps Engineer", default_thinking, "Handle infrastructure, containers, CI/CD, ports, and runtime reliability."));
    }

    if picks.is_empty() || (goal.len() < 70 && picks.len() <= 1) {
        let (role, mode) = picks
            .first()
            .map(|(r, m, _)| ((*r).to_string(), *m))
            .unwrap_or_else(|| (ORCHESTRATOR_ROLE.to_string(), default_thinking));
        return (
            format!("Single focused specialist: {role}"),
            vec![PlannedAssignment {
                id: "t1".to_string(),
                title: colibri_ide_core::truncate_str(goal.trim(), 48),
                role,
                thinking: mode,
                prompt: goal.to_string(),
                depends_on: Vec::new(),
                owned_files: Vec::new(),
                skills: Vec::new(),
            }],
        );
    }

    let chosen: Vec<PlannedAssignment> = picks
        .into_iter()
        .take(max_n.max(1))
        .enumerate()
        .map(|(i, (role, mode, focus))| PlannedAssignment {
            id: format!("t{}", i + 1),
            title: colibri_ide_core::truncate_str(focus, 48),
            role: role.to_string(),
            thinking: mode,
            prompt: format!("Goal:\n{goal}\n\nYour Role: {role}\nFocus: {focus}"),
            depends_on: Vec::new(),
            owned_files: Vec::new(),
            skills: Vec::new(),
        })
        .collect();
    let names: Vec<&str> = chosen.iter().map(|a| a.role.as_str()).collect();
    (format!("Recruited domain specialists: {}", names.join(", ")), chosen)
}

pub fn default_swarm_roles(
    count: usize,
    default_thinking: ThinkingMode,
) -> Vec<(String, ThinkingMode, String)> {
    let templates = [
        ("Orchestrator", "Coordinate the mission, align specialists on the Team Board, and synthesize deliverables."),
        ("Product Owner", "Clarify user value, MVP scope, and acceptance criteria."),
        ("UI/UX Designer", "Craft visual hierarchy, design system, and UX flows."),
        ("Frontend Engineer", "Implement interactive UI, styling, and responsive client behavior."),
        ("Backend Engineer", "Implement core backend modules, APIs, and data persistence."),
        ("QA Engineer", "Run automated tests, browser/mobile checks, and verify edge cases."),
        ("Marketing Strategist", "Craft positioning, launch plan, and conversion messaging."),
        ("DevOps Engineer", "Ensure clean builds, processes, deployment, and runtime diagnostics."),
    ];
    (0..count)
        .map(|i| {
            let (role, focus) = templates[i % templates.len()];
            let suffix = if i >= templates.len() { format!(" #{}", i + 1) } else { String::new() };
            (format!("{role}{suffix}"), default_thinking, focus.to_string())
        })
        .collect()
}
