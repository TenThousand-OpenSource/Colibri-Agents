use crate::skills::{Skill, SkillScope, parse_skill_md};

/// Single-source-of-truth Rust architecture & QA/testing skills embedded directly from
/// `.claude/skills/*/SKILL.md`. Available in EVERY workspace opened in Colibri Agents
/// (overridable by workspace `.claude/skills/`).
const RUST_CLEAN_ARCH_MD: &str =
    include_str!("../../../../.claude/skills/rust-clean-architecture/SKILL.md");
const RUST_HIGH_PERF_MD: &str =
    include_str!("../../../../.claude/skills/rust-high-performance/SKILL.md");
const RUST_SCALABILITY_MD: &str =
    include_str!("../../../../.claude/skills/rust-scalability-reliability/SKILL.md");
const RUST_VERIFY_GATE_MD: &str =
    include_str!("../../../../.claude/skills/rust-verification-gate/SKILL.md");

const TEST_PLANNER_MD: &str =
    include_str!("../../../../.claude/skills/test-planner/SKILL.md");
const FUNCTIONAL_TESTING_MD: &str =
    include_str!("../../../../.claude/skills/functional-testing/SKILL.md");
const UI_UX_TESTING_MD: &str =
    include_str!("../../../../.claude/skills/ui-ux-testing/SKILL.md");
const E2E_TESTING_MD: &str =
    include_str!("../../../../.claude/skills/e2e-testing/SKILL.md");
const MOBILE_TEST_MD: &str =
    include_str!("../../../../.claude/skills/mobile-test/SKILL.md");

pub fn builtin_skills() -> Vec<Skill> {
    vec![
        // Strictly enforced Rust Architecture guardrails (pinned + strict)
        parse_skill_md(RUST_CLEAN_ARCH_MD, "rust-clean-architecture", None, SkillScope::Builtin),
        parse_skill_md(RUST_HIGH_PERF_MD, "rust-high-performance", None, SkillScope::Builtin),
        parse_skill_md(RUST_SCALABILITY_MD, "rust-scalability-reliability", None, SkillScope::Builtin),
        parse_skill_md(RUST_VERIFY_GATE_MD, "rust-verification-gate", None, SkillScope::Builtin),
        // Dedicated QA / Testing pipeline skills (on-demand via `load_skill` or `/skill`, toggleable to Strict in UI)
        parse_skill_md(TEST_PLANNER_MD, "test-planner", None, SkillScope::Builtin),
        parse_skill_md(FUNCTIONAL_TESTING_MD, "functional-testing", None, SkillScope::Builtin),
        parse_skill_md(UI_UX_TESTING_MD, "ui-ux-testing", None, SkillScope::Builtin),
        parse_skill_md(E2E_TESTING_MD, "e2e-testing", None, SkillScope::Builtin),
        parse_skill_md(MOBILE_TEST_MD, "mobile-test", None, SkillScope::Builtin),
        // Workflow utility skills
        Skill {
            name: "debug-build".into(),
            description: "Systematic compile, test, and root-cause debugging workflow using terminal & debug tools".into(),
            body: "# Debug & Build Workflow\n\
                   1. Inspect build files (`Cargo.toml`, `CMakeLists.txt`, `package.json`) with `list_dir` / `read_file`.\n\
                   2. Run the project's build/test command via `run_command` and inspect exact errors.\n\
                   3. Apply minimal targeted fixes with `edit_file`.\n\
                   4. Re-run tests to confirm zero failures and zero warnings.".into(),
            path: None,
            scope: SkillScope::Builtin,
            allowed_tools: vec!["list_dir".into(), "read_file".into(), "edit_file".into(), "run_command".into(), "debug_inspect".into()],
            enabled: true,
            pinned: false,
            strict: false,
        },
        Skill {
            name: "web-test".into(),
            description: "Test local web apps and HTTP APIs using the built-in Testing Browser and Network DevTools".into(),
            body: "# Web & API Testing Workflow\n\
                   1. Check listening ports with `debug_inspect` (mode: `ports`).\n\
                   2. Open the target URL with `browser_navigate` to capture status, latency, links, text, and visual screenshot.\n\
                   3. Test JSON endpoints with `browser_http_request` and inspect headers/status.".into(),
            path: None,
            scope: SkillScope::Builtin,
            allowed_tools: vec!["debug_inspect".into(), "browser_navigate".into(), "browser_http_request".into(), "browser_inspect".into()],
            enabled: true,
            pinned: false,
            strict: false,
        },
        Skill {
            name: "code-review".into(),
            description: "Thorough git diff and security/correctness audit of recent changes".into(),
            body: "# Code Review Workflow\n\
                   1. Run `git status -sb` and `git diff` via `run_command`.\n\
                   2. Audit concurrency, error handling, deadlocks, and missing tests.\n\
                   3. Report prioritized findings with exact file paths and line numbers.".into(),
            path: None,
            scope: SkillScope::Builtin,
            allowed_tools: vec!["run_command".into(), "read_file".into(), "grep_search".into()],
            enabled: true,
            pinned: false,
            strict: false,
        },
    ]
}
