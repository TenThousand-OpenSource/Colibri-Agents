---
name: functional-testing
description: Implements deterministic unit and integration tests from a test plan, covering logic, error paths, async/concurrency, mocks, and regressions.
allowed-tools: read_file, write_file, edit_file, grep_search, run_command
pinned: false
strict: false
---

# Functional, Unit & Integration Testing Workflow

Implement every functional and integration test item from the test plan with strict engineering rigor:

1. **Test Design Rules**
   - Isolate every test: use unique temporary directories (`uuid` suffix) and always clean them up at the end.
   - Use local ephemeral mock servers (`127.0.0.1:0`) for HTTP/SSE/API tests—never depend on external internet services.
   - Assert exact observable behavior (file contents, unified diffs, HTTP status codes, streamed deltas, error messages, exit codes), not vague `is_ok()` checks alone.

2. **Mandatory Coverage Categories**
   - **Happy path**: core user/API contract end-to-end.
   - **Error & fallback paths**: invalid inputs, HTTP 4xx/5xx, missing files, denied permissions, graceful fallback retries.
   - **Concurrency & hang prevention**: bounded deadlines (`Duration::from_secs(...)`), cancellation tokens, non-blocking shell execution, mutex deadlock regressions.

3. **Execute & Verify**
   - Run `cargo test` (or the project's test runner) via `run_command`.
   - Confirm zero flaky timing assumptions, zero warnings in test targets, and 100% pass rate.
   - Report exact test names, pass/fail counts, and any skipped/blocked cases honestly.
