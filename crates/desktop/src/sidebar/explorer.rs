//! Full IDE Workspace File Explorer: hierarchical tree, dotfiles (`.env`, `.git`, `.config`),
//! create file/folder, import (`+`), OS drag-and-drop, Reveal in Finder, rename, and safe delete.

use crate::views::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, bg_card, border_subtle,
    text_muted, text_primary, text_secondary,
};
use colibri_ide_core::validate_safe_write_path;
use egui::{Color32, CornerRadius, RichText, Stroke};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsNode {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub is_hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateMode {
    File,
    Folder,
}

pub enum ExplorerAction {
    OpenFile(PathBuf),
    CreateFile { rel_path: String },
    CreateFolder { rel_path: String },
    ImportFiles { target_dir: PathBuf },
    DeletePath(PathBuf),
    RenamePath { from: PathBuf, new_name: String },
    RevealInFinder(PathBuf),
    AskAgentAbout(PathBuf),
    Refresh,
    PickWorkspace,
}

pub struct WorkspaceExplorerState {
    pub show_hidden: bool,
    pub expanded_dirs: HashSet<PathBuf>,
    pub filter: String,
    pub create_mode: Option<CreateMode>,
    pub create_draft: String,
    pub renaming_path: Option<PathBuf>,
    pub rename_draft: String,
    pub confirm_delete: Option<PathBuf>,
    pub status_msg: String,
}

impl Default for WorkspaceExplorerState {
    fn default() -> Self {
        Self {
            show_hidden: true,
            expanded_dirs: HashSet::new(),
            filter: String::new(),
            create_mode: None,
            create_draft: String::new(),
            renaming_path: None,
            rename_draft: String::new(),
            confirm_delete: None,
            status_msg: String::new(),
        }
    }
}

/// Lists immediate children of `dir`, sorted folders-first then alphabetically.
/// Shows dotfiles (`.env`, `.git`, `.config`, `.claude`, etc.) when `show_hidden` is true.
pub fn list_dir_entries(dir: &Path, show_hidden: bool) -> Vec<FsNode> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut nodes: Vec<FsNode> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if name == ".DS_Store" {
                return None;
            }
            let is_hidden = name.starts_with('.');
            if is_hidden && !show_hidden {
                return None;
            }
            let path = e.path();
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or_else(|_| path.is_dir());
            Some(FsNode {
                path,
                name,
                is_dir,
                is_hidden,
            })
        })
        .collect();
    nodes.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    nodes
}

fn ensure_inside_workspace(ws: &Path, target: &Path) -> Result<PathBuf, String> {
    let safe = validate_safe_write_path(target)?;
    let ws_norm = validate_safe_write_path(ws)?;
    if !safe.starts_with(&ws_norm) {
        return Err(format!(
            "Refused path outside workspace: {}",
            safe.display()
        ));
    }
    Ok(safe)
}

pub fn create_workspace_file(ws: &Path, rel_path: &str) -> Result<PathBuf, String> {
    let clean = rel_path.trim().trim_start_matches('/');
    if clean.is_empty() {
        return Err("File name cannot be empty".into());
    }
    let target = ensure_inside_workspace(ws, &ws.join(clean))?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
    }
    if !target.exists() {
        std::fs::write(&target, "").map_err(|e| format!("Failed creating {}: {e}", target.display()))?;
    }
    Ok(target)
}

pub fn create_workspace_dir(ws: &Path, rel_path: &str) -> Result<PathBuf, String> {
    let clean = rel_path.trim().trim_start_matches('/');
    if clean.is_empty() {
        return Err("Folder name cannot be empty".into());
    }
    let target = ensure_inside_workspace(ws, &ws.join(clean))?;
    std::fs::create_dir_all(&target).map_err(|e| format!("Failed creating folder: {e}"))?;
    Ok(target)
}

pub fn delete_workspace_path(ws: &Path, target: &Path) -> Result<(), String> {
    let safe = ensure_inside_workspace(ws, target)?;
    let ws_norm = validate_safe_write_path(ws)?;
    if safe == ws_norm {
        return Err("Cannot delete workspace root itself".into());
    }
    if safe.is_dir() {
        std::fs::remove_dir_all(&safe).map_err(|e| format!("Failed deleting folder: {e}"))
    } else if safe.exists() {
        std::fs::remove_file(&safe).map_err(|e| format!("Failed deleting file: {e}"))
    } else {
        Ok(())
    }
}

