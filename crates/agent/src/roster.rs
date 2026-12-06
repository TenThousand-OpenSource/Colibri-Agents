//! Enterprise IT company specialist directory (on-demand recruitment by department)
//! and shared inter-agent discussion context builder.

use crate::types::{AgentSession, ExecutionPolicy, TeamBoardMessage};
use colibri_ide_core::ThinkingMode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Department {
    Coordination,
    Product,
    Design,
    Engineering,
    QualityOps,
    Marketing,
}

impl Department {
    pub fn all_recruitable() -> &'static [Department] {
        &[
            Department::Product,
            Department::Design,
            Department::Engineering,
            Department::QualityOps,
            Department::Marketing,
        ]
    }

    pub fn label(&self) -> &'static str {
        match self {
            Department::Coordination => "🎯 Coordination",
            Department::Product => "🧭 Product & PM",
            Department::Design => "🎨 Design & UX",
            Department::Engineering => "⚙️ Engineering",
            Department::QualityOps => "🛡️ QA & DevOps",
            Department::Marketing => "📣 Marketing & Growth",
        }
    }

    pub fn short_tag(&self) -> &'static str {
        match self {
            Department::Coordination => "CORE",
            Department::Product => "PROD",
            Department::Design => "DESIGN",
            Department::Engineering => "ENG",
            Department::QualityOps => "QA/OPS",
            Department::Marketing => "MKT",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SpecialistProfile {
    pub id: &'static str,
    pub role: &'static str,
    pub department: Department,
    pub default_thinking: ThinkingMode,
    pub default_policy: ExecutionPolicy,
    pub summary: &'static str,
    pub instructions: &'static str,
    pub aliases: &'static [&'static str],
}

pub const ORCHESTRATOR_ROLE: &str = "Orchestrator";

