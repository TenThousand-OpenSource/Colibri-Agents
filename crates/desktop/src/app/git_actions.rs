//! Git repository inspection, staging/committing, AI commit message generation, and quick commands.

use super::{AsyncSharedState, ColibriAgentApp};
use crate::views::git::{GitAction, parse_git_status_porcelain};
use colibri_ide_agent::ToolExecutor;
use colibri_ide_core::ThinkingMode;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

impl ColibriAgentApp {
    pub fn refresh_git_status(&self) {
        let Some(ws) = self.workspace.clone() else {
            self.shared.lock().unwrap().git = Default::default();
            return;
        };
        let shared = self.shared.clone();
        self.rt.spawn(refresh_git_status_async(ws, shared));
    }

    pub fn handle_git_action(&mut self, act: GitAction) {
        let Some(ws) = self.workspace.clone() else { return };
        let shared = self.shared.clone();
        match act {
            GitAction::Refresh => self.refresh_git_status(),
            GitAction::SelectFile(path) => {
                shared.lock().unwrap().git.selected_file = Some(path.clone());
                self.rt.spawn(async move {
                    let out = tokio::time::timeout(
                        Duration::from_secs(4),
                        tokio::process::Command::new("git")
                            .args(["diff", "HEAD", "--", &path])
                            .current_dir(&ws)
                            .kill_on_drop(true)
                            .output(),
                    )
                    .await;
                    let diff = match out {
                        Ok(Ok(o)) => String::from_utf8_lossy(&o.stdout).to_string(),
                        _ => String::new(),
                    };
                    shared.lock().unwrap().git.selected_diff = diff;
                });
            }
            GitAction::StageFile(p) => {
                let logs = self.logs.clone();
                let ws_c = ws.clone();
                self.rt.spawn(async move {
                    let _ = tokio::process::Command::new("git")
                        .args(["add", "--", &p])
                        .current_dir(&ws_c)
                        .kill_on_drop(true)
                        .status()
                        .await;
                    logs.info("git", format!("Staged {p}"));
                    refresh_git_status_async(ws_c, shared).await;
                });
            }
            GitAction::UnstageFile(p) => {
                let logs = self.logs.clone();
                let ws_c = ws.clone();
                self.rt.spawn(async move {
                    let _ = tokio::process::Command::new("git")
                        .args(["reset", "HEAD", "--", &p])
                        .current_dir(&ws_c)
                        .kill_on_drop(true)
                        .status()
                        .await;
                    logs.info("git", format!("Unstaged {p}"));
                    refresh_git_status_async(ws_c, shared).await;
                });
            }
            GitAction::StageAll => {
                let ws_c = ws.clone();
                self.rt.spawn(async move {
                    let _ = tokio::process::Command::new("git")
                        .args(["add", "-A"])
                        .current_dir(&ws_c)
                        .kill_on_drop(true)
                        .status()
                        .await;
                    refresh_git_status_async(ws_c, shared).await;
                });
            }
            GitAction::DiscardFile(p) => {
                let logs = self.logs.clone();
                let ws_c = ws.clone();
                self.rt.spawn(async move {
                    let _ = tokio::process::Command::new("git")
                        .args(["checkout", "--", &p])
                        .current_dir(&ws_c)
                        .kill_on_drop(true)
                        .status()
                        .await;
                    logs.warn("git", format!("Discarded changes in {p}"));
                    refresh_git_status_async(ws_c, shared).await;
                });
            }
            GitAction::Commit(msg) => {
                let logs = self.logs.clone();
                let ws_c = ws.clone();
                self.git_commit_draft.clear();
                self.rt.spawn(async move {
                    let staged = tokio::process::Command::new("git")
                        .args(["diff", "--cached", "--quiet"])
                        .current_dir(&ws_c)
                        .kill_on_drop(true)
                        .status()
                        .await;
                    if staged.is_ok_and(|s| s.success()) {
                        let _ = tokio::process::Command::new("git")
                            .args(["add", "-A"])
                            .current_dir(&ws_c)
                            .kill_on_drop(true)
                            .status()
                            .await;
                    }
                    let out = tokio::process::Command::new("git")
                        .args(["commit", "-m", &msg])
                        .current_dir(&ws_c)
                        .kill_on_drop(true)
                        .output()
                        .await;
                    let status_txt = match out {
                        Ok(o) if o.status.success() => {
                            logs.info("git", format!("Committed: {msg}"));
                            "Committed ✓".to_string()
                        }
                        Ok(o) => format!("Commit failed: {}", String::from_utf8_lossy(&o.stderr).trim()),
                        Err(e) => format!("Commit error: {e}"),
                    };
                    shared.lock().unwrap().git.status_msg = status_txt;
                    refresh_git_status_async(ws_c, shared).await;
                });
            }
            GitAction::GenerateAiCommitMsg => {
                let client = self.client.clone();
                let provider = self.gateway.active_provider;
                let prof = self.gateway.active_profile();
                let base_url = prof.base_url;
                let api_key = self.gateway.effective_api_key();
                let model_id = shared.lock().unwrap().selected_model_id.clone();
                shared.lock().unwrap().git.ai_generating = true;
                self.rt.spawn(async move {
                    let diff_out = tokio::process::Command::new("git")
                        .args(["diff", "HEAD"])
                        .current_dir(&ws)
                        .kill_on_drop(true)
                        .output()
                        .await;
                    let diff_raw = diff_out
                        .map(|o| String::from_utf8_lossy(&o.stdout).chars().take(4500).collect::<String>())
                        .unwrap_or_default();
                    let msgs = vec![
                        serde_json::json!({"role": "system", "content": "Output ONLY a concise single-line Conventional Commit message (e.g. 'feat(ui): add syntax highlighting'). No quotes or markdown."}),
                        serde_json::json!({"role": "user", "content": format!("Generate a commit message for this diff:\n{diff_raw}")}),
                    ];
                    let (_tx, rx) = tokio::sync::watch::channel(false);
                    let res = client
                        .stream_chat_completion_for_provider(
                            provider,
                            &base_url,
                            &api_key,
                            &model_id,
                            &msgs,
                            None,
                            ThinkingMode::Off,
                            0.2,
                            Some(80),
                            rx,
                            |_| {},
                        )
                        .await;
                    let mut st = shared.lock().unwrap();
                    st.git.ai_generating = false;
                    match res {
                        Ok(done) => {
                            let clean = done.content.trim().trim_matches('"').trim_matches('`').to_string();
                            if !clean.is_empty() {
                                st.ai_commit_suggestion = Some(clean);
                                st.git.status_msg = "AI commit message ready ✓".into();
                            }
                        }
                        Err(e) => st.git.status_msg = format!("AI Commit error: {e}"),
                    }
                });
            }
        }
    }