pub fn rename_workspace_path(ws: &Path, from: &Path, new_name: &str) -> Result<PathBuf, String> {
    let clean = new_name.trim();
    if clean.is_empty() || clean.contains('/') || clean.contains('\\') {
        return Err("Invalid file/folder name".into());
    }
    let safe_from = ensure_inside_workspace(ws, from)?;
    let parent = safe_from
        .parent()
        .ok_or_else(|| "Cannot rename root path".to_string())?;
    let safe_to = ensure_inside_workspace(ws, &parent.join(clean))?;
    if safe_to.exists() {
        return Err(format!("`{clean}` already exists"));
    }
    std::fs::rename(&safe_from, &safe_to).map_err(|e| format!("Rename failed: {e}"))?;
    Ok(safe_to)
}

/// Copies an external file or directory into `dest_dir` (used by `+` import & OS drag-and-drop).
pub fn copy_external_path_into_workspace(src: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    let name = src
        .file_name()
        .ok_or_else(|| format!("Invalid source path: {}", src.display()))?;
    let dest = validate_safe_write_path(&dest_dir.join(name))?;
    if src == dest {
        return Ok(dest);
    }
    if src.is_dir() {
        copy_dir_recursive(src, &dest)?;
    } else {
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(|e| format!("create_dir_all failed: {e}"))?;
        }
        std::fs::copy(src, &dest).map_err(|e| format!("Copy failed: {e}"))?;
    }
    Ok(dest)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("create_dir_all failed: {e}"))?;
    for entry in std::fs::read_dir(src)
        .map_err(|e| format!("read_dir failed: {e}"))?
        .flatten()
    {
        let child_src = entry.path();
        let child_dst = dst.join(entry.file_name());
        if child_src.is_dir() {
            copy_dir_recursive(&child_src, &child_dst)?;
        } else {
            std::fs::copy(&child_src, &child_dst).map_err(|e| format!("copy failed: {e}"))?;
        }
    }
    Ok(())
}