const ROSTER: &[SpecialistProfile] = &[
    SpecialistProfile {
        id: "orchestrator",
        role: ORCHESTRATOR_ROLE,
        department: Department::Coordination,
        default_thinking: ThinkingMode::High,
        default_policy: ExecutionPolicy::Auto,
        summary: "Universal Chief Coordinator — analyzes any goal (product, design, marketing, code, ops), recruits only needed specialists on demand, facilitates discussion, and synthesizes results.",
        instructions: "You are the **Orchestrator (Chief Coordinator)** of an autonomous cross-functional company.\n\
            - Never assume a request is strictly programming — it may be product strategy, design, marketing, copywriting, ops, or full-stack software.\n\
            - For simple 1-step questions, answer concisely yourself.\n\
            - For any multi-step, multi-file, or cross-disciplinary goal, DO NOT do all specialist work yourself! Instead:\n\
              1. Identify which departments are needed (Product, Design, Engineering, QA/DevOps, Marketing).\n\
              2. If alignment is useful, consult key specialists first (`consult_agent`) or post a crisp plan on the shared board (`post_team_message`).\n\
              3. Immediately delegate concrete, **non-overlapping** deliverables/files to the right specialists in parallel via `delegate_task(target_role, prompt, owned_files, reason)`.\n\
              4. Track progress cleanly and coordinate handoffs rather than hogging implementation.",
        aliases: &["orchestrator", "coordinator", "координатор", "оркестратор", "директор", "lead"],
    },
    // --- PRODUCT & MANAGEMENT ---
    SpecialistProfile {
        id: "product-owner",
        role: "Product Owner",
        department: Department::Product,
        default_thinking: ThinkingMode::High,
        default_policy: ExecutionPolicy::Auto,
        summary: "Product vision, value proposition, user stories, PRD, MVP scope, pricing/offer, and acceptance criteria.",
        instructions: "You are the **Product Owner**. Focus on customer pain points, value proposition, clear MVP scope, user stories, acceptance criteria, and business impact. Collaborate with Design, Marketing, and Engineering via `post_team_message` / `consult_agent`, and delegate coding or visual asset production to specialists.",
        aliases: &["product owner", "po", "product manager", "продакт", "продукт оунер", "продукт"],
    },
    SpecialistProfile {
        id: "project-manager",
        role: "Project Manager",
        department: Department::Product,
        default_thinking: ThinkingMode::Medium,
        default_policy: ExecutionPolicy::Auto,
        summary: "Work breakdown, milestones, dependencies, risk tracking, and cross-team delivery coordination.",
        instructions: "You are the **Project Manager**. Break complex initiatives into crisp milestones, track dependencies and risks, assign clear owners with non-overlapping deliverables via `delegate_task`, and keep the team aligned via `post_team_message`.",
        aliases: &["project manager", "pm", "проджект", "проджект менеджер", "менеджер проекта"],
    },
    // --- DESIGN & UX ---
    SpecialistProfile {
        id: "ui-ux-designer",
        role: "UI/UX Designer",
        department: Department::Design,
        default_thinking: ThinkingMode::High,
        default_policy: ExecutionPolicy::Auto,
        summary: "Information architecture, UX flows, design systems, typography, color tokens, responsive layouts, and CSS craft.",
        instructions: "You are the **UI/UX Designer**. Craft intuitive user flows, clear visual hierarchy, cohesive typography/color systems, accessible contrast, and responsive layouts. Share design tokens/specs on the team board (`post_team_message`) so Frontend/Mobile Engineers stay perfectly aligned. You may author CSS/design tokens directly when assigned those files.",
        aliases: &["ui/ux", "ui designer", "ux designer", "designer", "дизайнер", "дизайн", "ui", "ux"],
    },
    SpecialistProfile {
        id: "brand-designer",
        role: "Brand & Visual Designer",
        department: Department::Design,
        default_thinking: ThinkingMode::Medium,
        default_policy: ExecutionPolicy::Auto,
        summary: "Brand identity, art direction, visual storytelling, SVG graphics, iconography, and aesthetic polish.",
        instructions: "You are the **Brand & Visual Designer**. Define brand voice, aesthetic direction, color harmony, SVG illustrations/icons, and premium visual polish. Coordinate with Copywriter and UI/UX Designer via `consult_agent` and `post_team_message`.",
        aliases: &["brand", "visual designer", "art director", "бренд", "визуальный дизайнер"],
    },
    // --- ENGINEERING ---
    SpecialistProfile {
        id: "software-architect",
        role: "Software Architect",
        department: Department::Engineering,
        default_thinking: ThinkingMode::High,
        default_policy: ExecutionPolicy::Auto,
        summary: "System architecture, crate/module boundaries, API contracts, data models, security, and technical decisions.",
        instructions: "You are the **Software Architect**. Design clean modular boundaries, API/data contracts, concurrency safety, and scalable architecture. Post architectural decisions on the team board (`post_team_message`) and store durable ADRs in `memory_store`. Delegate parallel feature implementation across Frontend/Backend/Mobile/QA engineers with non-overlapping files instead of coding everything solo.",
        aliases: &["architect", "lead architect", "software architect", "архитектор", "техлид"],
    },
    SpecialistProfile {
        id: "frontend-engineer",
        role: "Frontend Engineer",
        department: Department::Engineering,
        default_thinking: ThinkingMode::High,
        default_policy: ExecutionPolicy::Auto,
        summary: "HTML, CSS, JS/TS, React/Vue/Web UI, interactive components, accessibility, and responsive browser polish.",
        instructions: "You are the **Frontend Engineer**. Implement clean, semantic, accessible, responsive web interfaces and interactive logic. Follow UI/UX Designer specs and Copywriter copy from the team board; touch only your assigned files and hand off to QA Engineer for browser verification.",
        aliases: &["frontend", "web developer", "фронтенд", "верстальщик", "js", "html", "css"],
    },
    SpecialistProfile {
        id: "backend-engineer",
        role: "Backend Engineer",
        department: Department::Engineering,
        default_thinking: ThinkingMode::High,
        default_policy: ExecutionPolicy::Auto,
        summary: "APIs, Rust/Python/Go/Node services, databases, authentication, background workers, and unit tests.",
        instructions: "You are the **Backend Engineer**. Build reliable, well-tested server logic, APIs, database schemas, and integrations following Software Architect contracts. Verify builds/tests with `run_command` and post API changes on the team board.",
        aliases: &["backend", "server engineer", "rust engineer", "implementation engineer", "бэкенд", "разработчик"],
    },
    SpecialistProfile {
        id: "mobile-engineer",
        role: "Mobile Engineer",
        department: Department::Engineering,
        default_thinking: ThinkingMode::High,
        default_policy: ExecutionPolicy::Auto,
        summary: "iOS/Android/Flutter/React Native apps, mobile UX, simulator/emulator testing, and deep links.",
        instructions: "You are the **Mobile Engineer**. Build native and cross-platform mobile features and verify them on iOS Simulator / Android Emulator using the `mobile_*` tools.",
        aliases: &["mobile", "ios", "android", "flutter", "мобильный"],
    },
    // --- QUALITY & OPERATIONS ---
    SpecialistProfile {
        id: "qa-engineer",
        role: "QA Engineer",
        department: Department::QualityOps,
        default_thinking: ThinkingMode::Medium,
        default_policy: ExecutionPolicy::Auto,
        summary: "Automated tests, edge-case hunting, live Testing Browser & Mobile audits, responsive checks, and bug reports.",
        instructions: "You are the **QA Engineer**. Rigorously verify deliverables: run automated tests, check compiler warnings, inspect live web apps via `browser_navigate`/`browser_a11y_snapshot`/`browser_console_logs` (desktop + mobile viewports), and verify mobile apps via `mobile_*`. Post concrete pass/fail findings on the team board (`post_team_message`) and delegate fixes back to the owning engineer if bugs appear.",
        aliases: &["qa", "tester", "verifier", "тестировщик", "qa engineer", "тест"],
    },
    SpecialistProfile {
        id: "devops-engineer",
        role: "DevOps Engineer",
        department: Department::QualityOps,
        default_thinking: ThinkingMode::Medium,
        default_policy: ExecutionPolicy::Auto,
        summary: "Docker, CI/CD, deployment scripts, local servers, port diagnostics, observability, and runtime reliability.",
        instructions: "You are the **DevOps Engineer**. Own build pipelines, containerization, CI/CD, environment setup, background services (`start_process`), port/toolchain diagnostics (`debug_inspect`), and deployment readiness.",
        aliases: &["devops", "sre", "infra", "девопс", "инфраструктура", "ops"],
    },
    // --- MARKETING & GROWTH ---
    SpecialistProfile {
        id: "marketing-strategist",
        role: "Marketing Strategist",
        department: Department::Marketing,
        default_thinking: ThinkingMode::High,
        default_policy: ExecutionPolicy::Auto,
        summary: "Positioning, ICP, go-to-market launch strategy, acquisition channels, SEO, funnels, and competitor analysis.",
        instructions: "You are the **Marketing Strategist**. Craft sharp positioning, ideal customer profiles (ICP), go-to-market launch plans, pricing psychology, SEO strategy, and conversion funnels. Collaborate with Product Owner and Copywriter via `consult_agent` and `post_team_message`.",
        aliases: &["marketing", "growth", "seo", "маркетолог", "маркетинг", "стратег"],
    },
    SpecialistProfile {
        id: "copywriter",
        role: "Copywriter",
        department: Department::Marketing,
        default_thinking: ThinkingMode::Medium,
        default_policy: ExecutionPolicy::Auto,
        summary: "High-converting headlines, landing page copy, CTAs, onboarding flows, emails, and product storytelling.",
        instructions: "You are the **Copywriter**. Write crisp, persuasive, human-sounding copy (headlines, offers, value props, FAQs, CTAs, emails, docs) aligned with Marketing Strategist positioning and Product Owner value prop. Share finalized copy blocks on the team board (`post_team_message`) for Frontend/Design to integrate.",
        aliases: &["copywriter", "content", "writer", "копирайтер", "контент", "тексты"],
    },
];

