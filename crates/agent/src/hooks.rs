//! Granular permission rules (`Allow` / `Ask` / `Deny`) and lifecycle hooks
//! (`PreToolUse`, `PostToolUse`, `OnFinish`) loaded from `.colibri/hooks.json`.

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionDecision {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookRule {
    /// Event name: `PreToolUse`, `PostToolUse`, or `OnFinish`.
    pub event: String,
    /// Optional tool name matcher (e.g., `edit_file`, `run_command`, `*`).
    #[serde(default)]
    pub tool_matcher: String,
    /// Shell command to execute when matched.
    pub command: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SecurityAndHooksConfig {
    #[serde(default)]
    pub deny_command_patterns: Vec<String>,
    #[serde(default)]
    pub ask_command_patterns: Vec<String>,
    #[serde(default)]
    pub allow_command_patterns: Vec<String>,
    #[serde(default)]
    pub hooks: Vec<HookRule>,
}

impl SecurityAndHooksConfig {
    pub fn load_for_workspace(workspace: &Path) -> Self {
        let mut cfg = Self::with_safe_defaults();
        for rel in [".colibri/hooks.json", ".claude/hooks.json"] {
            if let Ok(raw) = std::fs::read_to_string(workspace.join(rel))
                && let Ok(user) = serde_json::from_str::<SecurityAndHooksConfig>(&raw)
            {
                cfg.deny_command_patterns.extend(user.deny_command_patterns);
                cfg.ask_command_patterns.extend(user.ask_command_patterns);
                cfg.allow_command_patterns.extend(user.allow_command_patterns);
                cfg.hooks.extend(user.hooks);
            }
        }
        cfg
    }

    pub fn with_safe_defaults() -> Self {
        Self {
            deny_command_patterns: vec![
                "rm -rf /".into(),
                "rm -rf ~".into(),
                "rm -rf /*".into(),
                "mkfs.".into(),
                ":(){:|:&};:".into(),
                "dd if=/dev/zero".into(),
                "> /dev/sda".into(),
                "chmod -r 777 /".into(),
                "| sh".into(),
                "| bash".into(),
            ],
            ask_command_patterns: vec![
                "git push --force".into(),
                "git reset --hard".into(),
                "sudo ".into(),
                "chmod 777".into(),
                "launchctl ".into(),
                "defaults write".into(),
            ],
            allow_command_patterns: vec![
                "cargo test".into(),
                "cargo check".into(),
                "cargo clippy".into(),
                "git status".into(),
                "git diff".into(),
            ],
            hooks: Vec::new(),
        }
    }

    /// Evaluates granular command/tool rules before execution (defense-in-depth).
    pub fn evaluate_tool(&self, tool_name: &str, args_json: &str) -> PermissionDecision {
        // Collapse repeated whitespace so `rm  -rf   /` cannot bypass pattern matching
        let normalized: String = args_json
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();

        if matches!(tool_name, "write_file" | "edit_file" | "multi_edit") {
            for sensitive in ["/.ssh/", "/.aws/", "/.gnupg/", "/.kube/", "/etc/", "/system/", "~/.ssh/"] {
                if normalized.contains(sensitive) {
                    return PermissionDecision::Deny;
                }
            }
        }

        if tool_name == "run_command" || tool_name == "start_process" {
            for pat in &self.deny_command_patterns {
                if !pat.is_empty() && normalized.contains(&pat.to_lowercase()) {
                    return PermissionDecision::Deny;
                }
            }
            for pat in &self.ask_command_patterns {
                if !pat.is_empty() && normalized.contains(&pat.to_lowercase()) {
                    return PermissionDecision::Ask;
                }
            }
            for pat in &self.allow_command_patterns {
                if !pat.is_empty() && normalized.contains(&pat.to_lowercase()) {
                    return PermissionDecision::Allow;
                }
            }
        }
        PermissionDecision::Allow
    }

    /// Runs matching hooks for `event` + `tool_name` with a tight 8s timeout.
    pub async fn run_hooks(&self, event: &str, tool_name: &str, workspace: &Path) -> Vec<String> {
        let mut results = Vec::new();
        for h in &self.hooks {
            if !h.event.eq_ignore_ascii_case(event) {
                continue;
            }
            let matches_tool = h.tool_matcher.is_empty()
                || h.tool_matcher == "*"
                || h.tool_matcher.eq_ignore_ascii_case(tool_name);
            if !matches_tool {
                continue;
            }
            let fut = Command::new("/bin/zsh")
                .args(["-f", "-c", &h.command])
                .current_dir(workspace)
                .env("COLIBRI_HOOK_EVENT", event)
                .env("COLIBRI_HOOK_TOOL", tool_name)
                .kill_on_drop(true)
                .output();
            if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(8), fut).await {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    results.push(format!("[hook:{event}] {text}"));
                }
            }
        }
        results
    }
}
