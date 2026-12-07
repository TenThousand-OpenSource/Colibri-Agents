//! Workspace-wide Search & Replace panel and distraction-free Fullscreen IDE Focus overlay.

use super::body::render_editor_toolbar_and_body;
use super::engine::{EditorAction, FileEditorState, IdeLeftPane};
use crate::sidebar::explorer::{ExplorerAction, WorkspaceExplorerState, render_workspace_explorer};
use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_indigo, accent_violet, bg_card, bg_code, bg_elevated,
    border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_core::ellipsis;
use egui::{Color32, CornerRadius, RichText, Stroke};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub fn render_workspace_search_panel(
    ui: &mut egui::Ui,
    state: &mut FileEditorState,
    workspace: Option<&Path>,
    results_max_height: f32,
) -> Option<EditorAction> {
    let mut action: Option<EditorAction> = None;
    let Some(ws) = workspace else {
        ui.label(RichText::new("Select a workspace first to search across files.").size(11.0).color(text_muted()));
        return None;
    };

    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.ws_query)
                .desired_width((ui.available_width() - 78.0).max(110.0))
                .hint_text("Search in all files..."),
        );
        if state.focus_ws_search_next_frame {
            resp.request_focus();
            state.focus_ws_search_next_frame = false;
        }
        let trigger = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            || ui.small_button("Find").clicked();
        if ui
            .selectable_label(state.ws_case_sensitive, RichText::new("Aa").size(10.5).monospace())
            .on_hover_text("Match case")
            .clicked()
        {
            state.ws_case_sensitive = !state.ws_case_sensitive;
            state.run_workspace_search(ws);
        }
        if trigger || (resp.changed() && state.ws_query.len() >= 2) {
            state.run_workspace_search(ws);
        }
    });

    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.ws_replace)
                .desired_width((ui.available_width() - 92.0).max(100.0))
                .hint_text("Replace across files..."),
        );
        let can_replace = !state.ws_query.is_empty() && !state.ws_results.is_empty();
        if ui
            .add_enabled(
                can_replace,
                egui::Button::new(RichText::new("Replace All").size(10.5).color(Color32::WHITE))
                    .fill(accent_violet()),
            )
            .on_hover_text("Replace all matches across workspace (checkpoints created automatically)")
            .clicked()
        {
            action = Some(EditorAction::ReplaceInWorkspace);
        }
    });

    if !state.ws_query.is_empty() {
        let unique_files: std::collections::HashSet<&Path> =
            state.ws_results.iter().map(|h| h.path.as_path()).collect();
        let total_matches: usize = state.ws_results.iter().map(|h| h.match_count).sum();
        ui.label(
            RichText::new(format!(
                "{total_matches} match(es) in {} file(s)",
                unique_files.len()
            ))
            .size(10.0)
            .color(if total_matches > 0 { accent_cyan() } else { text_muted() }),
        );
    }

    if !state.ws_results.is_empty() {
        ui.add_space(3.0);
        egui::ScrollArea::vertical()
            .id_salt(("ws_search_hits", results_max_height as i32))
            .auto_shrink([false, false])
            .max_height(results_max_height)
            .show(ui, |ui| {
                for hit in &state.ws_results {
                    let rel = hit
                        .path
                        .strip_prefix(ws)
                        .unwrap_or(&hit.path)
                        .display()
                        .to_string();
                    let label = format!("{rel}:{}  {}", hit.line_num, ellipsis(&hit.line_preview, 44));
                    if ui
                        .selectable_label(false, RichText::new(label).size(10.8).monospace().color(text_secondary()))
                        .on_hover_text(format!("{}:{}\n{}", rel, hit.line_num, hit.line_preview))
                        .clicked()
                    {
                        action = Some(EditorAction::OpenFile {
                            path: hit.path.clone(),
                            line: Some(hit.line_num),
                        });
                    }
                }
            });
    }

    action
}

