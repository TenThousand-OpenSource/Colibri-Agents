//! Chat session lifecycle, diff review acceptance/revert, workspace/model switching,
//! plan mode, checkpoints, compaction, and per-chat skill overrides.

use super::AgentFleet;
use crate::chat::ChatSession;
use crate::checkpoints::FileCheckpoint;
use crate::context::compact_api_messages;
use crate::graph::GraphStage;
use crate::roster::Department;
use crate::types::{DiffReviewMode, DiffReviewStatus, ModifiedFileRecord, TimelineItem};
use chrono::Local;
use colibri_ide_core::ThinkingMode;
use colibri_ide_runtime::skills::{ChatSkillOverride, Skill};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

impl AgentFleet {
    pub fn set_diff_review_mode(&self, chat_id: &str, mode: DiffReviewMode) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            chat.diff_review_mode = mode;
        }
        self.save_persisted_chats();
    }

    pub fn accept_modified_file(&self, chat_id: &str, record_id: &str) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id)
            && let Some(rec) = chat.modified_files.iter_mut().find(|r| r.id == record_id)
        {
            rec.review_status = DiffReviewStatus::Accepted;
        }
        self.save_persisted_chats();
    }

    pub fn accept_all_modified_files(&self, chat_id: &str) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            for rec in &mut chat.modified_files {
                if rec.review_status == DiffReviewStatus::PendingReview {
                    rec.review_status = DiffReviewStatus::Accepted;
                }
            }
        }
        self.save_persisted_chats();
    }

    /// Reverts a single modified file record back to its pre-edit snapshot (or deletes it if newly created).
    pub fn revert_modified_file(&self, chat_id: &str, record_id: &str) -> Result<PathBuf, String> {
        let (path, prev_opt) = {
            let chats = self.chats.lock().unwrap();
            let chat = chats
                .iter()
                .find(|c| c.id == chat_id)
                .ok_or_else(|| "Chat not found".to_string())?;
            let rec = chat
                .modified_files
                .iter()
                .find(|r| r.id == record_id)
                .ok_or_else(|| "Modified file record not found".to_string())?;
            (rec.path.clone(), rec.previous_content.clone())
        };
        let safe = colibri_ide_core::validate_safe_write_path(&path)?;
        match prev_opt {
            Some(prev) => {
                if let Some(parent) = safe.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::write(&safe, prev).map_err(|e| format!("Failed reverting {}: {e}", safe.display()))?;
            }
            None => {
                if safe.exists() {
                    std::fs::remove_file(&safe)
                        .map_err(|e| format!("Failed removing new file {}: {e}", safe.display()))?;
                }
            }
        }
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id)
            && let Some(rec) = chat.modified_files.iter_mut().find(|r| r.id == record_id)
        {
            rec.review_status = DiffReviewStatus::Reverted;
        }
        self.logs.info("review", format!("Reverted file {}", safe.display()));
        self.save_persisted_chats();
        Ok(safe)
    }

    pub fn set_department_thinking(&self, chat_id: &str, dept: Department, mode: ThinkingMode) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            chat.department_thinking.insert(dept, mode);
            for a in &mut chat.agents {
                if crate::roster::department_for_role(&a.role) == dept {
                    a.thinking_mode = mode;
                }
            }
        }
        self.save_persisted_chats();
    }

    /// Sets `ThinkingMode` across ALL agents in `chat_id`.
    pub fn set_chat_thinking_all(&self, chat_id: &str, mode: ThinkingMode) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            for a in &mut chat.agents {
                a.thinking_mode = mode;
            }
            for &dept in Department::all_recruitable() {
                chat.department_thinking.insert(dept, mode);
            }
        }
        self.save_persisted_chats();
    }

    /// Sets `ExecutionPolicy` (`Auto` / `Review` / `AskOnly`) across ALL agents in `chat_id`.
    pub fn set_chat_policy_all(&self, chat_id: &str, policy: crate::types::ExecutionPolicy) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            for a in &mut chat.agents {
                a.policy = policy;
            }
        }
        self.save_persisted_chats();
    }

    pub fn snapshot_chats(&self) -> Vec<ChatSession> {
        self.chats.lock().unwrap().clone()
    }

    pub fn get_chat(&self, chat_id: &str) -> Option<ChatSession> {
        self.chats.lock().unwrap().iter().find(|c| c.id == chat_id).cloned()
    }

    pub fn total_active_agents(&self) -> usize {
        self.chats.lock().unwrap().iter().map(ChatSession::active_agent_count).sum()
    }

    pub fn create_chat(
        &self,
        workspace: Option<PathBuf>,
        model_id: impl Into<String>,
        title: Option<String>,
    ) -> String {
        let num = self.chat_counter.fetch_add(1, Ordering::SeqCst);
        let chat_title = title.unwrap_or_else(|| format!("Chat #{num}"));
        let model_id = model_id.into();
        let chat = ChatSession::new(chat_title.clone(), workspace.clone(), model_id.clone());
        let id = chat.id.clone();
        self.chats.lock().unwrap().push(chat);
        let ws_disp = workspace
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(none)".to_string());
        self.logs
            .info("chat", format!("Initialized chat '{chat_title}' ({id}) ws={ws_disp} model={model_id}"));
        self.save_persisted_chats();
        id
    }

    /// Renames a chat. When `by_user` is true, locks the title so LLM auto-naming will not overwrite it.
    pub fn rename_chat(&self, chat_id: &str, new_title: String, by_user: bool) {
        let clean = new_title.trim();
        if clean.is_empty() {
            return;
        }
        let mut changed = false;
        {
            let mut chats = self.chats.lock().unwrap();
            if let Some(c) = chats.iter_mut().find(|c| c.id == chat_id) {
                if !by_user && c.user_renamed {
                    return;
                }
                c.title = clean.to_string();
                c.auto_titled = true;
                if by_user {
                    c.user_renamed = true;
                }
                changed = true;
            }
        }
        if changed {
            self.save_persisted_chats();
        }
    }

    pub fn bind_initial_model_if_empty(&self, chat_id: &str, model_id: &str) {
        if model_id.is_empty() {
            return;
        }
        let mut chats = self.chats.lock().unwrap();
        if let Some(c) = chats.iter_mut().find(|c| c.id == chat_id)
            && c.model_id.is_empty()
            && !c.has_messages()
        {
            c.model_id = model_id.to_string();
        }
    }

    /// Updates a chat's bound model ID.
    pub fn set_chat_model_id(&self, chat_id: &str, model_id: impl Into<String>) {
        let mid = model_id.into();
        let mut chats = self.chats.lock().unwrap();
        if let Some(c) = chats.iter_mut().find(|c| c.id == chat_id) {
            c.model_id = mid;
        }
        drop(chats);
        self.save_persisted_chats();
    }

    /// Pushes a visible notice/error card directly into the active chat timeline.
    pub fn push_chat_notice(&self, chat_id: &str, text: impl Into<String>, is_error: bool) {
        let msg = text.into();
        let mut chats = self.chats.lock().unwrap();
        if let Some(c) = chats.iter_mut().find(|c| c.id == chat_id)
            && let Some(agent) = c.agents.first_mut()
        {
            let is_dup = matches!(
                agent.timeline.last(),
                Some(TimelineItem::Notice { text: prev, .. }) if prev == &msg
            );
            if !is_dup {
                agent.timeline.push(TimelineItem::Notice {
                    text: msg,
                    is_error,
                    timestamp: Local::now(),
                });
            }
        }
        drop(chats);
        self.save_persisted_chats();
    }

    pub fn switch_workspace(
        &self,
        current_chat_id: &str,
        new_workspace: PathBuf,
        fallback_model_id: impl Into<String>,
    ) -> String {
        let current = self.get_chat(current_chat_id);
        if let Some(ref c) = current {
            if c.workspace.as_ref() == Some(&new_workspace) {
                return c.id.clone();
            }
            if c.workspace.is_none() && !c.has_messages() {
                if let Some(ch) = self.chats.lock().unwrap().iter_mut().find(|x| x.id == c.id) {
                    ch.workspace = Some(new_workspace.clone());
                }
                self.logs
                    .info("chat", format!("Bound workspace {} to initial chat", new_workspace.display()));
                self.save_persisted_chats();
                return c.id.clone();
            }
        }
        let model_id = current
            .and_then(|c| (!c.model_id.is_empty()).then_some(c.model_id))
            .unwrap_or_else(|| fallback_model_id.into());
        self.logs
            .info("chat", format!("Workspace switched to {} -> initializing new chat", new_workspace.display()));
        self.create_chat(Some(new_workspace), model_id, None)
    }

    pub fn switch_model(
        &self,
        current_chat_id: &str,
        new_model_id: &str,
        fallback_workspace: Option<PathBuf>,
    ) -> String {
        if new_model_id.is_empty() {
            return current_chat_id.to_string();
        }
        let current = self.get_chat(current_chat_id);
        match current {
            Some(c) if c.model_id.is_empty() && !c.has_messages() => {
                self.bind_initial_model_if_empty(&c.id, new_model_id);
                c.id
            }
            Some(c) if c.model_id.eq_ignore_ascii_case(new_model_id) => c.id,
            Some(c) => {
                self.logs
                    .info("chat", format!("Model switched to '{new_model_id}' -> initializing new chat"));
                self.create_chat(c.workspace, new_model_id, None)
            }
            None => self.create_chat(fallback_workspace, new_model_id, None),
        }
    }

    pub fn stop_chat(&self, chat_id: &str) {
        let agent_ids: Vec<String> = self
            .chats
            .lock()
            .unwrap()
            .iter()
            .find(|c| c.id == chat_id)
            .map(|c| c.agents.iter().map(|a| a.id.clone()).collect())
            .unwrap_or_default();

        for aid in &agent_ids {
            self.stop_agent(chat_id, aid);
        }
        self.deny_chat_approvals(chat_id);
        self.cancel_chat_questions(chat_id);
        self.terminal.stop_chat_processes(chat_id);
        self.processes.stop_chat_processes(chat_id);
    }

    pub fn delete_chat(
        &self,
        chat_id: &str,
        fallback_workspace: Option<PathBuf>,
        fallback_model: String,
    ) -> String {
        self.stop_chat(chat_id);
        self.checkpoints.clear_chat(chat_id);

        let next_id = {
            let mut chats = self.chats.lock().unwrap();
            let removed_title = chats
                .iter()
                .find(|c| c.id == chat_id)
                .map(|c| c.title.clone())
                .unwrap_or_else(|| chat_id.to_string());
            chats.retain(|c| c.id != chat_id);
            self.logs.info(
                "chat",
                format!("Deleted chat '{removed_title}' and stopped all its agents & processes"),
            );

            if chats.is_empty() {
                let num = self.chat_counter.fetch_add(1, Ordering::SeqCst);
                let fresh = ChatSession::new(format!("Chat #{num}"), fallback_workspace, fallback_model);
                let id = fresh.id.clone();
                chats.push(fresh);
                id
            } else {
                chats.last().map(|c| c.id.clone()).unwrap_or_default()
            }
        };
        self.save_persisted_chats();
        next_id
    }

    pub fn set_chat_plan_mode(&self, chat_id: &str, enabled: bool) {
        if let Some(c) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            c.workflow.plan_mode = enabled;
            c.workflow.transition(
                if enabled { GraphStage::Plan } else { GraphStage::Idle },
                if enabled {
                    "Enabled Plan Mode (read-only planning)"
                } else {
                    "Disabled Plan Mode"
                },
            );
        }
        self.save_persisted_chats();
    }

    pub fn approve_chat_plan(&self, chat_id: &str) {
        if let Some(c) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            c.workflow.plan_mode = false;
            c.workflow.approve_plan();
        }
        self.save_persisted_chats();
    }

    pub fn list_chat_checkpoints(&self, chat_id: &str) -> Vec<FileCheckpoint> {
        self.checkpoints.list_for_chat(chat_id)
    }

    pub fn rewind_chat_checkpoint(&self, chat_id: &str, checkpoint_id: &str) -> Result<usize, String> {
        let count = self.checkpoints.rewind_to(chat_id, checkpoint_id)?;
        self.logs
            .info("checkpoints", format!("Rewound {count} file(s) to checkpoint `{checkpoint_id}`"));
        Ok(count)
    }

    pub fn compact_agent_context(&self, chat_id: &str, agent_id: &str, budget_tokens: usize) -> usize {
        let mut dropped = 0usize;
        self.find_agent_mut_with(chat_id, agent_id, |a| {
            let (compacted, n) = compact_api_messages(&a.api_messages, budget_tokens, 6);
            if n > 0 {
                a.api_messages = compacted;
                a.refresh_estimated_context_tokens();
                a.timeline.push(TimelineItem::Notice {
                    text: format!("Compacted {n} older message(s) to preserve local context window."),
                    is_error: false,
                    timestamp: Local::now(),
                });
                dropped = n;
            }
        });
        if dropped > 0 {
            self.save_persisted_chats();
        }
        dropped
    }

    pub fn set_chat_skill_override(&self, chat_id: &str, skill_name: String, ov: ChatSkillOverride) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            chat.skill_overrides.insert(skill_name, ov);
        }
        self.save_persisted_chats();
    }

    pub fn clear_chat_skill_overrides(&self, chat_id: &str) {
        if let Some(chat) = self.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
            chat.skill_overrides.clear();
        }
        self.save_persisted_chats();
    }

    pub fn effective_skills_for_chat(&self, chat_id: &str) -> Vec<Skill> {
        let global = self.skills.lock().unwrap().clone();
        let chats = self.chats.lock().unwrap();
        match chats.iter().find(|c| c.id == chat_id) {
            Some(chat) => chat.effective_skills(&global),
            None => global,
        }
    }

    pub fn modified_files_for_chat(&self, chat_id: &str) -> Vec<ModifiedFileRecord> {
        self.chats
            .lock()
            .unwrap()
            .iter()
            .find(|c| c.id == chat_id)
            .map(|c| c.modified_files.clone())
            .unwrap_or_default()
    }
}