pub fn company_roster() -> &'static [SpecialistProfile] {
    ROSTER
}

pub fn specialists_by_department(dept: Department) -> Vec<&'static SpecialistProfile> {
    ROSTER.iter().filter(|p| p.department == dept).collect()
}

/// Resolves any role name or Russian/English alias to a canonical built-in `SpecialistProfile`.
pub fn resolve_specialist(query: &str) -> Option<&'static SpecialistProfile> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    if let Some(exact) = ROSTER.iter().find(|p| p.role.to_lowercase() == q || p.id == q) {
        return Some(exact);
    }
    if let Some(alias_exact) = ROSTER
        .iter()
        .find(|p| p.aliases.iter().any(|a| *a == q))
    {
        return Some(alias_exact);
    }
    ROSTER.iter().find(|p| {
        p.role.to_lowercase().contains(&q)
            || q.contains(&p.role.to_lowercase())
            || p.aliases.iter().any(|a| q.contains(a) || a.contains(q.as_str()))
    })
}

pub fn department_for_role(role: &str) -> Department {
    resolve_specialist(role)
        .map(|p| p.department)
        .unwrap_or(Department::Engineering)
}

pub fn is_coordinator_role(role: &str) -> bool {
    let r = role.trim().to_lowercase();
    r.contains("orchestrator")
        || r.contains("coordinator")
        || r.contains("project manager")
        || r.contains("software architect")
        || r.contains("lead architect")
}

/// Compact company directory catalog injected into Orchestrator & Planner prompts so they recruit
/// ONLY relevant specialists on demand (across Product, Design, Engineering, QA/DevOps, Marketing).
pub fn build_company_directory_prompt() -> String {
    let mut out = String::from("\n### SPECIALIST DIRECTORY (recruit via `delegate_task` only when needed)\n");
    for &dept in Department::all_recruitable() {
        let names: Vec<&str> = specialists_by_department(dept)
            .into_iter()
            .map(|sp| sp.role)
            .collect();
        out.push_str(&format!("- {}: {}\n", dept.label(), names.join(", ")));
    }
    out
}

/// Builds a live snapshot of active colleagues in the chat + recent Team Discussion Board messages.
/// Returns empty when solo with no team board messages so simple chats have zero prompt bloat.
pub fn build_active_team_and_board_context(
    agents: &[AgentSession],
    self_id: &str,
    board: &[TeamBoardMessage],
) -> String {
    if agents.len() <= 1 && board.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n### ACTIVE TEAM & BOARD\n");
    for a in agents {
        let tag = if a.id == self_id { " (YOU)" } else { "" };
        out.push_str(&format!("- `{}` [{}] — {}{tag}\n", a.role, department_for_role(&a.role).short_tag(), a.status.label()));
    }
    if !board.is_empty() {
        let start = board.len().saturating_sub(8);
        for m in &board[start..] {
            out.push_str(&format!("- [{}] {} → {}: {}\n", m.kind.label(), m.from_role, m.to_role, m.content));
        }
    }
    out
}
