//! OpenAI-compatible JSON function tool definitions exposed to local Colibri models.

use crate::tools::ToolExecutor;
use serde_json::{Value, json};

impl ToolExecutor {
    pub fn openai_tool_definitions(allow_spawn: bool) -> Vec<Value> {
        Self::openai_tool_definitions_with_options(allow_spawn, false, false)
    }

    pub fn openai_tool_definitions_for_mode(allow_spawn: bool, plan_mode_read_only: bool) -> Vec<Value> {
        Self::openai_tool_definitions_with_options(allow_spawn, plan_mode_read_only, false)
    }

    pub fn web_research_only_definitions() -> Vec<Value> {
        vec![
            tool_def("web_search", "Search the live web and return titles, URLs, and snippets.", json!({
                "type": "object",
                "properties": { "query": { "type": "string" }, "max_results": { "type": "integer" } },
                "required": ["query"]
            })),
            tool_def("browser_navigate", "Open a URL to read its live content and links.", json!({
                "type": "object",
                "properties": { "url": { "type": "string" }, "visual": { "type": "boolean" } },
                "required": ["url"]
            })),
        ]
    }

    /// Context-aware lean toolset selector: exposes only the tool groups relevant to the active
    /// role, prompt, and toggles — cutting local LLM prompt prefill by ~6,000+ tokens on typical tasks!
    #[allow(clippy::too_many_arguments)]
    pub fn openai_tool_definitions_contextual(
        role: &str,
        prompt_hint: &str,
        allow_spawn: bool,
        plan_mode_read_only: bool,
        web_research: bool,
        attach_screen: bool,
    ) -> Vec<Value> {
        let all = Self::openai_tool_definitions_with_options(allow_spawn, plan_mode_read_only, web_research);
        let lower_p = prompt_hint.to_lowercase();
        let lower_r = role.to_lowercase();

        let is_coord = crate::roster::is_coordinator_role(role);
        let is_design_only = lower_r.contains("design") && !lower_r.contains("engineer");
        let is_content_or_product = !is_coord
            && !lower_r.contains("engineer")
            && !lower_r.contains("dev")
            && (lower_r.contains("copy")
                || lower_r.contains("product")
                || lower_r.contains("market")
                || lower_r.contains("seo")
                || lower_r.contains("growth")
                || lower_r.contains("writer"));
        let is_non_engineering = is_design_only || is_content_or_product;

        let wants_browser = web_research
            || lower_r.contains("qa")
            || lower_r.contains("frontend")
            || lower_r.contains("design")
            || ["http://", "https://", "www.", "сайт", "лендинг", "landing", "browser", "браузер", "веб", "web", "url", "api", "html", "css", "ui", "ux"]
                .iter()
                .any(|k| lower_p.contains(k));

        let wants_mobile = lower_r.contains("mobile")
            || ["ios", "android", "mobile", "мобил", "simulator", "emulator", "flutter", "swift", "kotlin", "xcode", "adb", "apk", "deeplink"]
                .iter()
                .any(|k| lower_p.contains(k));

        let wants_screen_capture = attach_screen
            || ["capture_screen", "скриншот экрана", "screenshot of screen", "screen capture"]
                .iter()
                .any(|k| lower_p.contains(k));

        let wants_computer_use = ["mouse", "мыш", "keyboard", "клавиатур", "applescript", "clipboard", "буфер", "open app", "открой прилож", "finder", "ui_tree"]
            .iter()
            .any(|k| lower_p.contains(k));

        let wants_audio = ["audio", "звук", "tts", "speak", "озвуч", "play_tone"]
            .iter()
            .any(|k| lower_p.contains(k));

        let wants_advanced_dev = !is_non_engineering
            && (lower_r.contains("devops")
                || lower_r.contains("backend")
                || lower_r.contains("architect")
                || lower_r.contains("qa")
                || ["server", "сервер", "port", "порт", "daemon", "process", "процесс", "docker", "mcp", "lsp", "diagnostic", "cargo", "npm", "git"]
                    .iter()
                    .any(|k| lower_p.contains(k)));

        all.into_iter()
            .filter(|def| {
                let name = def.pointer("/function/name").and_then(Value::as_str).unwrap_or("");
                if name == "spawn_agent" && !is_coord {
                    return false;
                }
                if is_non_engineering && matches!(name, "run_command" | "remember_user_preference" | "outline_file") {
                    return false;
                }
                if name.starts_with("mobile_") {
                    return wants_mobile;
                }
                if name.starts_with("browser_") {
                    if !wants_browser {
                        return false;
                    }
                    // Non-engineering specialists inspecting a reference site only need read/view browser tools
                    if is_non_engineering {
                        return matches!(name, "browser_navigate" | "browser_screenshot" | "browser_dom");
                    }
                    return true;
                }
                if name == "capture_screen" {
                    return wants_screen_capture || wants_computer_use;
                }
                if matches!(
                    name,
                    "mouse_move"
                        | "mouse_click"
                        | "mouse_drag"
                        | "mouse_scroll"
                        | "keyboard_type"
                        | "keyboard_shortcut"
                        | "ui_tree"
                        | "open_app"
                        | "list_installed_apps"
                        | "clipboard_read"
                        | "clipboard_write"
                        | "apple_script"
                ) {
                    return wants_computer_use;
                }
                if matches!(name, "play_audio" | "play_tone" | "speak_text") {
                    return wants_audio;
                }
                if matches!(
                    name,
                    "start_process"
                        | "read_process_logs"
                        | "send_process_input"
                        | "stop_process"
                        | "debug_inspect"
                        | "lsp_diagnostics"
                        | "mcp_list_tools"
                        | "mcp_call"
                        | "repo_map"
                        | "code_search"
                ) {
                    return wants_advanced_dev;
                }
                true
            })
            .collect()
    }

