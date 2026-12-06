---
name: test-planner
description: Inspects target functionality, maps risks and user flows, and produces a structured, prioritized test plan before writing tests.
allowed-tools: list_dir, read_file, grep_search, debug_inspect, write_file
pinned: false
strict: false
---

# Feature Discovery & Test Planning Workflow

Follow this exact sequence before writing tests for any feature or application:

1. **Study the Target Functionality**
   - Map the affected crates/modules with `list_dir` and inspect recent changes via `debug_inspect` (`mode: "git"`).
   - Read the public interfaces, state transitions, error paths, async tasks, locks, external I/O boundaries, and UI components with `read_file` and `grep_search`.
   - Identify every invariant, edge case, and failure mode (empty inputs, malformed payloads, network failures, timeouts, cancellation, concurrent writes, mutex re-entry).

2. **Build a Concrete Test Plan**
   - Group scenarios into 4 layers:
     - **Unit / Functional (`functional-testing`)**: pure logic, parsers, state machines, tool execution, error handling, lock/deadlock regressions.
     - **Integration (`functional-testing`)**: cross-module flows, mock HTTP/SSE servers, subprocess streaming, approval gates, multi-agent coordination.
     - **UI / UX (`ui-ux-testing`)**: all views/tabs, empty/loading/error states, shortcuts, layout bounds, visual verification.
     - **End-to-End (`e2e-testing`)**: real compiled binary/server startup, real port & API verification, log audit, clean shutdown.
   - Format the plan as a concise markdown table:
     `| ID | Layer | Priority | Scenario | Verification / Assertion |`
   - Prioritize `P0` (critical paths, crashes, hangs, data loss), `P1` (edge cases, error recovery, UX states), `P2` (nice-to-have polish).

3. **Execute the Plan via Specialist Testing Skills**
   - After presenting (or saving) the Test Plan, load and execute the matching skills (`functional-testing`, `ui-ux-testing`, `e2e-testing`) to implement and run every `P0` and `P1` test.
