//! Compact inspector editor, shared toolbar + line-numbered code view, and in-file Find & Replace bar.

use super::engine::{
    EditorAction, FileEditorState, find_matches, replace_all_in_text, replace_match_at,
};
use super::fullscreen::render_workspace_search_panel;
use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    bg_card, bg_elevated, border_subtle, text_muted, text_secondary,
};
use egui::{Color32, CornerRadius, RichText, Stroke};
use std::path::Path;
use std::time::Instant;

pub fn render_compact_editor(
    ui: &mut egui::Ui,
    state: &mut FileEditorState,
    workspace: Option<&Path>,
) -> Option<EditorAction> {
    let mut action: Option<EditorAction> = None;

    // Top controls row: expand fullscreen + workspace search + auto-save
    ui.horizontal_wrapped(|ui| {
        if ui
            .add(
                egui::Button::new(RichText::new("⤢ Focus IDE").size(11.0).strong().color(Color32::WHITE))
                    .fill(accent_indigo())
                    .corner_radius(CornerRadius::same(6)),
            )
            .on_hover_text("Open full-screen IDE overlay (Cmd+Shift+E)")
            .clicked()
        {
            state.fullscreen = true;
        }

        let ws_btn_fill = if state.ws_search_open { accent_violet() } else { bg_elevated() };
        if ui
            .add(
                egui::Button::new(
                    RichText::new("🔎 Files")
                        .size(11.0)
                        .color(if state.ws_search_open { Color32::WHITE } else { text_secondary() }),
                )
                .fill(ws_btn_fill)
                .corner_radius(CornerRadius::same(6)),
            )
            .on_hover_text("Search & Replace across workspace files (Cmd+Shift+F)")
            .clicked()
        {
            state.ws_search_open = !state.ws_search_open;
            if state.ws_search_open {
                state.focus_ws_search_next_frame = true;
            }
        }

        ui.checkbox(&mut state.auto_save, RichText::new("Auto-Save").size(10.8).color(text_secondary()))
            .on_hover_text("Automatically save edits 1.2s after typing stops (or use Save / Cmd+S)");
    });

    if state.ws_search_open {
        ui.add_space(4.0);
        if let Some(a) = render_workspace_search_panel(ui, state, workspace, 155.0) {
            action = Some(a);
        }
        ui.separator();
    }

    if state.active_tab().is_none() {
        ui.add_space(6.0);
        ui.label(
            RichText::new("Click any file in Workspace Files or open Focus IDE (⤢) to edit files, find & replace.")
                .size(11.8)
                .color(text_muted()),
        );
        return action;
    }

    if let Some(a) = render_editor_toolbar_and_body(ui, state, workspace, false) {
        action = Some(a);
    }
    action
}

