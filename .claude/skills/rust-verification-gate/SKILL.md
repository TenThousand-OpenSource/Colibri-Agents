---
name: rust-verification-gate
description: Mandatory compile, warning-free, automated testing, and architecture audit gate before completing any Rust task.
allowed-tools: read_file, grep_search, run_command, debug_inspect, browser_navigate, browser_http_request
pinned: true
strict: true
---

# Rust Verification & Quality Gate (Strict Rules)

Before declaring ANY Rust engineering task complete, you MUST pass all 4 verification checks:

1. **Zero-Warning Compilation**
   - Run `cargo check --workspace --all-targets` (or `cargo test --no-run`) and fix **every compiler error and warning** (unused imports, unused dependencies, dead code, type fallbacks).

2. **Automated Tests Covering Real Edge Cases**
   - For non-trivial features, call `load_skill` on `test-planner` first to design a prioritized test plan, then execute the matching specialist skills (`functional-testing`, `ui-ux-testing`, `e2e-testing`).
   - Add or update unit and integration tests for every new feature and bug fix.
   - Always include regression tests for concurrency/deadlocks, timeouts, error paths, and edge-case inputs—not only happy paths.
   - Run `cargo test` and verify 100% pass rate.

3. **Architecture & Maintainability Audit**
   - Check file sizes (`wc -l`) to confirm no file bloated past ~350 lines.
   - Verify no code was duplicated across crates/modules and dependency direction remains acyclic.
   - Audit every new `.await` and `Mutex::lock()` to confirm zero lock-across-await or re-entrant deadlock bugs.

4. **Runtime Verification**
   - For web/API services, verify endpoints with `browser_navigate` / `browser_http_request`.
   - For CLI/desktop binaries, build and smoke-test the real binary and inspect logs for zero runtime errors.
