pub mod diagnostics;
pub mod runner;

pub use diagnostics::{ListeningPort, ToolchainCheck, probe_toolchains, scan_listening_ports};
pub use runner::{CommandExecutionResult, build_safe_shell_command, enriched_path};

use chrono::{DateTime, Local};
use colibri_ide_core::LogStore;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermLineKind {
    Command,
    Stdout,
    Stderr,
    Meta,
}

#[derive(Debug, Clone)]
pub struct TerminalLine {
    pub timestamp: DateTime<Local>,
    pub kind: TermLineKind,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct TerminalTab {
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    pub running: bool,
    pub last_exit_code: Option<i32>,
    pub last_duration_ms: Option<u64>,
    pub lines: Vec<TerminalLine>,
    pub history: Vec<String>,
}

impl TerminalTab {
    pub fn new(title: impl Into<String>, cwd: PathBuf) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            title: title.into(),
            cwd,
            running: false,
            last_exit_code: None,
            last_duration_ms: None,
            lines: Vec::new(),
            history: Vec::new(),
        }
    }
}

type ChatCancelMap = HashMap<String, Vec<(String, watch::Sender<bool>)>>;

#[derive(Clone)]
pub struct TerminalManager {
    pub(crate) tabs: Arc<Mutex<Vec<TerminalTab>>>,
    pub(crate) cancels: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
    /// Tracks active subprocess cancel channels per chat_id so deleting a chat
    /// immediately kills every running command spawned by agents in that chat.
    pub(crate) chat_cancels: Arc<Mutex<ChatCancelMap>>,
    ports: Arc<Mutex<Vec<ListeningPort>>>,
    toolchains: Arc<Mutex<Vec<ToolchainCheck>>>,
    pub(crate) logs: LogStore,
}

impl TerminalManager {
    pub fn new(workspace: PathBuf, logs: LogStore) -> Self {
        Self {
            tabs: Arc::new(Mutex::new(vec![
                TerminalTab::new("Shell #1", workspace.clone()),
                TerminalTab::new("Agent Executions", workspace),
            ])),
            cancels: Arc::new(Mutex::new(HashMap::new())),
            chat_cancels: Arc::new(Mutex::new(HashMap::new())),
            ports: Arc::new(Mutex::new(Vec::new())),
            toolchains: Arc::new(Mutex::new(Vec::new())),
            logs,
        }
    }

    pub fn snapshot_tabs(&self) -> Vec<TerminalTab> {
        self.tabs.lock().unwrap().clone()
    }

    pub fn snapshot_ports(&self) -> Vec<ListeningPort> {
        self.ports.lock().unwrap().clone()
    }

    pub fn snapshot_toolchains(&self) -> Vec<ToolchainCheck> {
        self.toolchains.lock().unwrap().clone()
    }

    pub fn add_tab(&self, cwd: PathBuf) -> String {
        let mut tabs = self.tabs.lock().unwrap();
        let tab = TerminalTab::new(format!("Shell #{}", tabs.len()), cwd);
        let id = tab.id.clone();
        tabs.push(tab);
        id
    }

    pub fn set_default_workspace(&self, ws: &Path) {
        let mut tabs = self.tabs.lock().unwrap();
        for t in tabs.iter_mut() {
            if !t.running {
                t.cwd = ws.to_path_buf();
            }
        }
    }

    pub fn clear_tab(&self, tab_id: &str) {
        if let Some(t) = self.tabs.lock().unwrap().iter_mut().find(|t| t.id == tab_id) {
            t.lines.clear();
        }
    }

    pub fn stop_tab(&self, tab_id: &str) {
        if let Some(tx) = self.cancels.lock().unwrap().remove(tab_id) {
            let _ = tx.send(true);
        }
    }

    /// Stops and kills every running subprocess associated with `chat_id`.
    pub fn stop_chat_processes(&self, chat_id: &str) -> usize {
        let entries = self
            .chat_cancels
            .lock()
            .unwrap()
            .remove(chat_id)
            .unwrap_or_default();
        let count = entries.len();
        for (_, tx) in entries {
            let _ = tx.send(true);
        }
        if count > 0 {
            self.logs.info(
                "terminal",
                format!("Terminated {count} running subprocess(es) for deleted chat {chat_id}"),
            );
        }
        count
    }

