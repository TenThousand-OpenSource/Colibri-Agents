use crate::app::{ColibriAgentApp, InspectorTab};
use crate::views::editor;
use crate::views::git;
use crate::views::screen::{self, ScreenViewAction};
use crate::views::theme::{
    self, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_INDIGO, ACCENT_ROSE, ACCENT_VIOLET,
    BG_CARD, BG_ELEVATED, BORDER_SUBTLE, TEXT_MUTED, TEXT_SECONDARY,
};
use colibri_ide_agent::{DiffReviewMode, DiffReviewStatus};
use colibri_ide_runtime::monitor::SystemSnapshot;
use egui::{Color32, CornerRadius, RichText, Stroke};

pub fn render_right_inspector(app: &mut ColibriAgentApp, ctx: &egui::Context, sys: &SystemSnapshot) {
    if !app.show_inspector {
        return;
    }

    // Pull any completed AI commit message suggestion into the draft cleanly
    if let Some(suggested) = app.shared.lock().unwrap().ai_commit_suggestion.take() {
        app.git_commit_draft = suggested;
    }

    egui::SidePanel::right("right_inspector")
        .resizable(true)
        .default_width(320.0)
        .min_width(245.0)
        .max_width(560.0)
        .show(ctx, |ui| {
            let diffs = app.fleet.modified_files_for_chat(&app.selected_chat_id);
            let pending_reviews = diffs
                .iter()
                .filter(|d| d.review_status == DiffReviewStatus::PendingReview)
                .count();
            let git_snap = app.shared.lock().unwrap().git.clone();
            let diffs_lbl = if pending_reviews > 0 {
                format!("± Diffs ({pending_reviews}!)")
            } else {
                format!("± Diffs ({})", diffs.len())
            };
            let git_lbl = if git_snap.is_repo && !git_snap.entries.is_empty() {
                format!("🌿 Git ({})", git_snap.entries.len())
            } else {
                "🌿 Git".to_string()
            };

            ui.horizontal_wrapped(|ui| {
                for (tab, lbl) in [
                    (InspectorTab::FileViewer, "📄 File".to_string()),
                    (InspectorTab::Diffs, diffs_lbl),
                    (InspectorTab::Git, git_lbl),
                    (InspectorTab::MiniScreen, "🖥 Screen".to_string()),
                    (InspectorTab::Telemetry, "⚡ HUD".to_string()),
                ] {
                    let active = app.inspector_tab == tab;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(lbl)
                                    .size(11.2)
                                    .color(if active { Color32::WHITE } else { TEXT_SECONDARY }),
                            )
                            .fill(if active { ACCENT_INDIGO } else { BG_ELEVATED }),
                        )
                        .clicked()
                    {
                        app.inspector_tab = tab;
                        if tab == InspectorTab::Git {
                            app.refresh_git_status();
                        }
                    }
                }
            });
            ui.separator();

            match app.inspector_tab {
                InspectorTab::FileViewer => {
                    let ws = app.workspace.clone();
                    if let Some(act) = editor::render_compact_editor(ui, &mut app.editor, ws.as_deref()) {
                        app.handle_editor_action(act);
                    }
                }
                InspectorTab::Diffs => render_diffs_review_tab(app, ui, &diffs, pending_reviews),
                InspectorTab::Git => {
                    let ws = app.workspace.clone();
                    if let Some(act) = git::render_git_panel(ui, ws.as_deref(), &git_snap, &mut app.git_commit_draft) {
                        app.handle_git_action(act);
                    }
                }
                InspectorTab::MiniScreen => {
                    if let Some(ScreenViewAction::CaptureOnce) = screen::render_mini_screen_preview(ui, &app.screen, &mut app.screen_cache) {
                        let scr = app.screen.clone();
                        app.rt.spawn(async move { let _ = scr.capture_once(None).await; });
                    }
                }
                InspectorTab::Telemetry => {
                    theme::sparkline_chart(ui, "CPU %", &format!("{:.1}%", sys.cpu_usage), &sys.cpu_history, ACCENT_AMBER, Some(100.0), 68.0);
                    ui.add_space(6.0);
                    theme::sparkline_chart(ui, "RAM %", &format!("{:.1}/{:.0} GB", sys.ram_used_gb, sys.ram_total_gb), &sys.ram_history, ACCENT_VIOLET, Some(100.0), 68.0);
                    ui.add_space(6.0);
                    theme::sparkline_chart(ui, "TOK/S", &format!("{:.1}", sys.active_tps), &sys.tps_history, ACCENT_CYAN, None, 68.0);
                }
            }
        });
}

