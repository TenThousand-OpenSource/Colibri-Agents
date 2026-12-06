use crate::tools::{SpawnAgentRequest, ToolExecutor, ToolOutput, err_out, ok_out};
use colibri_ide_core::truncate_str;
use colibri_ide_runtime::terminal::{enriched_path, probe_toolchains, scan_listening_ports};
use serde_json::Value;

impl ToolExecutor {
    pub(crate) async fn tool_run_command(&self, args: &Value) -> ToolOutput {
        let Some(command) = args.get("command").and_then(Value::as_str) else {
            return err_out("Missing required parameter `command`");
        };
        let cwd = args
            .get("cwd")
            .and_then(Value::as_str)
            .map(|p| self.resolve_path(p))
            .unwrap_or_else(|| self.workspace.clone());
        let timeout_secs = args.get("timeout_secs").and_then(Value::as_u64).unwrap_or(60).clamp(3, 600);

        let feed_tab = self.terminal.agent_feed_tab_id();
        let res = self
            .terminal
            .execute_streaming_for_chat(
                &feed_tab,
                self.chat_id.as_deref(),
                command,
                &cwd,
                timeout_secs,
            )
            .await;

        if res.timed_out {
            return err_out(format!(
                "Command timed out after {timeout_secs}s\n{}{}",
                res.stdout,
                if res.stderr.is_empty() { String::new() } else { format!("\n--- stderr ---\n{}", res.stderr) }
            ));
        }

        let mut out = format!("$ {command}\n(exit code: {}, {}ms)\n", res.exit_code, res.duration_ms);
        if !res.stdout.trim().is_empty() {
            out.push_str(&res.stdout);
            if !out.ends_with('\n') {
                out.push('\n');
            }
        }
        if !res.stderr.trim().is_empty() {
            out.push_str("--- stderr ---\n");
            out.push_str(&res.stderr);
        }

        ToolOutput {
            ok: res.ok,
            output: truncate_str(&out, 24_000),
            diff: None,
            touched_file: None,
            spawn_request: None,
        }
    }