    pub fn active_chat_process_count(&self, chat_id: &str) -> usize {
        self.chat_cancels
            .lock()
            .unwrap()
            .get(chat_id)
            .map(Vec::len)
            .unwrap_or(0)
    }

    pub fn agent_feed_tab_id(&self) -> String {
        let tabs = self.tabs.lock().unwrap();
        tabs.iter()
            .find(|t| t.title == "Agent Executions")
            .or_else(|| tabs.first())
            .map(|t| t.id.clone())
            .unwrap_or_default()
    }

    pub(crate) fn push_line(&self, tab_id: &str, kind: TermLineKind, text: impl Into<String>) {
        let mut tabs = self.tabs.lock().unwrap();
        if let Some(t) = tabs.iter_mut().find(|t| t.id == tab_id) {
            t.lines.push(TerminalLine {
                timestamp: Local::now(),
                kind,
                text: text.into(),
            });
            if t.lines.len() > 2500 {
                let drain = t.lines.len() - 2000;
                t.lines.drain(0..drain);
            }
        }
    }

    pub(crate) fn mark_finished(&self, tab_id: &str, code: i32, duration_ms: u64) {
        let mut tabs = self.tabs.lock().unwrap();
        if let Some(t) = tabs.iter_mut().find(|t| t.id == tab_id) {
            t.running = false;
            t.last_exit_code = Some(code);
            t.last_duration_ms = Some(duration_ms);
        }
    }

    pub fn run_in_tab(&self, rt: &tokio::runtime::Handle, tab_id: String, command: String) {
        let mgr = self.clone();
        rt.spawn(async move {
            let trimmed = command.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            let cwd = {
                let mut tabs = mgr.tabs.lock().unwrap();
                let Some(t) = tabs.iter_mut().find(|t| t.id == tab_id) else {
                    return;
                };
                t.history.push(trimmed.clone());
                t.cwd.clone()
            };

            if let Some(rest) = trimmed
                .strip_prefix("cd")
                .filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))
            {
                mgr.handle_cd(&tab_id, &trimmed, rest.trim(), &cwd);
                return;
            }
            let _ = mgr.execute_streaming(&tab_id, &trimmed, &cwd, 120).await;
        });
    }

    fn handle_cd(&self, tab_id: &str, raw: &str, target: &str, cwd: &Path) {
        let next_dir = if target.is_empty() || target == "~" {
            dirs::home_dir().unwrap_or_else(|| cwd.to_path_buf())
        } else if let Some(sub) = target.strip_prefix("~/") {
            dirs::home_dir()
                .map(|h| h.join(sub))
                .unwrap_or_else(|| PathBuf::from(target))
        } else {
            let p = PathBuf::from(target);
            if p.is_absolute() { p } else { cwd.join(p) }
        };

        self.push_line(tab_id, TermLineKind::Command, format!("$ {raw}"));
        match std::fs::canonicalize(&next_dir) {
            Ok(canon) if canon.is_dir() => {
                {
                    let mut tabs = self.tabs.lock().unwrap();
                    if let Some(t) = tabs.iter_mut().find(|t| t.id == tab_id) {
                        t.cwd = canon.clone();
                        t.last_exit_code = Some(0);
                    }
                }
                self.push_line(
                    tab_id,
                    TermLineKind::Meta,
                    format!("cwd -> {}", canon.display()),
                );
            }
            _ => {
                self.push_line(
                    tab_id,
                    TermLineKind::Stderr,
                    format!("cd: no such directory: {}", next_dir.display()),
                );
            }
        }
    }

    pub async fn refresh_diagnostics(&self) {
        let (ports, tools) = tokio::join!(scan_listening_ports(), probe_toolchains());
        *self.ports.lock().unwrap() = ports;
        *self.toolchains.lock().unwrap() = tools;
    }
}