    pub fn openai_tool_definitions_with_options(
        allow_spawn: bool,
        plan_mode_read_only: bool,
        web_research: bool,
    ) -> Vec<Value> {
        let mut defs = vec![
            tool_def("read_file", "Read a file, optionally with 1-based start_line and end_line.", json!({
                "type": "object",
                "properties": { "path": { "type": "string" }, "start_line": { "type": "integer" }, "end_line": { "type": "integer" } },
                "required": ["path"]
            })),
            tool_def("outline_file", "List top-level functions, structs, classes, traits with line numbers (token-efficient).", json!({
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            })),
            tool_def("list_dir", "List files and directories inside a folder.", json!({
                "type": "object",
                "properties": { "path": { "type": "string" }, "max_depth": { "type": "integer" } }
            })),
            tool_def("find_files", "Find files matching a substring/name pattern across the workspace.", json!({
                "type": "object",
                "properties": { "pattern": { "type": "string" }, "path": { "type": "string" } }
            })),
            tool_def("grep_search", "Search for a regex or literal pattern across workspace files.", json!({
                "type": "object",
                "properties": { "pattern": { "type": "string" }, "path": { "type": "string" } },
                "required": ["pattern"]
            })),
            tool_def("repo_map", "Return a compact structural Repo Map (Project Atlas) of indexed symbols across the project.", json!({
                "type": "object",
                "properties": { "max_chars": { "type": "integer" } }
            })),
            tool_def("code_search", "Hybrid BM25 + Vector semantic search over indexed code chunks (minimal tokens).", json!({
                "type": "object",
                "properties": { "query": { "type": "string" }, "limit": { "type": "integer" } },
                "required": ["query"]
            })),
            tool_def("memory_search", "Search persistent project memory (past architectural decisions, bug fixes, active plans).", json!({
                "type": "object",
                "properties": { "query": { "type": "string" }, "limit": { "type": "integer" } }
            })),
            tool_def("debug_inspect", "Run debugger diagnostics: `ports`, `toolchains`, `git`, or `env`.", json!({
                "type": "object",
                "properties": { "mode": { "type": "string", "enum": ["ports", "toolchains", "git", "env"] } },
                "required": ["mode"]
            })),
            tool_def("lsp_diagnostics", "Get structured compiler/LSP errors and warnings for workspace or file.", json!({
                "type": "object",
                "properties": { "path": { "type": "string" } }
            })),
            tool_def("load_skill", "Load full Claude SKILL.md instructions by skill name.", json!({
                "type": "object",
                "properties": { "name": { "type": "string" } },
                "required": ["name"]
            })),
            tool_def("capture_screen", "Capture the current computer screen with active app/window metadata.", json!({
                "type": "object",
                "properties": { "display": { "type": "integer" } }
            })),
            tool_def("ui_tree", "Inspect macOS Accessibility UI tree of active/named app window with clickable coordinates.", json!({
                "type": "object",
                "properties": { "app": { "type": "string" }, "max_elements": { "type": "integer" } }
            })),
            tool_def("list_installed_apps", "List desktop applications installed on this computer.", json!({
                "type": "object",
                "properties": { "filter": { "type": "string" } }
            })),
            tool_def("clipboard_read", "Read text from the system clipboard.", json!({"type": "object", "properties": {}})),
            tool_def("browser_inspect", "Inspect built-in Testing Browser state (`text`, `links`, `headers`, `source`, `network`).", json!({
                "type": "object",
                "properties": { "mode": { "type": "string", "enum": ["text", "links", "headers", "source", "network"] } }
            })),
            tool_def("browser_console_logs", "Read captured JavaScript console logs and page errors from the CDP browser.", json!({"type": "object", "properties": {}})),
            tool_def("browser_a11y_snapshot", "Get interactive DOM/A11y elements with coordinates from the live CDP browser.", json!({
                "type": "object",
                "properties": { "url": { "type": "string" } }
            })),
        ];
        if web_research {
            defs.push(tool_def(
                "web_search",
                "Search the live internet (DuckDuckGo) for up-to-date docs, benchmarks, news, and references. Returns titles, URLs, and snippets.",
                json!({
                    "type": "object",
                    "properties": { "query": { "type": "string" }, "max_results": { "type": "integer" } },
                    "required": ["query"]
                }),
            ));
        }
        defs.extend([
            tool_def("read_process_logs", "Read latest stdout/stderr lines from a running background process.", json!({
                "type": "object",
                "properties": { "proc_id": { "type": "string" }, "tail": { "type": "integer" } },
                "required": ["proc_id"]
            })),
            tool_def("mcp_list_tools", "List configured MCP servers and their available tools.", json!({"type": "object", "properties": {}})),
            tool_def("mobile_list_devices", "List available iOS Simulators, running Android devices/emulators, and Android AVDs.", json!({"type": "object", "properties": {}})),
            tool_def("mobile_screenshot", "Capture a screenshot of the active iOS Simulator or Android Emulator/Device screen.", json!({
                "type": "object",
                "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" } }
            })),
            tool_def("mobile_ui_tree", "Inspect interactive UI hierarchy with exact tap coordinates on iOS Simulator or Android (`uiautomator`).", json!({
                "type": "object",
                "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" } }
            })),
            tool_def("mobile_logs", "Read recent logs (`logcat` on Android / `simctl log show` on iOS) with optional regex/text filter.", json!({
                "type": "object",
                "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" }, "filter": { "type": "string" }, "lines": { "type": "integer" } }
            })),
            tool_def("update_steps", "Update the live step checklist card shown in the chat UI so the user sees exact progress.", json!({
                "type": "object",
                "properties": {
                    "steps": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string" },
                                "status": { "type": "string", "enum": ["pending", "in_progress", "done", "failed"] }
                            },
                            "required": ["title", "status"]
                        }
                    }
                },
                "required": ["steps"]
            })),
            tool_def("update_focus", "Update the live single-line activity indicator shown below the checklist (e.g. 'Running integration tests').", json!({
                "type": "object",
                "properties": { "focus": { "type": "string" } },
                "required": ["focus"]
            })),
            tool_def("delegate_task", "Recruit (on-demand) or forward a task to a specialist from the Company Directory (Product Owner, Project Manager, UI/UX Designer, Brand & Visual Designer, Software Architect, Frontend Engineer, Backend Engineer, Mobile Engineer, QA Engineer, DevOps Engineer, Marketing Strategist, Copywriter). Always pass non-overlapping `owned_files` when delegating parallel file work!", json!({
                "type": "object",
                "properties": {
                    "target_role": { "type": "string" },
                    "prompt": { "type": "string" },
                    "owned_files": { "type": "array", "items": { "type": "string" } },
                    "reason": { "type": "string" },
                    "thinking_mode": { "type": "string", "enum": ["off", "low", "medium", "high", "xhigh"] }
                },
                "required": ["target_role", "prompt"]
            })),
            tool_def("post_team_message", "Post a concise proposal, critique, agreed decision, or handoff note onto the shared Team Discussion Board so all specialists and the user stay aligned.", json!({
                "type": "object",
                "properties": {
                    "to_role": { "type": "string", "description": "Target colleague role or 'all'" },
                    "kind": { "type": "string", "enum": ["proposal", "critique", "decision", "handoff", "question", "status"] },
                    "message": { "type": "string" }
                },
                "required": ["message"]
            })),
            tool_def("read_team_board", "Read recent messages from the shared Team Discussion Board (decisions, design specs, marketing copy, critiques, and handoffs from teammates) plus active specialists in this chat.", json!({
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "description": "Max recent messages to return (default 20)" }
                }
            })),
            tool_def("consult_agent", "Consult a specialist colleague (recruited on-demand if not yet in the chat) to discuss the plan, get a design/marketing/architecture critique, or align before execution. Returns their reply immediately and logs the discussion on the Team Board.", json!({
                "type": "object",
                "properties": {
                    "target_role": { "type": "string" },
                    "question": { "type": "string" },
                    "context": { "type": "string" }
                },
                "required": ["target_role", "question"]
            })),
            tool_def("remember_user_preference", "Save a lasting owner preference, coding style, taste, or feedback correction into SQLite + ~/.colibri-agents/memory/ so all future chats adapt automatically to the owner.", json!({
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["preference", "feedback"] },
                    "title": { "type": "string" },
                    "rule": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["title", "rule"]
            })),
            tool_def("ask_user", "Post an interactive multiple-choice question card (plus custom answer input) in the chat UI. Non-blocking by default (`blocking: false`) so you can IMMEDIATELY continue doing all unambiguous work in parallel while the user chooses!", json!({
                "type": "object",
                "properties": {
                    "question": { "type": "string" },
                    "recommendation": { "type": "string" },
                    "options": { "type": "array", "items": { "type": "string" } },
                    "allow_custom": { "type": "boolean" },
                    "blocking": { "type": "boolean" }
                },
                "required": ["question", "options"]
            })),
        ]);

        if !plan_mode_read_only {
            defs.extend([
                tool_def("write_file", "Create or overwrite a file (auto-saves rewind checkpoint and returns unified diff).", json!({
                    "type": "object",
                    "properties": { "path": { "type": "string" }, "content": { "type": "string" } },
                    "required": ["path", "content"]
                })),
                tool_def("edit_file", "Replace an exact target snippet in a file (auto-saves checkpoint).", json!({
                    "type": "object",
                    "properties": { "path": { "type": "string" }, "target": { "type": "string" }, "replacement": { "type": "string" } },
                    "required": ["path", "target", "replacement"]
                })),
                tool_def("multi_edit", "Apply multiple atomic search/replace edits to a single file in one tool call.", json!({
                    "type": "object",
                    "properties": {
                        "path": { "type": "string" },
                        "edits": { "type": "array", "items": { "type": "object", "properties": { "target": { "type": "string" }, "replacement": { "type": "string" } }, "required": ["target", "replacement"] } }
                    },
                    "required": ["path", "edits"]
                })),
                tool_def("memory_store", "Save a durable decision, architecture note, bug fix, or plan to persistent project vector memory.", json!({
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "enum": ["decision", "architecture", "bugfix", "plan", "fact"] },
                        "title": { "type": "string" },
                        "content": { "type": "string" },
                        "tags": { "type": "array", "items": { "type": "string" } },
                        "files": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["title", "content"]
                })),
                tool_def("run_command", "Execute a non-interactive shell command in the workspace; streams live to Terminal.", json!({
                    "type": "object",
                    "properties": { "command": { "type": "string" }, "cwd": { "type": "string" }, "timeout_secs": { "type": "integer" } },
                    "required": ["command"]
                })),
                tool_def("start_process", "Start a persistent background process (dev server, watcher, REPL) scoped to this chat.", json!({
                    "type": "object",
                    "properties": { "command": { "type": "string" }, "cwd": { "type": "string" } },
                    "required": ["command"]
                })),
                tool_def("send_process_input", "Send stdin text (append \\n for Enter) to a running background process.", json!({
                    "type": "object",
                    "properties": { "proc_id": { "type": "string" }, "input": { "type": "string" } },
                    "required": ["proc_id", "input"]
                })),
                tool_def("stop_process", "Terminate a background process and its child process tree.", json!({
                    "type": "object",
                    "properties": { "proc_id": { "type": "string" } },
                    "required": ["proc_id"]
                })),
                tool_def("browser_navigate", "Open a URL in the interactive Testing Browser (CDP live screenshot + HTTP/DOM).", json!({
                    "type": "object",
                    "properties": { "url": { "type": "string" }, "visual": { "type": "boolean" } },
                    "required": ["url"]
                })),
                tool_def("browser_click", "Click a CSS selector or (x,y) coordinate in the live CDP browser.", json!({
                    "type": "object",
                    "properties": { "selector": { "type": "string" }, "x": { "type": "number" }, "y": { "type": "number" } }
                })),
                tool_def("browser_type", "Type text into a CSS selector or focused element in the live CDP browser.", json!({
                    "type": "object",
                    "properties": { "selector": { "type": "string" }, "text": { "type": "string" }, "submit": { "type": "boolean" } },
                    "required": ["text"]
                })),
                tool_def("browser_eval_js", "Execute JavaScript in the live CDP browser page and return its value.", json!({
                    "type": "object",
                    "properties": { "script": { "type": "string" } },
                    "required": ["script"]
                })),
                tool_def("browser_http_request", "Send an HTTP API request (GET/POST/PUT/PATCH/DELETE) via Browser Network DevTools.", json!({
                    "type": "object",
                    "properties": { "method": { "type": "string" }, "url": { "type": "string" }, "headers": { "type": "object" }, "body": { "type": "string" } },
                    "required": ["method", "url"]
                })),
                tool_def("mouse_move", "Move the macOS cursor to logical screen coordinates (x, y).", json!({
                    "type": "object",
                    "properties": { "x": { "type": "number" }, "y": { "type": "number" } },
                    "required": ["x", "y"]
                })),
                tool_def("mouse_click", "Click the mouse at logical screen coordinates (x, y) using native CGEvent.", json!({
                    "type": "object",
                    "properties": { "x": { "type": "number" }, "y": { "type": "number" }, "button": { "type": "string", "enum": ["left", "right", "middle"] }, "clicks": { "type": "integer" } },
                    "required": ["x", "y"]
                })),
                tool_def("mouse_drag", "Drag mouse from (from_x, from_y) to (to_x, to_y).", json!({
                    "type": "object",
                    "properties": { "from_x": { "type": "number" }, "from_y": { "type": "number" }, "to_x": { "type": "number" }, "to_y": { "type": "number" } },
                    "required": ["from_x", "from_y", "to_x", "to_y"]
                })),
                tool_def("mouse_scroll", "Scroll mouse wheel at optional (x, y) by (dx, dy) lines.", json!({
                    "type": "object",
                    "properties": { "x": { "type": "number" }, "y": { "type": "number" }, "dx": { "type": "integer" }, "dy": { "type": "integer" } }
                })),
                tool_def("keyboard_type", "Type Unicode text (supports Cyrillic/English) into the focused macOS app.", json!({
                    "type": "object",
                    "properties": { "text": { "type": "string" } },
                    "required": ["text"]
                })),
                tool_def("keyboard_shortcut", "Press a key combo like [\"cmd\", \"c\"], [\"cmd\", \"shift\", \"p\"], or [\"enter\"].", json!({
                    "type": "object",
                    "properties": { "keys": { "type": "array", "items": { "type": "string" } } },
                    "required": ["keys"]
                })),
                tool_def("play_audio", "Play a local audio file (.wav, .mp3, .m4a, .aiff).", json!({
                    "type": "object",
                    "properties": { "path": { "type": "string" }, "volume": { "type": "number" } },
                    "required": ["path"]
                })),
                tool_def("play_tone", "Synthesize and play a pure-Rust audio tone (sine/square/triangle).", json!({
                    "type": "object",
                    "properties": { "freq_hz": { "type": "number" }, "duration_ms": { "type": "integer" }, "waveform": { "type": "string", "enum": ["sine", "square", "triangle"] }, "volume": { "type": "number" } }
                })),
                tool_def("speak_text", "Speak text aloud via local macOS TTS (`say`).", json!({
                    "type": "object",
                    "properties": { "text": { "type": "string" }, "voice": { "type": "string" }, "rate_wpm": { "type": "integer" } },
                    "required": ["text"]
                })),
                tool_def("open_app", "Launch or focus any desktop application, optionally opening a file or URL.", json!({
                    "type": "object",
                    "properties": { "app": { "type": "string" }, "target": { "type": "string" } },
                    "required": ["app"]
                })),
                tool_def("clipboard_write", "Write text to the system clipboard.", json!({
                    "type": "object",
                    "properties": { "text": { "type": "string" } },
                    "required": ["text"]
                })),
                tool_def("apple_script", "Run macOS AppleScript via osascript to automate desktop apps.", json!({
                    "type": "object",
                    "properties": { "script": { "type": "string" } },
                    "required": ["script"]
                })),
                tool_def("mcp_call", "Call a tool exposed by a configured stdio MCP server.", json!({
                    "type": "object",
                    "properties": { "server": { "type": "string" }, "tool": { "type": "string" }, "arguments": { "type": "object" } },
                    "required": ["server", "tool"]
                })),
                tool_def("mobile_boot", "Boot an iOS Simulator (UDID) or Android AVD emulator.", json!({
                    "type": "object",
                    "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" }, "cold_boot": { "type": "boolean" } }
                })),
                tool_def("mobile_shutdown", "Shut down a running iOS Simulator or Android Emulator.", json!({
                    "type": "object",
                    "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" } }
                })),
                tool_def("mobile_install_and_launch", "Install `.app`/`.apk` and/or launch a mobile app by bundle_id/package name.", json!({
                    "type": "object",
                    "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" }, "app_path": { "type": "string" }, "bundle_id": { "type": "string" } }
                })),
                tool_def("mobile_tap", "Tap coordinates (x, y) on an iOS Simulator or Android Emulator/Device.", json!({
                    "type": "object",
                    "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" }, "x": { "type": "integer" }, "y": { "type": "integer" } },
                    "required": ["x", "y"]
                })),
                tool_def("mobile_swipe", "Swipe from (x1, y1) to (x2, y2) on an iOS Simulator or Android device.", json!({
                    "type": "object",
                    "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" }, "x1": { "type": "integer" }, "y1": { "type": "integer" }, "x2": { "type": "integer" }, "y2": { "type": "integer" }, "duration_ms": { "type": "integer" } },
                    "required": ["x1", "y1", "x2", "y2"]
                })),
                tool_def("mobile_type", "Type text into the focused field on iOS Simulator or Android Emulator.", json!({
                    "type": "object",
                    "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" }, "text": { "type": "string" } },
                    "required": ["text"]
                })),
                tool_def("mobile_key", "Send a mobile hardware/system key (`home`, `back`, `enter`, `rotate`, `shake`, `recent`).", json!({
                    "type": "object",
                    "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" }, "key": { "type": "string" } },
                    "required": ["key"]
                })),
                tool_def("mobile_open_deeplink", "Open a URL or app deep link on the iOS Simulator or Android Emulator.", json!({
                    "type": "object",
                    "properties": { "platform": { "type": "string", "enum": ["ios", "android"] }, "device_id": { "type": "string" }, "url": { "type": "string" } },
                    "required": ["url"]
                })),
            ]);

            if allow_spawn {
                defs.push(tool_def("spawn_agent", "Spawn a parallel specialized worker agent inside this chat.", json!({
                    "type": "object",
                    "properties": {
                        "role": { "type": "string" },
                        "prompt": { "type": "string" },
                        "thinking_mode": { "type": "string", "enum": ["off", "low", "medium", "high", "xhigh"] }
                    },
                    "required": ["role", "prompt"]
                })));
            }
        }
        defs
    }
}

fn tool_def(name: &str, description: &str, parameters: Value) -> Value {
    json!({
        "type": "function",
        "function": { "name": name, "description": description, "parameters": parameters }
    })
}
