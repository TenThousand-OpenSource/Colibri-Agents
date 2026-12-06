//! Workspace file operations, editor integration, explorer actions, and prompt attachments.

use crate::app::{ColibriAgentApp, InspectorTab, MainTab};
use crate::sidebar::{
    ExplorerAction, copy_external_path_into_workspace, create_workspace_dir, create_workspace_file,
    delete_workspace_path, rename_workspace_path,
};
use crate::views::editor::{self, EditorAction};
use colibri_ide_agent::PromptAttachment;
use colibri_ide_core::is_ignored_dir;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

impl ColibriAgentApp {
    pub fn open_file_in_inspector(&mut self, path: PathBuf) {
        self.open_file_at_line(path, None);
    }

    pub fn open_file_at_line(&mut self, path: PathBuf, line: Option<usize>) {
        match self.editor.open_file(path.clone(), line) {
            Ok(()) => {
                self.inspector_tab = InspectorTab::FileViewer;
                self.show_inspector = true;
            }
            Err(e) => self.logs.warn("ui", e),
        }
    }

    pub fn save_active_editor_file(&mut self) {
        let chat_id = self.selected_chat_id.clone();
        let checkpoints = self.fleet.checkpoints().clone();
        match self.editor.save_active(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file");
            checkpoints.record_before_edit(&chat_id, format!("Manual edit: {name}"), p);
        }) {
            Ok(Some(path)) => {
                self.logs.info("editor", format!("Saved {}", path.display()));
            }
            Ok(None) => {}
            Err(e) => {
                self.editor.status_msg = format!("Save error: {e}");
                self.logs.error("editor", e);
            }
        }
    }

    pub fn tick_editor_background(&mut self) {
        self.editor.sync_active_from_disk();
        let chat_id = self.selected_chat_id.clone();
        let checkpoints = self.fleet.checkpoints().clone();
        let saved = self.editor.tick_autosave(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file");
            checkpoints.record_before_edit(&chat_id, format!("Auto-save edit: {name}"), p);
        });
        for p in saved {
            self.logs.info("editor", format!("Auto-saved {}", p.display()));
        }
    }

    pub fn handle_editor_action(&mut self, act: EditorAction) {
        match act {
            EditorAction::OpenFile { path, line } => self.open_file_at_line(path, line),
            EditorAction::SaveActive => self.save_active_editor_file(),
            EditorAction::RevertActive => self.editor.revert_active(),
            EditorAction::ReloadActive => {
                if let Err(e) = self.editor.reload_active_from_disk() {
                    self.editor.status_msg = e.clone();
                    self.logs.warn("editor", e);
                }
            }
            EditorAction::ReplaceInWorkspace => {
                let Some(ws) = self.workspace.clone() else {
                    return;
                };
                let query = self.editor.ws_query.clone();
                let replacement = self.editor.ws_replace.clone();
                let case_sensitive = self.editor.ws_case_sensitive;
                let chat_id = self.selected_chat_id.clone();
                let checkpoints = self.fleet.checkpoints().clone();
                match editor::replace_in_workspace(&ws, &query, &replacement, case_sensitive, |p| {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                    checkpoints.record_before_edit(&chat_id, format!("Replace All: {name}"), p);
                }) {
                    Ok((modified, count)) => {
                        self.editor.reload_open_tabs_matching(&modified);
                        self.editor.run_workspace_search(&ws);
                        self.editor.status_msg = format!(
                            "Replaced {count} match(es) in {} file(s)",
                            modified.len()
                        );
                        self.logs.info(
                            "editor",
                            format!(
                                "Workspace Replace All: {count} occurrence(s) across {} file(s)",
                                modified.len()
                            ),
                        );
                    }
                    Err(e) => {
                        self.editor.status_msg = e.clone();
                        self.logs.error("editor", e);
                    }
                }
            }
            EditorAction::SendToAgent { path, line } => {
                let rel = self
                    .workspace
                    .as_deref()
                    .and_then(|ws| path.strip_prefix(ws).ok())
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                let reference = match line {
                    Some(l) => format!("`{rel}:{l}`"),
                    None => format!("`{rel}`"),
                };
                if self.prompt_draft.is_empty() {
                    self.prompt_draft = format!("Look at {reference}: ");
                } else {
                    self.prompt_draft.push_str(&format!(" {reference} "));
                }
                self.editor.fullscreen = false;
                self.active_tab = MainTab::Agents;
            }
            EditorAction::RefreshWorkspaceFiles => {
                if let Some(ref ws) = self.workspace {
                    self.workspace_files = scan_workspace_files(ws);
                }
            }
            EditorAction::PickWorkspace => {
                let mut dlg = rfd::FileDialog::new();
                if let Some(ref cur) = self.workspace {
                    dlg = dlg.set_directory(cur);
                }
                if let Some(picked) = dlg.pick_folder() {
                    self.switch_workspace(picked);
                }
            }
        }
    }

    pub fn handle_explorer_action(&mut self, act: ExplorerAction) {
        match act {
            ExplorerAction::OpenFile(path) => self.open_file_in_inspector(path),
            ExplorerAction::CreateFile { rel_path } => {
                let Some(ws) = self.workspace.clone() else { return };
                match create_workspace_file(&ws, &rel_path) {
                    Ok(path) => {
                        self.workspace_files = scan_workspace_files(&ws);
                        self.explorer.status_msg = format!("Created {rel_path}");
                        self.open_file_in_inspector(path);
                    }
                    Err(e) => {
                        self.explorer.status_msg = e.clone();
                        self.logs.warn("explorer", e);
                    }
                }
            }
            ExplorerAction::CreateFolder { rel_path } => {
                let Some(ws) = self.workspace.clone() else { return };
                match create_workspace_dir(&ws, &rel_path) {
                    Ok(dir) => {
                        self.explorer.expanded_dirs.insert(dir);
                        self.workspace_files = scan_workspace_files(&ws);
                        self.explorer.status_msg = format!("Created folder {rel_path}");
                    }
                    Err(e) => {
                        self.explorer.status_msg = e.clone();
                        self.logs.warn("explorer", e);
                    }
                }
            }
            ExplorerAction::ImportFiles { target_dir } => {
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    self.import_external_paths(&files, &target_dir);
                }
            }
            ExplorerAction::DeletePath(target) => {
                let Some(ws) = self.workspace.clone() else { return };
                if target.is_file() {
                    let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                    self.fleet.checkpoints().record_before_edit(
                        &self.selected_chat_id,
                        format!("Delete file: {name}"),
                        &target,
                    );
                }
                match delete_workspace_path(&ws, &target) {
                    Ok(()) => {
                        if let Some(pos) = self.editor.open_files.iter().position(|t| t.path == target) {
                            self.editor.close_tab(pos);
                        }
                        self.workspace_files = scan_workspace_files(&ws);
                        self.explorer.status_msg = format!(
                            "Deleted {}",
                            target.file_name().and_then(|n| n.to_str()).unwrap_or("item")
                        );
                        self.logs.info("explorer", format!("Deleted {}", target.display()));
                    }
                    Err(e) => {
                        self.explorer.status_msg = e.clone();
                        self.logs.warn("explorer", e);
                    }
                }
            }
            ExplorerAction::RenamePath { from, new_name } => {
                let Some(ws) = self.workspace.clone() else { return };
                match rename_workspace_path(&ws, &from, &new_name) {
                    Ok(new_path) => {
                        for tab in &mut self.editor.open_files {
                            if tab.path == from {
                                tab.path = new_path.clone();
                            }
                        }
                        self.workspace_files = scan_workspace_files(&ws);
                        self.explorer.status_msg = format!("Renamed to {new_name}");
                    }
                    Err(e) => {
                        self.explorer.status_msg = e.clone();
                        self.logs.warn("explorer", e);
                    }
                }
            }
            ExplorerAction::RevealInFinder(path) => {
                let target = path.clone();
                self.rt.spawn(async move {
                    let mut cmd = tokio::process::Command::new("open");
                    if target.is_file() {
                        cmd.arg("-R");
                    }
                    let _ = cmd.arg(&target).status().await;
                });
            }
            ExplorerAction::AskAgentAbout(path) => {
                self.handle_editor_action(EditorAction::SendToAgent { path, line: None });
            }
            ExplorerAction::Refresh => {
                if let Some(ref ws) = self.workspace {
                    self.workspace_files = scan_workspace_files(ws);
                    self.explorer.status_msg = "Refreshed".into();
                }
            }
            ExplorerAction::PickWorkspace => {
                self.handle_editor_action(EditorAction::PickWorkspace);
            }
        }
    }

    pub fn import_external_paths(&mut self, sources: &[PathBuf], target_dir: &Path) {
        let mut imported = Vec::new();
        for src in sources {
            match copy_external_path_into_workspace(src, target_dir) {
                Ok(dest) => imported.push(dest),
                Err(e) => self.logs.warn("explorer", format!("Import failed for {}: {e}", src.display())),
            }
        }
        if !imported.is_empty() {
            if let Some(ref ws) = self.workspace {
                self.workspace_files = scan_workspace_files(ws);
            }
            self.explorer.status_msg = format!("Imported {} item(s)", imported.len());
            self.logs.info("explorer", format!("Imported {} item(s) into {}", imported.len(), target_dir.display()));
            if let Some(first_file) = imported.into_iter().find(|p| p.is_file()) {
                self.open_file_in_inspector(first_file);
            }
        }
    }

    pub fn attach_files_to_prompt(&mut self, paths: &[PathBuf]) {
        for p in paths {
            if self.prompt_attachments.iter().any(|a| a.path == *p) {
                continue;
            }
            match PromptAttachment::from_path(p) {
                Ok(att) => {
                    self.logs.info("chat", format!("Attached {} to prompt", att.name));
                    self.prompt_attachments.push(att);
                }
                Err(e) => self.logs.warn("chat", format!("Could not attach {}: {e}", p.display())),
            }
        }
    }
}

pub fn scan_workspace_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in WalkDir::new(root)
        .max_depth(3)
        .into_iter()
        .filter_entry(|e| !is_ignored_dir(e.file_name().to_string_lossy().as_ref()))
        .flatten()
    {
        if entry.file_type().is_file() {
            files.push(entry.into_path());
            if files.len() >= 180 {
                break;
            }
        }
    }
    files.sort();
    files
}
