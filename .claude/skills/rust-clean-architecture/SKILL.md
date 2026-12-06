---
name: rust-clean-architecture
description: Mandatory architecture standards for modular, maintainable, multi-crate Rust applications with clean boundaries and zero code duplication.
allowed-tools: list_dir, read_file, write_file, edit_file, grep_search, run_command
pinned: true
strict: true
---

# Rust Clean & Maintainable Architecture (Strict Rules)

You MUST strictly follow these rules for every design, feature, and refactor in Rust:

1. **Layered Multi-Crate / Modular DAG**
   - Separate code into cohesive layers with strictly one-way dependencies:
     `core` (domain types, errors, logging, shared utils) → `infra/runtime/io` (HTTP, DB, FS, OS, terminal) → `application/agent` (orchestration, use-cases) → `interface/ui/cli`.
   - Never introduce circular dependencies or import UI/CLI concerns into core or domain layers.

2. **Compact, Single-Responsibility Files**
   - Target **100–250 lines per file**; treat **350 lines** as a hard ceiling.
   - When a file grows beyond one clear responsibility, split it into a submodule directory (`feature/mod.rs`, `feature/types.rs`, `feature/runner.rs`).

3. **Zero Code Duplication**
   - Never copy-paste helpers, constants, parsers, or UI frames across modules.
   - Extract shared utilities into `core` (or shared `views/theme.rs` for UI primitives) and reuse them everywhere.

4. **Explicit Interfaces & Ownership**
   - Default visibility to private or `pub(crate)`; re-export only a clean, minimal public API in `lib.rs`.
   - Pass dependencies explicitly (constructor injection / owned `Arc` handles) rather than hidden global mutable state.
   - Avoid `unwrap()` / `expect()` in production paths where runtime failure is possible; propagate typed `Result<T, E>` with rich context.

5. **Team-Friendly Readability**
   - Name types, modules, and functions by domain intent, not implementation detail.
   - Keep function bodies short and linear with early returns (`let ... else { return ... }`).
