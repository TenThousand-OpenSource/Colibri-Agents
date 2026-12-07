//! Left sidebar: clickable multi-chat list, on-demand specialist team list, and full IDE Workspace Explorer.

pub mod explorer;
mod sections;

pub use explorer::{
    ExplorerAction, WorkspaceExplorerState, copy_external_path_into_workspace, create_workspace_dir,
    create_workspace_file, delete_workspace_path, list_dir_entries, rename_workspace_path,
};

use crate::app::ColibriAgentApp;
use crate::views::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet, bg_card,
    border_subtle,
};
use colibri_ide_agent::{ChatSession, Department};
use egui::{Color32, CornerRadius, RichText, Stroke};
use std::collections::HashSet;
use std::path::PathBuf;

pub(super) fn dept_color(dept: Department) -> Color32 {
    match dept {
        Department::Coordination => accent_indigo(),
        Department::Product => accent_amber(),
        Department::Design => accent_violet(),
        Department::Engineering => accent_cyan(),
        Department::QualityOps => accent_emerald(),
        Department::Marketing => accent_rose(),
    }
}

pub(super) fn card_label(ui: &mut egui::Ui, text: RichText) {
    ui.add(egui::Label::new(text).selectable(false));
}

pub(super) struct ClickableCardConfig<'a> {
    pub selected: bool,
    pub selected_fill: Color32,
    pub selected_stroke: Color32,
    pub hover_stroke: Color32,
    pub interactive: bool,
    pub tooltip: Option<&'a str>,
    pub margin: egui::Margin,
    pub default_height: f32,
}

/// Renders a card whose entire area is clickable, while keeping child buttons
/// (`×`, `✏`, `▶`, `TextEdit`) fully interactive on top without stealing clicks.
pub(super) fn clickable_card(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    cfg: ClickableCardConfig<'_>,
    add_contents: impl FnOnce(&mut egui::Ui, &mut bool),
) -> (bool, bool) {
    let card_id = ui.make_persistent_id(id_salt);
    let height_id = card_id.with("h");
    let prev_height = ui.ctx().data(|d| d.get_temp::<f32>(height_id));
    let pred_height = prev_height.unwrap_or(cfg.default_height);
    let pred_rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), pred_height));

    let bg_resp = if cfg.interactive {
        let mut r = ui
            .interact(pred_rect, card_id, egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Some(tip) = cfg.tooltip {
            r = r.on_hover_text(tip);
        }
        Some(r)
    } else {
        None
    };

    let hovered = bg_resp
        .as_ref()
        .is_some_and(|r| r.hovered() || r.contains_pointer());

    let fill = if cfg.selected {
        cfg.selected_fill
    } else if hovered {
        crate::views::theme::bg_hover()
    } else {
        bg_card()
    };
    let stroke_color = if cfg.selected {
        cfg.selected_stroke
    } else if hovered {
        cfg.hover_stroke
    } else {
        border_subtle()
    };

    let mut child_clicked = false;
    let frame_resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, stroke_color))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(cfg.margin)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui, &mut child_clicked);
        })
        .response;

    let actual_height = frame_resp.rect.height();
    if prev_height.is_none_or(|h| (h - actual_height).abs() > 0.5) {
        ui.ctx().data_mut(|d| d.insert_temp(height_id, actual_height));
        if prev_height.is_none() {
            ui.ctx().request_repaint();
        }
    }

    if child_clicked {
        return (false, false);
    }
    match bg_resp {
        Some(r) => {
            let dbl = r.double_clicked();
            let clk = !dbl && r.clicked();
            (clk, dbl)
        }
        None => (false, false),
    }
}

pub fn render_left_sidebar(
    app: &mut ColibriAgentApp,
    ctx: &egui::Context,
    chats: &[ChatSession],
    current_model_id: &str,
) {
    let mut deferred = sections::SidebarDeferred::default();
    let mut explorer_action: Option<ExplorerAction> = None;

    egui::SidePanel::left("left_sidebar")
        .resizable(true)
        .default_width(270.0)
        .min_width(220.0)
        .max_width(400.0)
        .show(ctx, |ui| {
            sections::render_chats_section(app, ui, chats, current_model_id, &mut deferred);
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);

            if let Some(chat_sess) = chats.iter().find(|c| c.id == app.selected_chat_id) {
                sections::render_agents_section(app, ui, chat_sess, &mut deferred);
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);

            let ws = app.workspace.clone();
            let open_file = app.editor.active_tab().map(|t| t.path.clone());
            let dirty_files: HashSet<PathBuf> = app
                .editor
                .open_files
                .iter()
                .filter(|t| t.dirty)
                .map(|t| t.path.clone())
                .collect();
            explorer_action = explorer::render_workspace_explorer(
                ui,
                "sidebar_ws_explorer",
                ws.as_deref(),
                &mut app.explorer,
                open_file.as_deref(),
                &dirty_files,
            );
        });

    if let Some((cid, new_name)) = deferred.commit_rename {
        app.fleet.rename_chat(&cid, new_name, true);
        app.renaming_chat_id = None;
    } else if deferred.cancel_rename {
        app.renaming_chat_id = None;
    }

    if let Some((cid, aid)) = deferred.resume_agent_req
        && let Some(c) = chats.iter().find(|x| x.id == cid)
    {
        let shared = app.shared.lock().unwrap().clone();
        let settings = crate::layout::make_run_settings(app, c, &shared);
        app.fleet.resume_agent(app.rt.handle(), cid, aid, settings);
    } else if let Some(cid) = deferred.resume_all_chat
        && let Some(c) = chats.iter().find(|x| x.id == cid)
    {
        let shared = app.shared.lock().unwrap().clone();
        let settings = crate::layout::make_run_settings(app, c, &shared);
        app.fleet.resume_interrupted_in_chat(app.rt.handle(), &cid, settings);
    }

    if let Some(cid) = deferred.delete_chat {
        app.delete_chat(&cid);
    } else if let Some(cid) = deferred.switch_chat {
        app.switch_to_chat(cid);
    }

    if let Some(act) = explorer_action {
        app.handle_explorer_action(act);
    }
}