/// Full-window distraction-free IDE Focus overlay ("открыть поверх всего, чтобы сфокусироваться на IDE").
pub fn render_fullscreen_ide_view(
    ctx: &egui::Context,
    state: &mut FileEditorState,
    explorer: &mut WorkspaceExplorerState,
    workspace: Option<&Path>,
    running_agents: usize,
) -> (Option<EditorAction>, Option<ExplorerAction>) {
    let mut action: Option<EditorAction> = None;
    let mut explorer_action: Option<ExplorerAction> = None;

    // Top Focus IDE bar
    egui::TopBottomPanel::top("ide_focus_top_bar").show(ctx, |ui| {
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("← Back to Agents")
                            .size(12.0)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(accent_indigo())
                    .corner_radius(CornerRadius::same(7)),
                )
                .on_hover_text("Exit IDE Focus overlay back to Agents (Cmd+Shift+E or Esc)")
                .clicked()
            {
                state.fullscreen = false;
            }

            ui.separator();
            ui.label(RichText::new("⚡ IDE FOCUS").size(12.5).strong().color(accent_cyan()));

            if let Some(ws) = workspace {
                let name = ws.file_name().and_then(|n| n.to_str()).unwrap_or("workspace");
                ui.label(RichText::new(format!("📂 {name}")).size(11.5).color(text_secondary()));
            } else if ui.small_button("📂 Select workspace").clicked() {
                action = Some(EditorAction::PickWorkspace);
            }

            ui.separator();
            ui.checkbox(
                &mut state.auto_save,
                RichText::new("Auto-Save (1.2s)").size(11.5).color(text_primary()),
            )
            .on_hover_text("Automatically save modified files 1.2s after typing stops; Cmd+S always saves immediately");

            if ui
                .small_button("🔍 Find (⌘F)")
                .clicked()
            {
                state.find_open = true;
                state.focus_find_next_frame = true;
            }
            if ui
                .small_button("🔎 Find in Files (⌘⇧F)")
                .clicked()
            {
                state.ide_left_pane = IdeLeftPane::Search;
                state.focus_ws_search_next_frame = true;
            }

            if running_agents > 0 {
                ui.separator();
                theme::pill_badge(ui, &format!("{running_agents} agent(s) running in background"), accent_cyan());
            }
        });
        ui.add_space(3.0);
    });

    // Left panel: Workspace Files or Search & Replace across Files
    egui::SidePanel::left("ide_focus_left")
        .resizable(true)
        .default_width(290.0)
        .min_width(210.0)
        .max_width(480.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (pane, lbl) in [
                    (IdeLeftPane::Files, "📂 Files"),
                    (IdeLeftPane::Search, "🔎 Search & Replace"),
                ] {
                    let active = state.ide_left_pane == pane;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(lbl)
                                    .size(11.5)
                                    .strong()
                                    .color(if active { Color32::WHITE } else { text_secondary() }),
                            )
                            .fill(if active { accent_indigo() } else { bg_elevated() })
                            .corner_radius(CornerRadius::same(6)),
                        )
                        .clicked()
                    {
                        state.ide_left_pane = pane;
                        if pane == IdeLeftPane::Search {
                            state.focus_ws_search_next_frame = true;
                        }
                    }
                }
            });
            ui.separator();

            match state.ide_left_pane {
                IdeLeftPane::Files => {
                    let open_file = state.active_tab().map(|t| t.path.clone());
                    let dirty_files: HashSet<PathBuf> = state
                        .open_files
                        .iter()
                        .filter(|t| t.dirty)
                        .map(|t| t.path.clone())
                        .collect();
                    explorer_action = render_workspace_explorer(
                        ui,
                        "ide_files_scroll",
                        workspace,
                        explorer,
                        open_file.as_deref(),
                        &dirty_files,
                    );
                }
                IdeLeftPane::Search => {
                    let avail = (ui.available_height() - 105.0).max(160.0);
                    if let Some(a) = render_workspace_search_panel(ui, state, workspace, avail) {
                        action = Some(a);
                    }
                }
            }
        });

    // Center panel: Open file tabs + full-height code editor
    egui::CentralPanel::default().show(ctx, |ui| {
        if !state.open_files.is_empty() {
            let mut select_idx: Option<usize> = None;
            let mut close_idx: Option<usize> = None;
            ui.horizontal_wrapped(|ui| {
                for (i, tab) in state.open_files.iter().enumerate() {
                    let active = state.active_index == Some(i);
                    let lbl = if tab.dirty {
                        format!("● {}", tab.file_name())
                    } else {
                        tab.file_name().to_string()
                    };
                    egui::Frame::new()
                        .fill(if active { bg_code() } else { bg_card() })
                        .stroke(Stroke::new(1.0_f32, if active { accent_indigo() } else { border_subtle() }))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(lbl)
                                                .size(11.5)
                                                .strong()
                                                .color(if tab.dirty { accent_amber() } else if active { Color32::WHITE } else { text_secondary() }),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text(tab.path.display().to_string())
                                    .clicked()
                                {
                                    select_idx = Some(i);
                                }
                                if ui.small_button("×").on_hover_text("Close tab").clicked() {
                                    close_idx = Some(i);
                                }
                            });
                        });
                }
            });
            if let Some(i) = select_idx {
                state.active_index = Some(i);
                state.sync_active_from_disk();
            }
            if let Some(i) = close_idx {
                state.close_tab(i);
            }
            ui.separator();
        }

        if state.active_tab().is_some() {
            if let Some(a) = render_editor_toolbar_and_body(ui, state, workspace, true) {
                action = Some(a);
            }
        } else {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new("Select a file from the left panel or use 🔎 Search & Replace (Cmd+Shift+F) to start editing.")
                        .size(13.5)
                        .color(text_muted()),
                );
            });
        }
    });

    (action, explorer_action)
}
