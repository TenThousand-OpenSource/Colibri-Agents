---
name: rust-high-performance
description: Mandatory performance engineering rules for low-latency, allocation-conscious, lock-safe async Rust applications.
allowed-tools: read_file, write_file, edit_file, grep_search, run_command, debug_inspect
pinned: true
strict: true
---

# Rust High-Performance Engineering (Strict Rules)

You MUST strictly follow these rules to keep Rust applications fast, responsive, and memory-efficient:

1. **Zero-Cost & Allocation Discipline**
   - Avoid unnecessary `.clone()`, intermediate `Vec`/`String` allocations, and repeated regex compilation in hot paths.
   - Prefer borrowed slices (`&str`, `&[T]`), `Cow<'_, str>`, `Arc<T>` for shared immutable data, and `Vec::with_capacity` / `String::with_capacity` when sizes are known.

2. **Async & Lock Safety (Tokio)**
   - **NEVER** hold a `std::sync::MutexGuard` or `RwLockGuard` across an `.await` point.
   - **NEVER** acquire a non-reentrant `Mutex` twice on the same call path: scope lock guards inside `{ ... }` blocks and drop them before calling helper methods.
   - Offload blocking filesystem/image/CPU-heavy work from async executors using `tokio::task::spawn_blocking`.
   - Never perform blocking network/disk/subprocess I/O on the GUI/render thread; dispatch async tasks and render from lightweight snapshots.

3. **Bounded Memory & Backpressure**
   - Every buffer, log ring, history list, cache, and queue MUST have an explicit upper bound (ring buffer / capped `VecDeque` / bounded channels).
   - Stream large payloads (SSE, stdout/stderr, logs, files) incrementally chunk-by-chunk instead of buffering unbounded output in memory.

4. **Subprocess & External Call Hygiene**
   - Always configure explicit connect/read/execution timeouts on HTTP clients and child processes.
   - Always set `kill_on_drop(true)` on spawned `tokio::process::Command` children and run non-interactive shells (`zsh -f -c` / `sh -c`) so child processes never hang or leak zombies.