/// Renders the IDE Workspace Explorer (header controls, inline create/delete confirm, hierarchical tree).
#[allow(clippy::too_many_arguments)]
pub fn render_workspace_explorer(
    ui: &mut egui::Ui,
    id_salt: &str,
    workspace: Option<&Path>,
    state: &mut WorkspaceExplorerState,
    open_file: Option<&Path>,
    dirty_files: &HashSet<PathBuf>,
) -> Option<ExplorerAction> {
    let mut action: Option<ExplorerAction> = None;

    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("WORKSPACE FILES").size(11.5).strong().color(text_muted()));
        if let Some(ws) = workspace {
            if ui
                .small_button("+📄")
                .on_hover_text("New file (e.g. .env or src/app.rs)")
                .clicked()
            {
                state.create_mode = Some(CreateMode::File);
                state.create_draft.clear();
            }
            if ui
                .small_button("+📁")
                .on_hover_text("New folder")
                .clicked()
            {
                state.create_mode = Some(CreateMode::Folder);
                state.create_draft.clear();
            }
            if ui
                .small_button("+⬆")
                .on_hover_text("Import files into workspace (or drag & drop from Finder)")
                .clicked()
            {
                action = Some(ExplorerAction::ImportFiles {
                    target_dir: ws.to_path_buf(),
                });
            }
            if ui
                .small_button("📂")
                .on_hover_text("Open workspace in Finder")
                .clicked()
            {
                action = Some(ExplorerAction::RevealInFinder(ws.to_path_buf()));
            }
            let dot_lbl = if state.show_hidden { "👁 ." } else { "⊘ ." };
            if ui
                .selectable_label(state.show_hidden, RichText::new(dot_lbl).size(10.5))
                .on_hover_text(if state.show_hidden {
                    "Showing hidden dotfiles (.env, .git, .config) — click to hide"
                } else {
                    "Hidden dotfiles are hidden — click to show .env, .git, .config"
                })
                .clicked()
            {
                state.show_hidden = !state.show_hidden;
            }
            if ui.small_button("↻").on_hover_text("Refresh workspace tree").clicked() {
                action = Some(ExplorerAction::Refresh);
            }
        }
    });
    ui.add_space(3.0);

    let Some(ws_root) = workspace else {
        egui::Frame::new()
            .fill(bg_card())
            .stroke(Stroke::new(1.0_f32, border_subtle()))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.label(RichText::new("No workspace opened yet.").size(11.5).color(text_muted()));
                ui.add_space(6.0);
                if ui
                    .add(egui::Button::new(RichText::new("📂 Select workspace").color(Color32::WHITE)).fill(accent_indigo()))
                    .clicked()
                {
                    action = Some(ExplorerAction::PickWorkspace);
                }
            });
        return action;
    };

    // Quick filter input
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.filter)
                .desired_width((ui.available_width() - 24.0).max(90.0))
                .hint_text("Filter files (or drag from Finder)..."),
        );
        if !state.filter.is_empty() && ui.small_button("✕").clicked() {
            state.filter.clear();
        }
    });

    // Inline create file/folder bar
    if let Some(mode) = state.create_mode {
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            let hint = match mode {
                CreateMode::File => "New file (e.g. .env, src/a.rs)...",
                CreateMode::Folder => "New folder (e.g. .config)...",
            };
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.create_draft)
                    .desired_width((ui.available_width() - 54.0).max(80.0))
                    .hint_text(hint),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if (ui.small_button("✓").clicked() || enter) && !state.create_draft.trim().is_empty() {
                let rel = state.create_draft.trim().to_string();
                action = Some(match mode {
                    CreateMode::File => ExplorerAction::CreateFile { rel_path: rel },
                    CreateMode::Folder => ExplorerAction::CreateFolder { rel_path: rel },
                });
                state.create_mode = None;
                state.create_draft.clear();
            } else if ui.small_button("✕").clicked() || esc {
                state.create_mode = None;
                state.create_draft.clear();
            }
        });
    }

    // Inline delete confirmation bar
    if let Some(ref target) = state.confirm_delete.clone() {
        let label = target.file_name().and_then(|n| n.to_str()).unwrap_or("item");
        ui.add_space(3.0);
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(251, 113, 133, 28))
            .stroke(Stroke::new(1.0_f32, accent_rose()))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("Delete `{label}`?")).size(10.8).color(accent_rose()));
                    if ui
                        .add(egui::Button::new(RichText::new("Delete").size(10.5).color(Color32::WHITE)).fill(accent_rose()))
                        .clicked()
                    {
                        action = Some(ExplorerAction::DeletePath(target.clone()));
                        state.confirm_delete = None;
                    }
                    if ui.small_button("Cancel").clicked() {
                        state.confirm_delete = None;
                    }
                });
            });
    }

    if !state.status_msg.is_empty() {
        ui.label(RichText::new(&state.status_msg).size(9.8).color(accent_emerald()));
    }

    ui.add_space(3.0);
    let filter_q = state.filter.trim().to_lowercase();
    egui::ScrollArea::vertical().id_salt(id_salt).show(ui, |ui| {
        render_dir_tree(
            ui,
            ws_root,
            ws_root,
            0,
            &filter_q,
            state,
            open_file,
            dirty_files,
            &mut action,
        );
    });

    action
}