    pub fn run_quick_command(&self, cmd_line: String) {
        let exec = ToolExecutor::new(
            self.workspace_or_fallback(),
            self.logs.clone(),
            self.screen.clone(),
            self.browser.clone(),
            self.terminal.clone(),
            self.skills.clone(),
            Arc::new(tokio::sync::Mutex::new(())),
        );
        let shared = self.shared.clone();
        self.rt.spawn(async move {
            let args = serde_json::json!({ "command": cmd_line }).to_string();
            let out = exec.execute("run_command", &args).await;
            shared.lock().unwrap().quick_cmd_output = out.output;
        });
    }
}

async fn refresh_git_status_async(ws: PathBuf, shared: Arc<Mutex<AsyncSharedState>>) {
    let branch_out = tokio::time::timeout(
        Duration::from_secs(4),
        tokio::process::Command::new("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(&ws)
            .kill_on_drop(true)
            .output(),
    )
    .await;
    let Ok(Ok(bo)) = branch_out else {
        shared.lock().unwrap().git.is_repo = false;
        return;
    };
    if !bo.status.success() {
        shared.lock().unwrap().git.is_repo = false;
        return;
    }
    let branch = String::from_utf8_lossy(&bo.stdout).trim().to_string();
    let status_out = tokio::time::timeout(
        Duration::from_secs(4),
        tokio::process::Command::new("git")
            .args(["status", "--porcelain=v1"])
            .current_dir(&ws)
            .kill_on_drop(true)
            .output(),
    )
    .await;
    let entries = match status_out {
        Ok(Ok(so)) if so.status.success() => {
            parse_git_status_porcelain(&String::from_utf8_lossy(&so.stdout))
        }
        _ => Vec::new(),
    };
    let mut st = shared.lock().unwrap();
    st.git.is_repo = true;
    st.git.branch = branch;
    st.git.entries = entries;
}