fn render_diffs_review_tab(
    app: &mut ColibriAgentApp,
    ui: &mut egui::Ui,
    diffs: &[colibri_ide_agent::ModifiedFileRecord],
    pending_reviews: usize,
) {
    let cur_mode = app
        .fleet
        .get_chat(&app.selected_chat_id)
        .map(|c| c.diff_review_mode)
        .unwrap_or_default();

    // Auto / Partial / Manual Review Policy Selector
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Review:").size(11.0).color(TEXT_MUTED));
        for mode in [DiffReviewMode::Auto, DiffReviewMode::Partial, DiffReviewMode::Manual] {
            let active = cur_mode == mode;
            let fill = if active {
                match mode {
                    DiffReviewMode::Auto => ACCENT_EMERALD,
                    DiffReviewMode::Partial => ACCENT_AMBER,
                    DiffReviewMode::Manual => ACCENT_INDIGO,
                }
            } else {
                BG_ELEVATED
            };
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(mode.label())
                            .size(10.8)
                            .strong()
                            .color(if active { Color32::WHITE } else { TEXT_SECONDARY }),
                    )
                    .fill(fill)
                    .corner_radius(CornerRadius::same(6)),
                )
                .on_hover_text(mode.description())
                .clicked()
            {
                app.fleet.set_diff_review_mode(&app.selected_chat_id, mode);
            }
        }
        if pending_reviews > 0
            && ui
                .add(
                    egui::Button::new(RichText::new(format!("✓ Keep All ({pending_reviews})")).size(10.5).color(Color32::WHITE))
                        .fill(ACCENT_EMERALD)
                        .corner_radius(CornerRadius::same(6)),
                )
                .clicked()
        {
            app.fleet.accept_all_modified_files(&app.selected_chat_id);
        }
    });
    ui.add_space(4.0);

    if diffs.is_empty() {
        ui.label(RichText::new("No files modified by agents yet.").size(12.0).color(TEXT_MUTED));
        return;
    }

    let mut accept_id: Option<String> = None;
    let mut revert_id: Option<String> = None;
    let mut open_file: Option<std::path::PathBuf> = None;

    egui::ScrollArea::vertical().id_salt("insp_diffs").show(ui, |ui| {
        for rec in diffs.iter().rev() {
            let status_col = match rec.review_status {
                DiffReviewStatus::AutoAccepted | DiffReviewStatus::Accepted => ACCENT_EMERALD,
                DiffReviewStatus::PendingReview => ACCENT_AMBER,
                DiffReviewStatus::Reverted => ACCENT_ROSE,
            };
            egui::Frame::new()
                .fill(BG_CARD)
                .stroke(Stroke::new(
                    1.0_f32,
                    if rec.review_status == DiffReviewStatus::PendingReview {
                        ACCENT_AMBER
                    } else {
                        BORDER_SUBTLE
                    },
                ))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let fname = rec.path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                        if ui
                            .add(egui::Button::new(RichText::new(fname).strong().size(12.0).color(ACCENT_CYAN)).frame(false))
                            .on_hover_text(format!("Open {} in editor", rec.path.display()))
                            .clicked()
                        {
                            open_file = Some(rec.path.clone());
                        }
                        theme::pill_badge(ui, &rec.agent_role, ACCENT_VIOLET);
                        theme::pill_badge(ui, rec.review_status.label(), status_col);
                        if rec.added_lines > 0 || rec.removed_lines > 0 {
                            ui.label(
                                RichText::new(format!("+{} -{}", rec.added_lines, rec.removed_lines))
                                    .monospace()
                                    .size(10.0)
                                    .color(TEXT_MUTED),
                            );
                        }
                    });
                    if rec.review_status != DiffReviewStatus::Reverted && !rec.id.is_empty() {
                        ui.add_space(3.0);
                        ui.horizontal_wrapped(|ui| {
                            if rec.review_status == DiffReviewStatus::PendingReview
                                && ui
                                    .add(
                                        egui::Button::new(RichText::new("✓ Keep").size(10.5).color(Color32::WHITE))
                                            .fill(ACCENT_EMERALD),
                                    )
                                    .clicked()
                            {
                                accept_id = Some(rec.id.clone());
                            }
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("↩ Undo File").size(10.5).color(Color32::WHITE))
                                        .fill(ACCENT_ROSE),
                                )
                                .on_hover_text("Restore this single file to its pre-edit content")
                                .clicked()
                            {
                                revert_id = Some(rec.id.clone());
                            }
                        });
                    }
                    ui.add_space(4.0);
                    theme::render_diff_block(ui, &rec.diff);
                });
            ui.add_space(6.0);
        }
    });

    if let Some(id) = accept_id {
        app.fleet.accept_modified_file(&app.selected_chat_id, &id);
    }
    if let Some(id) = revert_id {
        match app.fleet.revert_modified_file(&app.selected_chat_id, &id) {
            Ok(restored_path) => {
                app.editor.reload_open_tabs_matching(&[restored_path]);
                app.refresh_git_status();
            }
            Err(e) => app.logs.error("review", e),
        }
    }
    if let Some(p) = open_file {
        app.open_file_in_inspector(p);
    }
}