#[allow(clippy::too_many_arguments)]
fn render_dir_tree(
    ui: &mut egui::Ui,
    ws_root: &Path,
    dir: &Path,
    depth: usize,
    filter_q: &str,
    state: &mut WorkspaceExplorerState,
    open_file: Option<&Path>,
    dirty_files: &HashSet<PathBuf>,
    action: &mut Option<ExplorerAction>,
) {
    if depth > 6 {
        return;
    }
    let entries = list_dir_entries(dir, state.show_hidden);
    for node in entries {
        let rel = node.path.strip_prefix(ws_root).unwrap_or(&node.path);
        let rel_str = rel.display().to_string();
        if !filter_q.is_empty() && !node.is_dir && !rel_str.to_lowercase().contains(filter_q) {
            continue;
        }

        let is_renaming = state.renaming_path.as_ref() == Some(&node.path);
        if is_renaming {
            ui.horizontal(|ui| {
                ui.add_space((depth as f32) * 12.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.rename_draft)
                        .desired_width((ui.available_width() - 50.0).max(80.0)),
                );
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                if (ui.small_button("✓").clicked() || enter) && !state.rename_draft.trim().is_empty() {
                    *action = Some(ExplorerAction::RenamePath {
                        from: node.path.clone(),
                        new_name: state.rename_draft.trim().to_string(),
                    });
                    state.renaming_path = None;
                } else if ui.small_button("✕").clicked() || esc {
                    state.renaming_path = None;
                }
            });
            continue;
        }

        let is_expanded = node.is_dir && (state.expanded_dirs.contains(&node.path) || !filter_q.is_empty());
        let is_open = !node.is_dir && open_file == Some(node.path.as_path());
        let is_dirty = !node.is_dir && dirty_files.contains(&node.path);

        let icon = if node.is_dir {
            if is_expanded { "▼" } else { "▶" }
        } else if node.is_hidden {
            "  ⚙"
        } else {
            "  📄"
        };
        let label = if is_dirty {
            format!("{icon} ● {}", node.name)
        } else {
            format!("{icon} {}", node.name)
        };
        let color = if is_dirty {
            accent_amber()
        } else if is_open {
            if crate::views::theme::is_dark() {
                Color32::WHITE
            } else {
                accent_indigo()
            }
        } else if node.is_hidden {
            text_muted()
        } else if node.is_dir {
            accent_cyan()
        } else {
            text_primary()
        };

        ui.horizontal(|ui| {
            ui.add_space((depth as f32) * 12.0);
            let resp = ui
                .selectable_label(is_open, RichText::new(label).size(11.3).monospace().color(color))
                .on_hover_text(format!("{rel_str}\n(Right-click for Finder / Rename / Delete)"));
            if resp.clicked() {
                if node.is_dir {
                    if state.expanded_dirs.contains(&node.path) {
                        state.expanded_dirs.remove(&node.path);
                    } else {
                        state.expanded_dirs.insert(node.path.clone());
                    }
                } else {
                    *action = Some(ExplorerAction::OpenFile(node.path.clone()));
                }
            }
            resp.context_menu(|ui| {
                if ui.button("📂 Reveal in Finder").clicked() {
                    *action = Some(ExplorerAction::RevealInFinder(node.path.clone()));
                    ui.close_menu();
                }
                if node.is_dir {
                    if ui.button("+📄 New File Here").clicked() {
                        state.create_mode = Some(CreateMode::File);
                        state.create_draft = format!("{rel_str}/");
                        state.expanded_dirs.insert(node.path.clone());
                        ui.close_menu();
                    }
                    if ui.button("+📁 New Folder Here").clicked() {
                        state.create_mode = Some(CreateMode::Folder);
                        state.create_draft = format!("{rel_str}/");
                        state.expanded_dirs.insert(node.path.clone());
                        ui.close_menu();
                    }
                    if ui.button("+⬆ Import Files Here").clicked() {
                        *action = Some(ExplorerAction::ImportFiles {
                            target_dir: node.path.clone(),
                        });
                        ui.close_menu();
                    }
                } else if ui.button("→ Ask Agent about file").clicked() {
                    *action = Some(ExplorerAction::AskAgentAbout(node.path.clone()));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("✏ Rename").clicked() {
                    state.renaming_path = Some(node.path.clone());
                    state.rename_draft = node.name.clone();
                    ui.close_menu();
                }
                if ui.button("📋 Copy Relative Path").clicked() {
                    ui.ctx().copy_text(rel_str.clone());
                    ui.close_menu();
                }
                if ui.button(RichText::new("🗑 Delete").color(accent_rose())).clicked() {
                    state.confirm_delete = Some(node.path.clone());
                    ui.close_menu();
                }
            });
        });

        if is_expanded {
            render_dir_tree(
                ui,
                ws_root,
                &node.path,
                depth + 1,
                filter_q,
                state,
                open_file,
                dirty_files,
                action,
            );
        }
    }

    if depth == 0 && ui.available_height() > 24.0 {
        ui.add_space(4.0);
        ui.label(
            RichText::new("Tip: right-click any file or drag files from Finder")
                .size(9.5)
                .color(text_secondary()),
        );
    }
}
