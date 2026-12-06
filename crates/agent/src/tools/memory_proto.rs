//! Hybrid Memory, Repo Map, Background Processes, Interactive CDP Browser, LSP, and MCP tools.

use crate::tools::{ToolExecutor, ToolOutput, err_out, ok_out as ok_text};
use colibri_ide_memory::MemoryKind;
use serde_json::{Value, json};

impl ToolExecutor {
    pub(crate) async fn tool_repo_map(&self, args: &Value) -> ToolOutput {
        let max_chars = args.get("max_chars").and_then(Value::as_u64).unwrap_or(4500) as usize;
        let map = self.memory.repo_map(&self.workspace, max_chars.clamp(500, 16_000));
        ok_text(map)
    }

    pub(crate) async fn tool_code_search(&self, args: &Value) -> ToolOutput {
        let Some(query) = args.get("query").and_then(Value::as_str) else {
            return err_out("Missing required `query`");
        };
        let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(6).clamp(1, 20) as usize;
        let hits = self.memory.search_code(&self.workspace, query, limit);
        if hits.is_empty() {
            return ok_text("No hybrid code matches found.");
        }
        let mut out = format!("Hybrid BM25+Vector Code Search (`{query}` — {} hit(s)):\n", hits.len());
        for h in hits {
            out.push_str(&format!(
                "\n--- {}:L{}-{} ({}) [score {:.4}] ---\n{}\n",
                h.rel_path, h.start_line, h.end_line, h.symbol, h.score, h.snippet
            ));
        }
        ok_text(out)
    }