/// Shared toolbar + Find/Replace bar + monospace editable code view used by both
/// compact inspector mode and full-screen IDE Focus mode.
pub fn render_editor_toolbar_and_body(
    ui: &mut egui::Ui,
    state: &mut FileEditorState,
    workspace: Option<&Path>,
    is_fullscreen: bool,
) -> Option<EditorAction> {
    let mut action: Option<EditorAction> = None;

    let (file_name, full_path, dirty, disk_changed, line_count, char_count) = {
        let tab = state.active_tab()?;
        (
            tab.file_name().to_string(),
            tab.path.clone(),
            tab.dirty,
            tab.disk_changed_externally,
            tab.buffer.lines().count().max(1),
            tab.buffer.chars().count(),
        )
    };

    // File action bar
    ui.horizontal_wrapped(|ui| {
        let title = if dirty { format!("● {file_name}") } else { file_name.clone() };
        ui.label(
            RichText::new(title)
                .size(if is_fullscreen { 13.0 } else { 12.0 })
                .strong()
                .color(if dirty { accent_amber() } else { accent_cyan() }),
        );

        let save_fill = if dirty { accent_emerald() } else { bg_elevated() };
        if ui
            .add_enabled(
                dirty,
                egui::Button::new(
                    RichText::new("💾 Save")
                        .size(11.0)
                        .color(if dirty { Color32::WHITE } else { text_muted() }),
                )
                .fill(save_fill)
                .corner_radius(CornerRadius::same(6)),
            )
            .on_hover_text("Save file to disk (Cmd+S)")
            .clicked()
        {
            action = Some(EditorAction::SaveActive);
        }

        if dirty
            && ui
                .small_button("↩ Revert")
                .on_hover_text("Discard unsaved changes")
                .clicked()
        {
            action = Some(EditorAction::RevertActive);
        }

        if ui
            .add(
                egui::Button::new(
                    RichText::new("🔍 Find")
                        .size(10.8)
                        .color(if state.find_open { Color32::WHITE } else { text_secondary() }),
                )
                .fill(if state.find_open { accent_indigo() } else { bg_elevated() })
                .corner_radius(CornerRadius::same(6)),
            )
            .on_hover_text("Find & Replace in this file (Cmd+F / Cmd+H)")
            .clicked()
        {
            state.find_open = !state.find_open;
            if state.find_open {
                state.focus_find_next_frame = true;
            }
        }

        if ui
            .small_button("→ Agent")
            .on_hover_text("Send file path (+ current match line) to chat prompt")
            .clicked()
        {
            let matches = state
                .active_tab()
                .map(|t| find_matches(&t.buffer, &state.find_query, state.case_sensitive))
                .unwrap_or_default();
            let line = matches
                .get(state.active_match.min(matches.len().saturating_sub(1)))
                .map(|m| m.line_num)
                .or(state.jump_to_line);
            action = Some(EditorAction::SendToAgent {
                path: full_path.clone(),
                line,
            });
        }

        if ui.small_button("Copy").clicked()
            && let Some(tab) = state.active_tab()
        {
            ui.ctx().copy_text(tab.buffer.clone());
            state.status_msg = "Copied to clipboard".into();
        }
    });

    if disk_changed {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("⚠ Modified on disk (e.g. by agent)")
                    .size(10.5)
                    .color(accent_amber()),
            );
            if ui.small_button("Reload").clicked() {
                action = Some(EditorAction::ReloadActive);
            }
        });
    }

    let rel_display = workspace
        .and_then(|ws| full_path.strip_prefix(ws).ok())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| full_path.display().to_string());
    ui.horizontal(|ui| {
        ui.label(RichText::new(rel_display).size(10.0).monospace().color(text_muted()));
        if !state.status_msg.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(&state.status_msg).size(10.0).color(accent_emerald()));
            });
        }
    });

    // In-file Find & Replace bar
    if state.find_open {
        ui.add_space(4.0);
        render_in_file_find_bar(ui, state);
    }

    ui.add_space(4.0);

    // Compute match lines for gutter indicators
    let matches = state
        .active_tab()
        .map(|t| find_matches(&t.buffer, &state.find_query, state.case_sensitive))
        .unwrap_or_default();
    if !matches.is_empty() && state.active_match >= matches.len() {
        state.active_match = 0;
    }
    let active_match_line = matches.get(state.active_match).map(|m| m.line_num);
    let target_jump_line = state.jump_to_line.take();

    // Main code editor body with line numbers gutter
    let footer_h = if is_fullscreen { 26.0 } else { 20.0 };
    let editor_h = (ui.available_height() - footer_h).max(160.0);
    let font_size = if is_fullscreen { 13.0 } else { 11.4 };
    let row_height = font_size * 1.38;

    theme::code_frame().show(ui, |ui| {
        let mut scroll = egui::ScrollArea::both()
            .id_salt(("code_editor_scroll", is_fullscreen, &full_path))
            .max_height(editor_h)
            .auto_shrink([false, false]);
        if let Some(line) = target_jump_line {
            let y = (line.saturating_sub(3) as f32) * row_height;
            scroll = scroll.vertical_scroll_offset(y.max(0.0));
        }

        scroll.show(ui, |ui| {
            ui.horizontal_top(|ui| {
                // Line number gutter (highlights matched lines!)
                let match_lines: std::collections::HashSet<usize> =
                    matches.iter().map(|m| m.line_num).collect();
                let mut gutter_job = egui::text::LayoutJob::default();
                let font_id = egui::FontId::monospace(font_size);
                for n in 1..=line_count {
                    let is_active_line = active_match_line == Some(n);
                    let is_match = match_lines.contains(&n);
                    let marker = if is_active_line {
                        "▶"
                    } else if is_match {
                        "•"
                    } else {
                        " "
                    };
                    let color = if is_active_line {
                        accent_amber()
                    } else if is_match {
                        accent_cyan()
                    } else {
                        text_muted()
                    };
                    let fmt = egui::TextFormat {
                        font_id: font_id.clone(),
                        color,
                        ..Default::default()
                    };
                    gutter_job.append(&format!("{marker}{n:>4} │\n"), 0.0, fmt);
                }
                ui.add(egui::Label::new(gutter_job).selectable(false));

                if let Some(tab) = state.active_tab_mut() {
                    let ext = full_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_string();
                    let mut layouter = |ui: &egui::Ui, buf: &str, wrap_width: f32| {
                        let job = super::syntax::highlight_code_layout_job(buf, &ext, font_size, wrap_width);
                        ui.fonts(|f| f.layout_job(job))
                    };
                    let edit = egui::TextEdit::multiline(&mut tab.buffer)
                        .code_editor()
                        .font(egui::FontId::monospace(font_size))
                        .desired_width((ui.available_width()).max(360.0))
                        .desired_rows(line_count.max(24))
                        .frame(false)
                        .lock_focus(true)
                        .layouter(&mut layouter);
                    let resp = ui.add(edit);
                    if resp.changed() {
                        tab.dirty = tab.buffer != tab.saved_content;
                        tab.last_edit_at = tab.dirty.then(Instant::now);
                        if tab.dirty {
                            state.status_msg = if state.auto_save {
                                "Unsaved (auto-saving…)".into()
                            } else {
                                "Unsaved (Cmd+S)".into()
                            };
                        } else {
                            state.status_msg.clear();
                        }
                    }
                }
            });
        });
    });

    // Compact footer metadata
    ui.horizontal(|ui| {
        let match_info = if !state.find_query.is_empty() {
            if matches.is_empty() {
                " · 0 matches".to_string()
            } else {
                format!(
                    " · match {}/{} (L{})",
                    state.active_match + 1,
                    matches.len(),
                    active_match_line.unwrap_or(1)
                )
            }
        } else {
            String::new()
        };
        ui.label(
            RichText::new(format!(
                "{line_count} lines · {char_count} chars · {}{}",
                if state.auto_save { "Auto-Save ON" } else { "Manual Save (⌘S)" },
                match_info
            ))
            .size(10.0)
            .monospace()
            .color(text_muted()),
        );
    });

    action
}

