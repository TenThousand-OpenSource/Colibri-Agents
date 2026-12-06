---
name: rust-scalability-reliability
description: Mandatory rules for scalable concurrency, fault isolation, graceful cancellation, and observability in production Rust systems.
allowed-tools: read_file, write_file, edit_file, grep_search, run_command, debug_inspect
pinned: true
strict: true
---

# Rust Scalability, Concurrency & Reliability (Strict Rules)

You MUST strictly follow these rules so the application scales cleanly across cores, agents, and workloads:

1. **Structured Concurrency & Cancellation**
   - Every long-running async task or worker must accept a cancellation signal (`tokio::sync::watch` / cancellation token) and terminate cleanly when stopped.
   - Run independent I/O operations concurrently (`tokio::join!`, `futures_util::future::join_all`) rather than sequentially.

2. **Minimal Lock Contention**
   - Keep critical sections tiny: lock, read/mutate minimal state or clone a small snapshot, and drop the lock immediately.
   - Coordinate concurrent writes to shared external resources (e.g., workspace files) with dedicated async locks or atomic write-and-rename patterns.

3. **Fault Isolation & Graceful Degradation**
   - Treat every external dependency (local LLM server, HTTP endpoints, OS utilities, optional binaries like Chrome) as fallible.
   - Provide explicit timeouts, clear contextual error messages (include URL/path/operation), and safe fallbacks (e.g., retrying without unsupported optional flags) instead of panicking or hanging.

4. **Built-in Observability**
   - Log lifecycle transitions, external requests, errors, and performance metrics with structured levels (`TRACE`, `DEBUG`, `INFO`, `WARN`, `ERROR`) and module tags.
   - Never silently discard errors in background tasks without logging or surfacing state to the user.