    pub(crate) async fn tool_browser_navigate(&self, args: &Value) -> ToolOutput {
        let Some(url) = args.get("url").and_then(Value::as_str) else {
            return err_out("Missing required parameter `url`");
        };
        let visual = args.get("visual").and_then(Value::as_bool).unwrap_or(true);
        match self.browser.navigate(url, visual, true).await {
            Ok(page) => {
                let mut out = format!(
                    "URL: {}\nStatus: HTTP {} ({}ms)\nTitle: {}\nContent-Type: {}\nLinks: {}\n",
                    page.final_url, page.status, page.latency_ms, page.title, page.content_type, page.links.len()
                );
                if let Some(ref shot) = page.screenshot {
                    out.push_str(&format!("Visual Screenshot: {}x{} at {}\n", shot.width, shot.height, shot.saved_path.display()));
                }
                if !page.console_notes.is_empty() {
                    out.push_str(&format!("Console Notes: {}\n", page.console_notes.join(" | ")));
                }
                out.push_str("\n--- Page Content ---\n");
                out.push_str(&truncate_str(&page.readable_text, 12_000));
                ToolOutput {
                    ok: page.status < 500,
                    output: out,
                    diff: None,
                    touched_file: page.screenshot.map(|s| s.saved_path),
                    spawn_request: None,
                }
            }
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_browser_http_request(&self, args: &Value) -> ToolOutput {
        let method = args.get("method").and_then(Value::as_str).unwrap_or("GET");
        let Some(url) = args.get("url").and_then(Value::as_str) else {
            return err_out("Missing required parameter `url`");
        };
        let headers = args.get("headers").and_then(Value::as_object);
        let body = args.get("body").and_then(Value::as_str);

        match self.browser.api_request(method, url, headers, body).await {
            Ok(e) => ToolOutput {
                ok: e.status < 500,
                output: format!("{} {} -> HTTP {} ({}ms, {}B, {})\n\n{}", e.method, e.url, e.status, e.latency_ms, e.size_bytes, e.content_type, e.body_preview),
                diff: None,
                touched_file: None,
                spawn_request: None,
            },
            Err(e) => err_out(e),
        }
    }

    pub(crate) fn tool_browser_inspect(&self, args: &Value) -> ToolOutput {
        let mode = args.get("mode").and_then(Value::as_str).unwrap_or("text");
        if mode == "network" {
            let lines: Vec<String> = self
                .browser
                .network_log()
                .iter()
                .rev()
                .take(30)
                .map(|e| format!("[{}] {} {} -> {} ({}ms, {}B)", e.timestamp.format("%H:%M:%S"), e.method, e.url, e.status, e.latency_ms, e.size_bytes))
                .collect();
            return ok_out(if lines.is_empty() { "Network log is empty.".to_string() } else { lines.join("\n") });
        }
        let Some(page) = self.browser.current_page() else {
            return err_out("No page loaded in Testing Browser. Call `browser_navigate` first.");
        };
        let out = match mode {
            "links" => page.links.iter().map(|l| format!("- [{}]({})", l.text, l.href)).collect::<Vec<_>>().join("\n"),
            "headers" => page.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n"),
            "source" => truncate_str(&page.raw_body, 18_000),
            _ => truncate_str(&page.readable_text, 18_000),
        };
        ok_out(if out.is_empty() { "(empty)".to_string() } else { out })
    }

    pub(crate) async fn tool_web_search(&self, args: &Value) -> ToolOutput {
        let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim();
        let max_results = args.get("max_results").and_then(Value::as_u64).unwrap_or(6) as usize;
        match self.browser.web_search(query, max_results).await {
            Ok(results) if results.is_empty() => ok_out(format!("No web search results found for `{query}`.")),
            Ok(results) => {
                let mut out = format!("Web search results for `{query}` ({}):\n\n", results.len());
                for (i, (title, url, snippet)) in results.into_iter().enumerate() {
                    out.push_str(&format!("{}. **{}**\n   URL: {}\n", i + 1, title, url));
                    if !snippet.is_empty() {
                        out.push_str(&format!("   {}\n", snippet));
                    }
                    out.push('\n');
                }
                ok_out(out)
            }
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_debug_inspect(&self, args: &Value) -> ToolOutput {
        match args.get("mode").and_then(Value::as_str).unwrap_or("ports") {
            "ports" => {
                let ports = scan_listening_ports().await;
                ok_out(if ports.is_empty() {
                    "No listening TCP ports found.".to_string()
                } else {
                    ports.iter().map(|p| format!(":{}  PID={}  {}  ({})", p.port, p.pid, p.command, p.address)).collect::<Vec<_>>().join("\n")
                })
            }
            "toolchains" => {
                let tcs = probe_toolchains().await;
                ok_out(tcs.iter().map(|t| format!("{:<10} {:<10} {} ({})", t.name, if t.available { "OK" } else { "MISSING" }, t.version, t.path)).collect::<Vec<_>>().join("\n"))
            }
            "git" => {
                let feed = self.terminal.agent_feed_tab_id();
                let r = self
                    .terminal
                    .execute_streaming_for_chat(
                        &feed,
                        self.chat_id.as_deref(),
                        "git status -sb && echo '--- branches ---' && git branch -a | head -n 20 && echo '--- log ---' && git log --oneline -8",
                        &self.workspace,
                        20,
                    )
                    .await;
                ToolOutput { ok: r.ok, output: format!("{}{}", r.stdout, r.stderr), diff: None, touched_file: None, spawn_request: None }
            }
            "env" => {
                let mut pairs: Vec<String> = std::env::vars()
                    .filter(|(k, _)| {
                        let u = k.to_uppercase();
                        !u.contains("TOKEN") && !u.contains("SECRET") && !u.contains("KEY")
                    })
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect();
                pairs.sort();
                ok_out(format!("ENRICHED_PATH={}\n\n{}", enriched_path(), truncate_str(&pairs.join("\n"), 8000)))
            }
            other => err_out(format!("Unknown debug_inspect mode `{other}`")),
        }
    }

    pub(crate) fn tool_load_skill(&self, args: &Value) -> ToolOutput {
        let Some(name) = args.get("name").and_then(Value::as_str) else {
            return err_out("Missing required parameter `name`");
        };
        let target = name.trim().trim_start_matches('/').to_lowercase();
        let skills = self.skills.lock().unwrap();
        if let Some(s) = skills.iter().find(|s| s.name.to_lowercase() == target) {
            let mut out = format!("# Skill: /{} ({})\nDescription: {}\n", s.name, s.scope.label(), s.description);
            if let Some(ref p) = s.path {
                out.push_str(&format!("Path: {}\n", p.display()));
            }
            if !s.allowed_tools.is_empty() {
                out.push_str(&format!("Allowed Tools: {}\n", s.allowed_tools.join(", ")));
            }
            out.push_str("\n---\n");
            out.push_str(&s.body);
            ToolOutput { ok: true, output: out, diff: None, touched_file: s.path.clone(), spawn_request: None }
        } else {
            let avail: Vec<String> = skills.iter().map(|s| s.name.clone()).collect();
            err_out(format!("Skill `{name}` not found. Available: {}", avail.join(", ")))
        }
    }

    pub(crate) fn tool_spawn_agent(&self, args: &Value) -> ToolOutput {
        let role = args.get("role").and_then(Value::as_str).unwrap_or("Worker Agent").to_string();
        let prompt = args.get("prompt").and_then(Value::as_str).unwrap_or("").to_string();
        if prompt.trim().is_empty() {
            return err_out("spawn_agent requires non-empty `prompt`");
        }
        let thinking_mode = args.get("thinking_mode").and_then(Value::as_str).map(str::to_string);
        ToolOutput {
            ok: true,
            output: format!("Queued autonomous worker agent `{role}`"),
            diff: None,
            touched_file: None,
            spawn_request: Some(SpawnAgentRequest { role, prompt, thinking_mode }),
        }
    }
}
