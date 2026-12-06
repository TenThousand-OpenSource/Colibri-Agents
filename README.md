<div align="center">

# Colibri Agents — Open-Source Agentic AI & Local Coding Agents IDE

**Pure-Rust open-source AI Agents desktop IDE for autonomous coding agents, multi-agent workflows, design, QA, and local-first Agentic AI — zero Electron, zero WebView.**

[![Rust 2024](https://img.shields.io/badge/Rust-Edition%202024-orange?logo=rust)](https://www.rust-lang.org/)
[![GUI: egui 0.31](https://img.shields.io/badge/GUI-egui%20%2F%20eframe%200.31-6366f1)](https://github.com/emilk/egui)
[![OpenAI Compatible](https://img.shields.io/badge/LLM-Colibri%20%7C%20Ollama%20%7C%20llama.cpp%20%7C%20OpenAI%20%7C%20Claude%20%7C%20Gemini-10b981)](#-llm-server-compatibility)
[![Claude Skills](https://img.shields.io/badge/Skills-Claude%20SKILL.md%20Compatible-8b5cf6)](#-skills-system-claude-skillmd-compatible)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE.md)
[![Developed by TenThousand](https://img.shields.io/badge/Developed%20by-TenThousand-0f172a)](https://tenthousand.io)

*An open-source, local-first alternative to cloud-only coding agents and agentic IDEs — run autonomous AI agents natively on your machine with **Colibri**, **Ollama**, **llama.cpp**, **LM Studio**, or connect **OpenAI**, **Anthropic Claude**, **DeepSeek**, and **Google Gemini**.*

<br />

<img src="docs/screenshot-workspace.jpg" alt="Colibri Agents — Open-Source Agentic AI & Multi-Agent Coding IDE Screenshot" width="100%" />

</div>

---

## Table of Contents

- [What Is Colibri Agents?](#-what-is-colibri-agents)
- [Tech Stack & Architecture](#-tech-stack--architecture)
- [LLM Server Compatibility](#-llm-server-compatibility)
- [Key Features](#-key-features)
- [Cross-Functional AI Company Roster](#-cross-functional-ai-company-roster)
- [Skills System (Claude `SKILL.md` Compatible)](#-skills-system-claude-skillmd-compatible)
- [Built-in Agent Toolset](#-built-in-agent-toolset)
- [Quick Start](#-quick-start)
- [Keyboard Shortcuts](#-keyboard-shortcuts)
- [Security, Privacy & Local Storage](#-security-privacy--local-storage)
- [Contributing](#-contributing)
- [License](#-license)

---

## What Is Colibri Agents?

**Colibri Agents** (`colibri-agentic-ide`) is an **open-source Agentic AI workspace and autonomous coding agents IDE** written entirely in **Rust**. Instead of wrapping a browser engine in Electron or WebView, the entire desktop studio — multi-agent orchestrator, native code editor, syntax highlighter, non-blocking terminal, interactive CDP browser viewport, iOS/Android mobile simulator bridge, diff reviewer, Git client, and hybrid memory — renders directly on the GPU via `egui` / `eframe`.

Every new chat starts lean in **Direct Chat (0 agents, 0 skills)** so everyday questions and brainstorming get instant, low-latency answers without prompt bloat. As soon as you assign a real engineering, design, QA, or marketing task, Colibri Agents automatically spawns only the **AI agents** needed for the job, awards each specialist its relevant `SKILL.md` skills and scoped toolset, coordinates them on a shared **Team Board**, splits work across non-overlapping files, runs real builds and live browser/mobile tests, and presents reviewable diffs with one-click rewind checkpoints.

---

## Tech Stack & Architecture

- **Language:** Rust (Edition 2024, `opt-level = 3`, Thin LTO)
- **Native GUI:** `egui` / `eframe 0.31` (zero WebView, zero Electron, minimal RAM footprint)
- **Async Runtime & Networking:** `tokio 1` (multi-threaded), `reqwest 0.12` (`rustls-tls`, SSE streaming), custom pure-Rust RFC-6455 WebSocket client for Chrome DevTools Protocol (CDP)
- **Persistence & Search:** Direct SQLite 3 WAL integration (`libsqlite3`) with FTS5 BM25 + TF-IDF vector hybrid search + human-readable Markdown memory mirror
- **Diffing & Filesystem:** `similar`, `walkdir`, `regex`, `rfd` (native OS dialogs), `image` (PNG/JPEG), `sysinfo`

### Multi-Crate Workspace Layout

Strictly layered Cargo workspace with one-way dependencies (`core` → `memory` / `llm` / `runtime` → `agent` → `desktop`):

```text
crates/
├── core/      # colibri-ide-core    — shared domain types (ThinkingMode, ColibriModel, ToolCall),
│              #                       secret-redacting LogStore, safe path validation, UTF-8 helpers
├── memory/    # colibri-ide-memory  — SQLite 3 WAL storage, FTS5 + vector hybrid code/memory search,
│              #                       structural Repo Map (Project Atlas), Owner Auto-Learning
├── llm/       # colibri-ide-llm     — async OpenAI-compatible SSE streaming client, Thinking effort
│              #                       control with fallback, local model discovery & Colibri switcher
├── runtime/   # colibri-ide-runtime — non-blocking Terminal & Background Processes, Interactive CDP
│              #                       Testing Browser, iOS/Android Mobile Bridge, SKILL.md loader,
│              #                       Screen Share, CGEvent Input + Kill Switch, Audio/TTS, stdio MCP
├── agent/     # colibri-ide-agent   — AgentFleet, Universal Orchestrator, 13-role Company Roster,
│              #                       Auto-Scale Planner, Team Board, Diff Review, Checkpoints, Hooks
└── desktop/   # colibri-agentic-ide — native egui/eframe desktop shell, IDE Editor + Focus Overlay,
               #                       Workspace Explorer, Git + AI Commit, Command Palette, Views
```

---

## LLM Server Compatibility

**Does Colibri Agents work only with Colibri?** **No!**

While **[Colibri](https://github.com/JustVugg/colibri)** (`coli serve`) is the default local backend with deep native integration, **Colibri Agents includes a dedicated `⚙ Settings` screen** where you can switch at any time between **Local LLM Servers** and **Cloud API Tokens** — each provider saves its own URL, token (stored locally with `0600` permissions in `~/.colibri-agents/settings.json`), and preferred model independently:

| Provider / Gateway | Mode | Default Endpoint | Auth / Token | Live Models & Streaming |
| :--- | :---: | :--- | :--- | :--- |
| **[Colibri (`coli serve`)](https://github.com/JustVugg/colibri)** *(Default)* | Local | `http://127.0.0.1:8000` | Optional (`COLI_API_KEY`) | Native `/health` telemetry (KV slots, real context limit, tok/s, RSS), local `.colibri`/GGUF discovery & 1-click switcher |
| **Ollama** | Local | `http://127.0.0.1:11434` | Optional | Live `/v1/models`, SSE streaming & function calling |
| **llama.cpp (`llama-server`)** | Local | `http://127.0.0.1:8080` | Optional | Live `/v1/models`, `/health` `n_ctx`, Jinja tool calling |
| **LM Studio** | Local | `http://127.0.0.1:1234` | Optional | Live `/v1/models`, SSE streaming, tools & vision |
| **Custom OpenAI Server** *(vLLM, SGLang, MLX-LM, OpenRouter)* | Local / Custom | Configurable | Optional Bearer | Any OpenAI-compatible `/v1` endpoint |
| **OpenAI** | Cloud | `https://api.openai.com` | `OPENAI_API_KEY` | Live token-authorized model list (`gpt-5`, `gpt-4.1`, `o3`, `o4-mini`), tools, vision, reasoning effort |
| **Anthropic / Claude Code** | Cloud | `https://api.anthropic.com` | `ANTHROPIC_API_KEY` or Claude Code token | Native `/v1/messages` SSE streaming, tool use, vision, Extended Thinking, live authorized Claude models |
| **DeepSeek** | Cloud | `https://api.deepseek.com` | `DEEPSEEK_API_KEY` | Live models (`deepseek-chat`, `deepseek-reasoner`) with streaming reasoning blocks |
| **Google Gemini** | Cloud | `https://generativelanguage.googleapis.com/v1beta/openai` | `GEMINI_API_KEY` | Live authorized Gemini models (`gemini-2.5-pro`, `gemini-2.5-flash`), tools, vision, thinking |

> **Automatic Model Sync & Token Validation:** When you switch from Colibri to Claude, Gemini, OpenAI, or DeepSeek in **`⚙ Settings`**, Colibri Agents validates your token against the provider's live `/models` API and immediately pulls only the models authorized for your token into the main Chat dropdown. If a token is missing, invalid, or rejected (`401`/`403`), an explicit error notice is displayed directly in the active chat.

> **Graceful Thinking Fallback:** When `Thinking` is toggled between `Off` / `Low` / `Medium` / `High` / `XHigh`, Colibri Agents maps effort natively per provider (Colibri `enable_thinking` + `reasoning_effort`, Anthropic Extended Thinking `budget_tokens`, Gemini/OpenAI `reasoning_effort`) and automatically retries without thinking parameters if a server/model doesn't support them.

---

## Key Features

### Multi-Agent Chat & Smart Workflow
- **Multi-Chat Isolation:** Run multiple independent chats side by side, each bound to its own workspace folder, model, agents, diffs, checkpoints, and skill overrides. Deleting a chat immediately cancels all its agents and terminates every background process it spawned.
- **General Chat vs. Focused Agent:** Switch seamlessly between **General Chat** (unified chronological team stream where new goals are orchestrated across specialists) and any individual agent card (direct 1-on-1 steering).
- **Auto-Queue & `Send Now`:** When agents are busy, sending follow-up messages (or `Cmd+Enter`) automatically enqueues them (preserving attached images/files) into the visible per-chat **Task Queue**. Tasks auto-run sequentially when agents finish, or click **`↑ Send Now`** to launch any queued task immediately.
- **Parallel Advisor Chat (`💬 Chat`):** Discuss ideas or ask questions in parallel without interrupting agents currently editing code.
- **Unified Send Button + Embedded Context Ring:** A circular context-window gauge lives directly inside the Send button — showing remaining context %, token usage on hover, live orbiting progress while busy, and one-click/right-click context compaction (`Compact`).
- **Interactive `ask_user` Cards:** Agents can ask multiple-choice questions (plus custom answers) **non-blocking by default** — continuing unambiguous work in parallel while waiting for your choice.
- **`@`-Mentions & Multimodal Attachments:** Type `@` in chat for live autocomplete of Company Specialists and workspace files; attach images (PNG/JPG/WebP for vision models) or files via `📎 Attach` or drag-and-drop from Finder.
- **Plan Mode & Live Progress Checklist:** Toggle read-only **Plan Mode** to inspect an implementation plan before any file is modified, with a live `update_steps` checklist and `update_focus` activity timer.

### Full Native IDE Code Editor & Workspace Explorer
- **Direct Code Editor (`File` tab & Fullscreen `Focus IDE`):** Multi-tab native editor with zero-dependency syntax highlighting (Rust, JS/TS, HTML, CSS, Python, JSON, TOML/YAML, Shell, Markdown), line numbers, manual `Cmd+S` save + optional `Auto-Save (1.2s)`, automatic rewind checkpoints, and live disk sync.
- **In-File & Workspace Search/Replace:** `Cmd+F` / `Cmd+H` inside the active file, and `Cmd+Shift+F` across the entire workspace with automatic pre-edit checkpoints.
- **Fullscreen `Focus IDE` (`Cmd+Shift+E` / `Esc`):** Distraction-free full-window IDE overlay with collapsible file tree, search & replace, and open tabs while agents continue running in the background.
- **IDE Workspace Explorer:** Hierarchical collapsible tree showing dotfiles by default (`.env`, `.git`, `.config`, `.claude`), inline New File (`+`), New Folder, Import Files, native OS **Drag-and-Drop** from Finder, `Reveal in Finder`, Rename, and safe Delete with confirmation & checkpoint.

### Git Source Control & Diff Review Modes
- **Built-in Git Panel (`🌿 Git`):** Live branch status, modified/staged/untracked file list, per-file colored unified diffs, Stage / Unstage / Discard, Commit, and **`✨ AI Commit`** (generates a Conventional Commit message via your active LLM).
- **Interactive `± Diffs` Review Modes:** Choose how agent file edits are reviewed per chat:
  - **`Auto`:** Accept edits automatically (checkpoints still saved for instant rewind).
  - **`Partial`:** Small routine edits are auto-accepted; larger changes or sensitive config files (`Cargo.toml`, `package.json`, `.env`, lockfiles, workflows) are flagged for review.
  - **`Manual`:** Every modified file awaits explicit `✓ Keep`, `✓ Keep All`, or `↩ Undo File`.

### Interactive Testing Browser & Network DevTools
- **Pure-Rust CDP Browser (`🌐 Browser`):** Drives local Chrome/Chromium over a pure-Rust RFC-6455 WebSocket implementation of Chrome DevTools Protocol (no WebView required).
- **Live Interactive Viewport:** Click directly on rendered web pages (with click-target telemetry, visual click ripple, and same-tab handling for `target="_blank"` links), scroll, type text, press keys (`Enter`/`Esc`), and switch responsive viewports (`1440×900`, `1280×800`, `1024×768`, `390×844`).
- **Full DevTools Tabs:** Interactive viewport, Readable DOM & clickable Links, Live JS Console & Page Errors, HTTP/REST API Tester (`GET`/`POST`/`PUT`/`PATCH`/`DELETE`) with Network Log, and Response Headers / Raw Source.

### Integrated Non-Blocking Terminal, Mobile Bridge & OS Automation
- **Non-Blocking Terminal & Debugger (`💻 Terminal`):** Multi-tab shell (`zsh -f -c`, never hangs on interactive prompts or pagers), persistent `cd` tracking, live agent command streaming, Background Daemon manager, active port scanner (`lsof`) with one-click Open in Browser / Kill PID, and local toolchain probe.
- **iOS Simulator & Android Emulator Bridge (`📱 Mobile`):** Discover, boot, and shut down iOS Simulators (`xcrun simctl`) and Android Emulators/AVDs (`adb`), capture live screenshots, tap/swipe/type directly on the phone viewport, inspect clickable UI Trees (`uiautomator` / accessibility), open deep links, and stream device logs (`logcat` / `simctl log`).
- **Live Screen Share & macOS Desktop Automation (`🖥 Screen`, `🧩 Apps`):** Screen capture, macOS Accessibility UI tree inspection, native CGEvent mouse/keyboard control with hardware **Kill Switch**, installed app launcher, clipboard access, AppleScript, and pure-Rust WAV/TTS audio.
- **Hybrid Memory & Owner Personalization (`🧠 Memory`):** Persistent SQLite WAL + FTS5 + vector search over indexed code chunks and project decisions, structural **Repo Map**, automatic **File Checkpoints & Rewind**, and **Auto-Learning Owner Preferences** mirrored as editable Markdown files in `~/.colibri-agents/memory/`.
- **System Monitor & Structured Logs (`📊 Monitor`, `📜 Logs`):** Real-time CPU/RAM/process metrics, Colibri KV-slot & inference telemetry, and secret-redacted filterable logs.

---

## Cross-Functional AI Company Roster

Fresh chats start lean with **1 universal `Orchestrator`** — never assuming your task is strictly coding. Specialists are recruited **on demand** (automatically via `delegate_task` / `consult_agent`, via `@Role` mentions, or manually via `+ Specialist` and the `🏢 Team` Kanban board):

| Department | Specialists | Core Focus |
| :--- | :--- | :--- |
| **🎯 Coordination** | `Orchestrator` | Goal analysis, team assembly, parallel delegation, synthesis |
| **🧭 Product & PM** | `Product Owner`, `Project Manager` | Value prop, PRD, MVP scope, milestones, dependency & risk tracking |
| **🎨 Design & UX** | `UI/UX Designer`, `Brand & Visual Designer` | UX flows, design systems, CSS/tokens, visual identity, SVG craft |
| **⚙️ Engineering** | `Software Architect`, `Frontend Engineer`, `Backend Engineer`, `Mobile Engineer` | Architecture & ADRs, web UI, APIs/services/DBs, iOS/Android/Flutter |
| **🛡️ QA & DevOps** | `QA Engineer`, `DevOps Engineer` | Automated tests, live Browser & Mobile audits, Docker/CI/CD/daemons |
| **📣 Marketing & Growth** | `Marketing Strategist`, `Copywriter` | Positioning, ICP, GTM, SEO/funnels, high-converting landing & product copy |

Specialists collaborate on the chat's **Team Discussion Board** (`🏢 Team` tab) using `consult_agent`, `post_team_message` (`proposal`, `critique`, `decision`, `handoff`, `question`, `status`), and `delegate_task(..., owned_files)` to avoid conflicting edits. You can also set **per-department Thinking overrides** and reassign tasks directly from the Team Board.

---

## Skills System (Claude `SKILL.md` Compatible)

Colibri Agents includes a full **Claude-compatible Skills engine** supporting workspace, global, and built-in skills, per-chat enable/disable/pin/strict overrides, `/skill-name` slash triggers, `load_skill` tool calls, and an inline Skill Creator.

### Discovery Paths

Skills are automatically discovered from:
- **Workspace:** `.claude/skills/*/SKILL.md`, `.colibri/skills/*/SKILL.md`, `.agents/skills/*/SKILL.md`, `.claude/commands/*.md`
- **Global:** `~/.claude/skills/*/SKILL.md`, `~/.colibri/skills/*/SKILL.md`, `~/.agents/skills/*/SKILL.md`, `~/.claude/commands/*.md`

### Built-in Skills (12 Embedded)

| Category | Skill | Mode | Description |
| :--- | :--- | :--- | :--- |
| **Rust Guardrails** | `/rust-clean-architecture` | `Strict` + `Pinned` | Clean crate/module boundaries, small cohesive files, zero duplication |
| **Rust Guardrails** | `/rust-high-performance` | `Strict` + `Pinned` | Zero unnecessary allocations, lock-free hot paths, async hygiene |
| **Rust Guardrails** | `/rust-scalability-reliability` | `Strict` + `Pinned` | Explicit timeouts, `kill_on_drop`, graceful cancellation, zero Mutex across `.await` |
| **Rust Guardrails** | `/rust-verification-gate` | `Strict` + `Pinned` | Mandatory `cargo clippy -- -D warnings`, `cargo test`, and release verification |
| **QA & Testing** | `/test-planner` | On-demand | Risk-based test planning & test matrix design |
| **QA & Testing** | `/functional-testing` | On-demand | Functional & API contract verification |
| **QA & Testing** | `/ui-ux-testing` | On-demand | Visual hierarchy, responsive viewports & accessibility audits |
| **QA & Testing** | `/e2e-testing` | On-demand | End-to-end user flow verification in the live CDP browser |
| **QA & Testing** | `/mobile-test` | On-demand | iOS Simulator & Android Emulator UI tree, tap, screenshot & log testing |
| **Dev Workflows** | `/debug-build` | On-demand | Systematic compile, test, and root-cause debugging |
| **Dev Workflows** | `/web-test` | On-demand | Live web app & REST API testing with Browser + Network DevTools |
| **Dev Workflows** | `/code-review` | On-demand | Thorough `git diff`, concurrency, security, and correctness audit |

> **`Strict` vs. `Pinned` vs. On-Demand:** Skills marked `strict: true` are injected as non-negotiable engineering guardrails into every agent and the swarm planner. Every skill can be toggled **globally** or **per chat** directly from the chat header or composer dropdown.

### Creating a Custom Skill

Create `.claude/skills/my-skill/SKILL.md` (or use the **+ New Skill** button in the `✨ Skills` tab):

```markdown
---
name: my-skill
description: Concise summary of when and how agents should use this skill
pinned: false
strict: false
allowed-tools: [read_file, edit_file, run_command]
---

# My Custom Skill
1. Inspect the relevant files first.
2. Follow team conventions and verify with tests.
```

---

## Built-in Agent Toolset

Agents have access to **55+ native OpenAI-format tools** (automatically restricted to read-only tools when **Plan Mode** is active):

- **Code & Filesystem:** `read_file`, `outline_file`, `list_dir`, `find_files`, `grep_search`, `write_file`, `edit_file`, `multi_edit`, `lsp_diagnostics`
- **Memory & Knowledge:** `repo_map`, `code_search`, `memory_search`, `memory_store`, `remember_user_preference`, `load_skill`
- **Terminal & Processes:** `run_command`, `start_process`, `read_process_logs`, `send_process_input`, `stop_process`, `debug_inspect`
- **Multi-Agent & User UX:** `delegate_task`, `consult_agent`, `post_team_message`, `spawn_agent`, `ask_user`, `update_steps`, `update_focus`
- **Interactive Browser (CDP):** `browser_navigate`, `browser_click`, `browser_type`, `browser_eval_js`, `browser_a11y_snapshot`, `browser_console_logs`, `browser_http_request`, `browser_inspect`
- **Mobile Simulators/Emulators:** `mobile_list_devices`, `mobile_boot`, `mobile_shutdown`, `mobile_install_and_launch`, `mobile_screenshot`, `mobile_ui_tree`, `mobile_tap`, `mobile_swipe`, `mobile_type`, `mobile_key`, `mobile_open_deeplink`, `mobile_logs`
- **Desktop OS, Audio & MCP:** `capture_screen`, `ui_tree`, `mouse_move`, `mouse_click`, `mouse_drag`, `mouse_scroll`, `keyboard_type`, `keyboard_shortcut`, `open_app`, `list_installed_apps`, `clipboard_read`, `clipboard_write`, `apple_script`, `play_audio`, `play_tone`, `speak_text`, `mcp_list_tools`, `mcp_call`

---

## Quick Start

### Step 1: Set Up a Local LLM Server — Colibri (Recommended Default)

By default, **Colibri Agents** connects to a local **[Colibri](https://github.com/JustVugg/colibri)** server at `http://127.0.0.1:8000`. If you don't have a local LLM server installed yet, install **Colibri** first:

```bash
# 1. Clone the Colibri inference engine repository
git clone https://github.com/JustVugg/colibri.git ~/apps/colibri
cd ~/apps/colibri/c

# 2. Run interactive setup (detects hardware, builds the engine, downloads a model)
./coli setup

# 3. Start the OpenAI-compatible local server on http://127.0.0.1:8000
./coli serve --model ~/colibri-models/<your-model>.colibri --host 127.0.0.1 --port 8000
```

> **No local GPU/RAM or prefer another server?** You can skip Colibri completely and run against **Ollama**, **llama.cpp**, **LM Studio**, or a cloud token (**OpenAI**, **Claude / Claude Code**, **DeepSeek**, **Google Gemini**) right inside the **`⚙ Settings`** tab!

### Step 2: Build & Launch Colibri Agents

**Prerequisites:**
- **Rust toolchain** (1.85+ / Edition 2024): [rustup.rs](https://rustup.rs/)
- **Optional:** Google Chrome / Chromium (for Interactive CDP Browser), Xcode / Android SDK (for Mobile Simulator Bridge)
- **Platform:** Optimized for **macOS** (Apple Silicon & Intel); core workspace, LLM, memory, and browser crates are pure Rust.

```bash
# Clone the repository
git clone https://github.com/<your-org>/colibri-agentic-ide.git
cd colibri-agentic-ide

# Run the test suite across all crates
cargo test

# Run strict lint checks
cargo clippy --workspace --all-targets -- -D warnings

# Build and launch the optimized native desktop app
cargo run --release -p colibri-agentic-ide
```

### Step 3: Switch Providers Anytime in `⚙ Settings`

1. Open the **`⚙ Settings`** tab in the top bar (or click the gateway status pill in the top-right corner).
2. Pick a **Local Server** (`Colibri`, `Ollama`, `llama.cpp`, `LM Studio`, `Custom`) or a **Cloud Provider** (`OpenAI`, `Claude / Claude Code`, `DeepSeek`, `Google Gemini`).
3. Enter the server URL or API token (or click **Load ENV** to import `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN`, `DEEPSEEK_API_KEY`, or `GEMINI_API_KEY`).
4. Click **Save & Test Connection** — all models authorized for your token are fetched automatically into the main Chat screen.

---

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Cmd + Enter` | Send prompt (or auto-enqueue when agents are busy) |
| `Cmd + K` | Open Command Palette |
| `Cmd + Shift + E` | Toggle Fullscreen **Focus IDE** overlay (`Esc` to return) |
| `Cmd + S` | Save active file in the IDE Editor |
| `Cmd + F` / `Cmd + H` | Find / Replace in active file |
| `Cmd + Shift + F` | Search & Replace across workspace files |

---

## Security, Privacy & Local Storage

- **100% Local-First:** No telemetry, no mandatory cloud account. All chats, embeddings, checkpoints, and preferences stay on your machine under `~/.colibri-agents/` (`colibri.db` SQLite WAL + `~/.colibri-agents/memory/`).
- **Path Safety & Checkpoints:** File writes are validated via `validate_safe_write_path` (blocking system directories and unsafe traversal) and snapshot pre-edit checkpoints before modification.
- **Secret Redaction:** `LogStore` automatically redacts API keys, bearer tokens, and secrets before writing structured logs.
- **Security Hooks & Approval Gates:** Dangerous shell commands, execution policies (`Auto`, `Review`, `AskOnly`), and desktop input automation are gated with configurable hooks and a Kill Switch.

---

## Contributing

Contributions are welcome! Please follow the workspace engineering standards:

1. Keep modules focused and cohesive inside the proper crate (`core`, `memory`, `llm`, `runtime`, `agent`, `desktop`).
2. Never hold a `std::sync::MutexGuard` across `.await`; always attach explicit timeouts and `.kill_on_drop(true)` to child processes.
3. Verify your changes before opening a PR:

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo test
cargo build --release
```

---

## License

Developed by **[TenThousand](https://tenthousand.io)** and released as open-source software under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** with full rights to use, modify, fork, and redistribute.

See [LICENSE.md](LICENSE.md) for the complete license terms, warranty disclaimer, limitation of liability, and AI/automation risk notice.

---

### Topics & Search Keywords

`agentic-ai` · `ai-agents` · `open-source-agents` · `coding-agents` · `autonomous-ai-agents` · `multi-agent-system` · `agentic-ide` · `ai-coding-assistant` · `local-llm` · `rust-ide` · `egui` · `openai-compatible` · `claude-skills` · `ollama` · `llama-cpp` · `colibri`
