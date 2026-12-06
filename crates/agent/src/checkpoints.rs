//! Automatic file checkpoints (Undo / Rewind) and Git Worktree isolation for parallel chats.

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::process::Command;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileBackup {
    pub path: PathBuf,
    /// `None` means the file did not exist before the edit (rewinding deletes it).
    pub previous_content: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileCheckpoint {
    pub id: String,
    pub chat_id: String,
    pub label: String,
    pub created_at: DateTime<Local>,
    pub backups: Vec<FileBackup>,
}

#[derive(Clone, Default)]
pub struct CheckpointStore {
    by_chat: Arc<Mutex<HashMap<String, Vec<FileCheckpoint>>>>,
}

impl CheckpointStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Captures the pre-edit state of `path` for `chat_id` so the user can rewind cleanly.
    pub fn record_before_edit(&self, chat_id: &str, label: impl Into<String>, path: &Path) -> String {
        let prev = std::fs::read_to_string(path).ok();
        let cp = FileCheckpoint {
            id: Uuid::new_v4().to_string()[..8].to_string(),
            chat_id: chat_id.to_string(),
            label: label.into(),
            created_at: Local::now(),
            backups: vec![FileBackup {
                path: path.to_path_buf(),
                previous_content: prev,
            }],
        };
        let id = cp.id.clone();
        let mut map = self.by_chat.lock().unwrap();
        let list = map.entry(chat_id.to_string()).or_default();
        list.push(cp);
        if list.len() > 80 {
            list.remove(0);
        }
        id
    }

    pub fn list_for_chat(&self, chat_id: &str) -> Vec<FileCheckpoint> {
        self.by_chat
            .lock()
            .unwrap()
            .get(chat_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Rewinds `chat_id` back to `checkpoint_id` (inclusive), restoring all files modified from
    /// that checkpoint onward in reverse chronological order.
    pub fn rewind_to(&self, chat_id: &str, checkpoint_id: &str) -> Result<usize, String> {
        let to_undo: Vec<FileCheckpoint> = {
            let mut map = self.by_chat.lock().unwrap();
            let list = map
                .get_mut(chat_id)
                .ok_or_else(|| "No checkpoints recorded for this chat".to_string())?;
            let pos = list
                .iter()
                .position(|c| c.id == checkpoint_id)
                .ok_or_else(|| format!("Checkpoint `{checkpoint_id}` not found"))?;
            list.drain(pos..).collect()
        };

        let mut restored = 0usize;
        for cp in to_undo.into_iter().rev() {
            for b in cp.backups.into_iter().rev() {
                match b.previous_content {
                    Some(content) => {
                        if let Some(parent) = b.path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        std::fs::write(&b.path, content)
                            .map_err(|e| format!("Failed restoring {}: {e}", b.path.display()))?;
                    }
                    None => {
                        if b.path.exists() {
                            std::fs::remove_file(&b.path)
                                .map_err(|e| format!("Failed removing {}: {e}", b.path.display()))?;
                        }
                    }
                }
                restored += 1;
            }
        }
        Ok(restored)
    }

    pub fn clear_chat(&self, chat_id: &str) {
        self.by_chat.lock().unwrap().remove(chat_id);
    }
}

/// Creates an isolated `git worktree` for a parallel chat so multiple agents can edit
/// the same repository simultaneously on separate branches without file conflicts.
pub async fn create_git_worktree(repo_root: &Path, label: &str) -> Result<(PathBuf, String), String> {
    let clean: String = label
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .take(24)
        .collect();
    let suffix = &Uuid::new_v4().to_string()[..6];
    let branch = format!("colibri/{clean}-{suffix}");
    let target = repo_root
        .parent()
        .unwrap_or(repo_root)
        .join(".colibri-worktrees")
        .join(format!("{clean}-{suffix}"));

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let out = Command::new("git")
        .args(["worktree", "add", "-b", &branch, &target.display().to_string()])
        .current_dir(repo_root)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("git worktree failed: {e}"))?;

    if !out.status.success() {
        return Err(format!(
            "git worktree add failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok((target, branch))
}

pub async fn remove_git_worktree(repo_root: &Path, worktree_path: &Path) -> Result<(), String> {
    let out = Command::new("git")
        .args(["worktree", "remove", "--force", &worktree_path.display().to_string()])
        .current_dir(repo_root)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("git worktree remove failed: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}
