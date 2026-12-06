//! Model Context Protocol (MCP) stdio JSON-RPC 2.0 client.
//! Discovers MCP servers from `.colibri/mcp.json`, `.claude/mcp.json`, and `~/.claude/mcp.json`,
//! lists their tools, and executes `tools/call` on demand.

use crate::terminal::runner::enriched_path;
use colibri_ide_core::LogStore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    pub source_file: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolDescriptor {
    pub server: String,
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Clone)]
pub struct McpClientManager {
    logs: LogStore,
}

impl McpClientManager {
    pub fn new(logs: LogStore) -> Self {
        Self { logs }
    }

    /// Discovers configured MCP servers from workspace & global `.colibri/mcp.json` / `.claude/mcp.json`.
    pub fn discover_configs(&self, workspace: &Path) -> Vec<McpServerConfig> {
        let mut candidates = vec![
            workspace.join(".colibri").join("mcp.json"),
            workspace.join(".claude").join("mcp.json"),
            workspace.join(".mcp.json"),
        ];
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join(".colibri").join("mcp.json"));
            candidates.push(home.join(".claude").join("mcp.json"));
        }

        let mut found = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for path in candidates {
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let Some(servers) = val.get("mcpServers").and_then(|v| v.as_object()) else {
                continue;
            };
            for (name, cfg) in servers {
                if !seen.insert(name.clone()) {
                    continue;
                }
                let Some(command) = cfg.get("command").and_then(|v| v.as_str()) else {
                    continue;
                };
                let args = cfg
                    .get("args")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                let env = cfg
                    .get("env")
                    .and_then(|v| v.as_object())
                    .map(|m| {
                        m.iter()
                            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                            .collect()
                    })
                    .unwrap_or_default();
                found.push(McpServerConfig {
                    name: name.clone(),
                    command: command.to_string(),
                    args,
                    env,
                    source_file: path.clone(),
                });
            }
        }
        found
    }

    /// Queries an MCP stdio server for its available tools via `initialize` + `tools/list`.
    pub async fn list_tools(&self, server: &McpServerConfig) -> Result<Vec<McpToolDescriptor>, String> {
        let res = self.stdio_rpc(server, "tools/list", json!({})).await?;
        let tools = res
            .get("tools")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(tools
            .into_iter()
            .filter_map(|t| {
                Some(McpToolDescriptor {
                    server: server.name.clone(),
                    name: t.get("name")?.as_str()?.to_string(),
                    description: t
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    input_schema: t.get("inputSchema").cloned().unwrap_or_else(|| json!({})),
                })
            })
            .collect())
    }

    /// Invokes a tool on an MCP stdio server via `tools/call`.
    pub async fn call_tool(
        &self,
        server: &McpServerConfig,
        tool_name: &str,
        arguments: Value,
    ) -> Result<String, String> {
        self.logs.info("mcp", format!("Calling MCP {}::{tool_name}", server.name));
        let res = self
            .stdio_rpc(server, "tools/call", json!({ "name": tool_name, "arguments": arguments }))
            .await?;
        if let Some(arr) = res.get("content").and_then(|v| v.as_array()) {
            let texts: Vec<String> = arr
                .iter()
                .filter_map(|c| c.get("text").and_then(|v| v.as_str()).map(str::to_string))
                .collect();
            if !texts.is_empty() {
                return Ok(texts.join("\n"));
            }
        }
        Ok(res.to_string())
    }

    async fn stdio_rpc(&self, server: &McpServerConfig, method: &str, params: Value) -> Result<Value, String> {
        let mut cmd = Command::new(&server.command);
        cmd.args(&server.args)
            .env("PATH", enriched_path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for (k, v) in &server.env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed starting MCP server `{}`: {e}", server.name))?;

        let mut stdin = child.stdin.take().ok_or("MCP stdin missing")?;
        let stdout = child.stdout.take().ok_or("MCP stdout missing")?;
        let mut lines = BufReader::new(stdout).lines();

        let init = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "colibri-agents", "version": "0.3.0" }
            }
        });
        let init_notif = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let req = json!({ "jsonrpc": "2.0", "id": 2, "method": method, "params": params });

        let wire = format!("{init}\n{init_notif}\n{req}\n");
        stdin
            .write_all(wire.as_bytes())
            .await
            .map_err(|e| format!("MCP write failed: {e}"))?;
        let _ = stdin.flush().await;

        let fut = async {
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(val) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if val.get("id").and_then(|v| v.as_u64()) == Some(2) {
                    if let Some(err) = val.get("error") {
                        return Err(format!("MCP error: {err}"));
                    }
                    return Ok(val.get("result").cloned().unwrap_or(Value::Null));
                }
            }
            Err("MCP server exited before responding".to_string())
        };

        let result = tokio::time::timeout(Duration::from_secs(15), fut)
            .await
            .map_err(|_| format!("MCP server `{}` timed out on `{method}`", server.name))?;
        let _ = child.kill().await;
        result
    }
}
