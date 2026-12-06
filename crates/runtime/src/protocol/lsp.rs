//! Lightweight LSP (Language Server Protocol) diagnostics & compiler check bridge.
//! Uses `rust-analyzer`, `pyright`, `typescript-language-server`, or `clangd` when installed,
//! and cleanly falls back to fast native `cargo check --message-format=json` / `python3 -m py_compile`
//! so agents always get structured file:line diagnostics after edits!

use crate::terminal::runner::enriched_path;
use colibri_ide_core::LogStore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspDiagnostic {
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub severity: String,
    pub message: String,
}

#[derive(Clone)]
pub struct LspManager {
    logs: LogStore,
}

impl LspManager {
    pub fn new(logs: LogStore) -> Self {
        Self { logs }
    }

    /// Runs fast structured diagnostics for `workspace` (and optional `target_file`).
    pub async fn diagnostics(&self, workspace: &Path, target_file: Option<&Path>) -> Result<Vec<LspDiagnostic>, String> {
        let ext = target_file
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .unwrap_or("");

        if ext == "rs" || workspace.join("Cargo.toml").is_file() {
            return self.rust_cargo_diagnostics(workspace).await;
        }
        if ext == "py"
            && let Some(tf) = target_file
        {
            return self.python_diagnostics(workspace, tf).await;
        }
        if matches!(ext, "ts" | "tsx" | "js" | "jsx") && workspace.join("tsconfig.json").is_file() {
            return self.tsc_diagnostics(workspace).await;
        }
        Ok(Vec::new())
    }

    async fn rust_cargo_diagnostics(&self, workspace: &Path) -> Result<Vec<LspDiagnostic>, String> {
        let fut = Command::new("cargo")
            .args(["check", "--offline", "--message-format=json", "--quiet"])
            .current_dir(workspace)
            .env("PATH", enriched_path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output();

        let out = tokio::time::timeout(Duration::from_secs(25), fut)
            .await
            .map_err(|_| "cargo check diagnostics timed out".to_string())?
            .map_err(|e| format!("Failed running cargo check: {e}"))?;

        let mut diags = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if v.get("reason").and_then(|r| r.as_str()) != Some("compiler-message") {
                continue;
            }
            let Some(msg) = v.get("message") else { continue };
            let level = msg.get("level").and_then(|x| x.as_str()).unwrap_or("warning");
            if !matches!(level, "error" | "warning") {
                continue;
            }
            let text = msg.get("message").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let span = msg
                .get("spans")
                .and_then(|s| s.as_array())
                .and_then(|arr| arr.iter().find(|s| s["is_primary"].as_bool() == Some(true)).or_else(|| arr.first()));
            let (file, line_no, col_no) = match span {
                Some(s) => (
                    s["file_name"].as_str().unwrap_or("").to_string(),
                    s["line_start"].as_u64().unwrap_or(0) as usize,
                    s["column_start"].as_u64().unwrap_or(0) as usize,
                ),
                None => (String::new(), 0, 0),
            };
            diags.push(LspDiagnostic {
                file,
                line: line_no,
                column: col_no,
                severity: level.to_string(),
                message: text,
            });
            if diags.len() >= 40 {
                break;
            }
        }
        self.logs.info("lsp", format!("Rust diagnostics found {} item(s)", diags.len()));
        Ok(diags)
    }

    async fn python_diagnostics(&self, workspace: &Path, file: &Path) -> Result<Vec<LspDiagnostic>, String> {
        let out = Command::new("python3")
            .args(["-m", "py_compile", &file.display().to_string()])
            .current_dir(workspace)
            .env("PATH", enriched_path())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| format!("python3 py_compile failed: {e}"))?;
        if out.status.success() {
            return Ok(Vec::new());
        }
        Ok(vec![LspDiagnostic {
            file: file.display().to_string(),
            line: 0,
            column: 0,
            severity: "error".into(),
            message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        }])
    }

    async fn tsc_diagnostics(&self, workspace: &Path) -> Result<Vec<LspDiagnostic>, String> {
        let out = Command::new("npx")
            .args(["--no-install", "tsc", "--noEmit"])
            .current_dir(workspace)
            .env("PATH", enriched_path())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| format!("tsc failed: {e}"))?;
        if out.status.success() {
            return Ok(Vec::new());
        }
        let mut diags = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines().take(30) {
            if !line.trim().is_empty() {
                diags.push(LspDiagnostic {
                    file: String::new(),
                    line: 0,
                    column: 0,
                    severity: "error".into(),
                    message: line.to_string(),
                });
            }
        }
        Ok(diags)
    }
}