    pub(crate) async fn tool_memory_store(&self, args: &Value) -> ToolOutput {
        let Some(title) = args.get("title").and_then(Value::as_str) else {
            return err_out("Missing required `title`");
        };
        let Some(content) = args.get("content").and_then(Value::as_str) else {
            return err_out("Missing required `content`");
        };
        let kind = args
            .get("kind")
            .and_then(Value::as_str)
            .map(MemoryKind::from_str_loose)
            .unwrap_or(MemoryKind::Decision);
        let tags = str_array(args.get("tags"));
        let files = str_array(args.get("files"));
        match self.memory.store_memory(&self.workspace, kind, title, content, tags, files) {
            Ok(e) => ok_text(format!("Stored memory `{}` [{}]: {}", e.id, e.kind.label(), e.title)),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_remember_user_preference(&self, args: &Value) -> ToolOutput {
        let Some(title) = args.get("title").and_then(Value::as_str) else {
            return err_out("Missing required `title`");
        };
        let Some(rule) = args
            .get("rule")
            .or_else(|| args.get("content"))
            .and_then(Value::as_str)
        else {
            return err_out("Missing required `rule`");
        };
        let kind = args
            .get("kind")
            .and_then(Value::as_str)
            .map(MemoryKind::from_str_loose)
            .unwrap_or(MemoryKind::Preference);
        let tags = str_array(args.get("tags"));
        match self.memory.learn_owner_memory(kind, title, rule, tags) {
            Ok(Some(e)) => ok_text(format!(
                "Learned owner memory `{}` [{}] -> saved to SQLite & {}/MEMORY.md",
                e.id,
                e.kind.label(),
                self.memory.owner_memory_dir().display()
            )),
            Ok(None) => ok_text("Similar owner preference already recorded (deduplicated)."),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_memory_search(&self, args: &Value) -> ToolOutput {
        let query = args.get("query").and_then(Value::as_str).unwrap_or("");
        let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(8).clamp(1, 25) as usize;
        if query.trim().is_empty() {
            let all = self.memory.list_memories(Some(&self.workspace));
            if all.is_empty() {
                return ok_text("No persistent memories saved for this workspace yet.");
            }
            let out = all
                .into_iter()
                .take(limit)
                .map(|e| format!("[{}] {} (id:{}): {}", e.kind.label(), e.title, e.id, e.content))
                .collect::<Vec<_>>()
                .join("\n");
            return ok_text(out);
        }
        let hits = self.memory.search_memories(Some(&self.workspace), query, limit);
        if hits.is_empty() {
            return ok_text(format!("No memories matching `{query}`."));
        }
        let out = hits
            .into_iter()
            .map(|h| {
                format!(
                    "[{}] {} (score {:.2}, id:{}): {}",
                    h.entry.kind.label(),
                    h.entry.title,
                    h.score,
                    h.entry.id,
                    h.entry.content
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        ok_text(out)
    }

    pub(crate) async fn tool_start_process(&self, args: &Value) -> ToolOutput {
        let Some(command) = args.get("command").and_then(Value::as_str) else {
            return err_out("Missing required `command`");
        };
        let cwd = args
            .get("cwd")
            .and_then(Value::as_str)
            .map(|c| self.resolve_path(c))
            .unwrap_or_else(|| self.workspace.clone());
        let rt = tokio::runtime::Handle::current();
        match self.processes.start_process(&rt, self.chat_id.clone(), command.to_string(), cwd) {
            Ok(info) => ok_text(format!(
                "Started background process `{}` (cwd: {}): `{}`. Use `read_process_logs` / `send_process_input` / `stop_process`.",
                info.id,
                info.cwd.display(),
                info.command
            )),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_read_process_logs(&self, args: &Value) -> ToolOutput {
        let Some(proc_id) = args.get("proc_id").and_then(Value::as_str) else {
            return err_out("Missing required `proc_id`");
        };
        let tail = args.get("tail").and_then(Value::as_u64).unwrap_or(80) as usize;
        match self.processes.read_logs(proc_id, tail) {
            Ok((info, lines)) => ok_text(format!(
                "Process `{}` [running={}, exit={:?}, total_lines={}]:\n{}",
                info.id,
                info.running,
                info.exit_code,
                info.line_count,
                if lines.is_empty() { "(no output yet)".into() } else { lines.join("\n") }
            )),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_send_process_input(&self, args: &Value) -> ToolOutput {
        let Some(proc_id) = args.get("proc_id").and_then(Value::as_str) else {
            return err_out("Missing required `proc_id`");
        };
        let Some(input) = args.get("input").and_then(Value::as_str) else {
            return err_out("Missing required `input`");
        };
        match self.processes.send_input(proc_id, input.to_string()) {
            Ok(()) => ok_text(format!("Sent {} byte(s) to stdin of `{proc_id}`", input.len())),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_stop_process(&self, args: &Value) -> ToolOutput {
        let Some(proc_id) = args.get("proc_id").and_then(Value::as_str) else {
            return err_out("Missing required `proc_id`");
        };
        match self.processes.stop_process(proc_id) {
            Ok(msg) => ok_text(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_browser_click(&self, args: &Value) -> ToolOutput {
        let sel = args.get("selector").and_then(Value::as_str);
        let x = args.get("x").and_then(Value::as_f64);
        let y = args.get("y").and_then(Value::as_f64);
        match self.browser.cdp().click(sel, x, y).await {
            Ok(msg) => ok_text(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_browser_type(&self, args: &Value) -> ToolOutput {
        let sel = args.get("selector").and_then(Value::as_str);
        let Some(text) = args.get("text").and_then(Value::as_str) else {
            return err_out("Missing required `text`");
        };
        let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(false);
        match self.browser.cdp().type_text(sel, text, submit).await {
            Ok(msg) => ok_text(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_browser_eval_js(&self, args: &Value) -> ToolOutput {
        let Some(expr) = args.get("script").and_then(Value::as_str) else {
            return err_out("Missing required `script`");
        };
        match self.browser.cdp().eval_js(expr).await {
            Ok(res) => ok_text(res),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_browser_console_logs(&self) -> ToolOutput {
        let logs = self.browser.cdp().console_logs();
        if logs.is_empty() {
            ok_text("No CDP browser console logs captured yet.")
        } else {
            ok_text(logs.join("\n"))
        }
    }

    pub(crate) async fn tool_browser_a11y_snapshot(&self, args: &Value) -> ToolOutput {
        if let Some(url) = args.get("url").and_then(Value::as_str).filter(|s| !s.is_empty())
            && let Err(e) = self.browser.cdp().navigate(url).await
        {
            return err_out(e);
        }
        match self.browser.cdp().a11y_dom_snapshot().await {
            Ok(snap) => ok_text(snap),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_lsp_diagnostics(&self, args: &Value) -> ToolOutput {
        let target = args.get("path").and_then(Value::as_str).map(|p| self.resolve_path(p));
        match self.lsp.diagnostics(&self.workspace, target.as_deref()).await {
            Ok(diags) if diags.is_empty() => ok_text("LSP/Compiler Diagnostics: 0 errors, 0 warnings."),
            Ok(diags) => {
                let body = diags
                    .iter()
                    .map(|d| format!("[{}] {}:{}:{} — {}", d.severity, d.file, d.line, d.column, d.message))
                    .collect::<Vec<_>>()
                    .join("\n");
                ok_text(format!("Diagnostics ({} item(s)):\n{body}", diags.len()))
            }
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mcp_list_tools(&self) -> ToolOutput {
        let servers = self.mcp.discover_configs(&self.workspace);
        if servers.is_empty() {
            return ok_text("No MCP servers configured. Add `.colibri/mcp.json` or `.claude/mcp.json`.");
        }
        let mut out = format!("Configured MCP servers ({}):\n", servers.len());
        for s in &servers {
            match self.mcp.list_tools(s).await {
                Ok(tools) => {
                    out.push_str(&format!("\n## {} ({} tools)\n", s.name, tools.len()));
                    for t in tools {
                        out.push_str(&format!("- `{}`: {}\n", t.name, t.description));
                    }
                }
                Err(e) => out.push_str(&format!("\n## {} (error: {e})\n", s.name)),
            }
        }
        ok_text(out)
    }

    pub(crate) async fn tool_mcp_call(&self, args: &Value) -> ToolOutput {
        let Some(server_name) = args.get("server").and_then(Value::as_str) else {
            return err_out("Missing required `server`");
        };
        let Some(tool_name) = args.get("tool").and_then(Value::as_str) else {
            return err_out("Missing required `tool`");
        };
        let tool_args = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
        let servers = self.mcp.discover_configs(&self.workspace);
        let Some(srv) = servers.into_iter().find(|s| s.name == server_name) else {
            return err_out(format!("MCP server `{server_name}` not found in mcp.json"));
        };
        match self.mcp.call_tool(&srv, tool_name, tool_args).await {
            Ok(res) => ok_text(res),
            Err(e) => err_out(e),
        }
    }
}

fn str_array(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}