fn render_in_file_find_bar(ui: &mut egui::Ui, state: &mut FileEditorState) {
    let matches = state
        .active_tab()
        .map(|t| find_matches(&t.buffer, &state.find_query, state.case_sensitive))
        .unwrap_or_default();
    if !matches.is_empty() && state.active_match >= matches.len() {
        state.active_match = 0;
    }

    egui::Frame::new()
        .fill(bg_card())
        .stroke(Stroke::new(1.0_f32, border_subtle()))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let find_resp = ui.add(
                    egui::TextEdit::singleline(&mut state.find_query)
                        .desired_width(150.0)
                        .hint_text("Find in file..."),
                );
                if state.focus_find_next_frame {
                    find_resp.request_focus();
                    state.focus_find_next_frame = false;
                }
                if find_resp.changed() {
                    state.active_match = 0;
                    if let Some(first) = state
                        .active_tab()
                        .and_then(|t| find_matches(&t.buffer, &state.find_query, state.case_sensitive).into_iter().next())
                    {
                        state.jump_to_line = Some(first.line_num);
                    }
                }
                let enter_in_find = find_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                if ui
                    .selectable_label(state.case_sensitive, RichText::new("Aa").size(10.5).monospace())
                    .on_hover_text("Match case")
                    .clicked()
                {
                    state.case_sensitive = !state.case_sensitive;
                    state.active_match = 0;
                }

                let count_txt = if state.find_query.is_empty() {
                    String::new()
                } else if matches.is_empty() {
                    "0/0".to_string()
                } else {
                    format!("{}/{}", state.active_match + 1, matches.len())
                };
                if !count_txt.is_empty() {
                    ui.label(
                        RichText::new(count_txt)
                            .size(10.5)
                            .monospace()
                            .color(if matches.is_empty() { accent_rose() } else { accent_cyan() }),
                    );
                }

                if ui.small_button("◀").on_hover_text("Previous match").clicked() && !matches.is_empty() {
                    state.active_match = if state.active_match == 0 {
                        matches.len() - 1
                    } else {
                        state.active_match - 1
                    };
                    state.jump_to_line = Some(matches[state.active_match].line_num);
                }
                if (ui.small_button("▶").on_hover_text("Next match (Enter)").clicked() || enter_in_find)
                    && !matches.is_empty()
                {
                    state.active_match = (state.active_match + 1) % matches.len();
                    state.jump_to_line = Some(matches[state.active_match].line_num);
                }

                if ui
                    .selectable_label(state.replace_open, RichText::new("Replace").size(10.5))
                    .clicked()
                {
                    state.replace_open = !state.replace_open;
                }

                if ui.small_button("✕").on_hover_text("Close Find (Esc)").clicked() {
                    state.find_open = false;
                }
            });

            if state.replace_open {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut state.replace_query)
                            .desired_width(150.0)
                            .hint_text("Replace with..."),
                    );
                    if ui
                        .add_enabled(
                            !matches.is_empty(),
                            egui::Button::new(RichText::new("Replace").size(10.5)),
                        )
                        .clicked()
                        && let Some(m) = matches.get(state.active_match).cloned()
                    {
                        let repl = state.replace_query.clone();
                        if let Some(tab) = state.active_tab_mut() {
                            tab.buffer = replace_match_at(&tab.buffer, &m, &repl);
                            tab.dirty = tab.buffer != tab.saved_content;
                            tab.last_edit_at = tab.dirty.then(Instant::now);
                            state.status_msg = format!("Replaced 1 match (L{})", m.line_num);
                            state.jump_to_line = Some(m.line_num);
                        }
                    }
                    if ui
                        .add_enabled(
                            !matches.is_empty(),
                            egui::Button::new(RichText::new("Replace All").size(10.5).color(Color32::WHITE))
                                .fill(accent_indigo()),
                        )
                        .clicked()
                    {
                        let fq = state.find_query.clone();
                        let rq = state.replace_query.clone();
                        let cs = state.case_sensitive;
                        if let Some(tab) = state.active_tab_mut() {
                            let (updated, count) = replace_all_in_text(&tab.buffer, &fq, &rq, cs);
                            if count > 0 {
                                tab.buffer = updated;
                                tab.dirty = tab.buffer != tab.saved_content;
                                tab.last_edit_at = tab.dirty.then(Instant::now);
                                state.active_match = 0;
                                state.status_msg = format!("Replaced {count} match(es)");
                            }
                        }
                    }
                });
            }
        });
}
