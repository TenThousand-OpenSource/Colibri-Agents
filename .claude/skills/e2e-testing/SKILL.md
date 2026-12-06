---
name: e2e-testing
description: Executes end-to-end application verification against the real compiled binary or server, testing live flows, ports, APIs, logs, and clean shutdown.
allowed-tools: run_command, debug_inspect, browser_navigate, browser_http_request, browser_inspect, capture_screen, read_file
pinned: false
strict: false
---

# End-to-End (E2E) Application Testing Workflow

Validate the real assembled application from build to live user workflows:

1. **Build the Real Artifact**
   - Compile the release binary or production bundle (`cargo build --release` / project build command) and verify zero compiler errors or warnings.

2. **Verify Live Runtime & Services**
   - Inspect active local servers and ports with `debug_inspect` (`mode: "ports"`).
   - Start or connect to the real application/backend with explicit health checks and timeouts.

3. **Execute Real End-to-End User Journeys**
   - Drive real workflows against the running system:
     - HTTP/REST/Web flows via `browser_navigate` and `browser_http_request` (assert HTTP status, latency, JSON schema, rendered DOM).
     - CLI/tool/agent workflows via `run_command` against realistic workspace fixtures.
   - Verify side effects (created/edited files, git diffs, persisted configs, UI updates).

4. **Log & Shutdown Audit**
   - Inspect application logs (`ERROR`/`WARN` entries) to confirm zero unexpected panics, uncaught exceptions, or silent failures.
   - Verify clean shutdown with zero leftover zombie/orphan processes.
   - Summarize observed E2E results with exact commands, statuses, and any environment limitations.
