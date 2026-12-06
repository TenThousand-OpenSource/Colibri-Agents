//! Left `+` menu button inside the unified composer pill:
//! Attach documents/images, Web Research On/Off, Reasoning On/Off, and collapsible Skills panel.

use super::skills_dropdown::render_skills_filter_panel;
use crate::views::chat::ChatAction;
use crate::views::theme::{
    ACCENT_CYAN, ACCENT_EMERALD, ACCENT_INDIGO, ACCENT_VIOLET, BG_ELEVATED, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY,
};
use colibri_ide_core::ThinkingMode;
use colibri_ide_runtime::skills::Skill;
use egui::{Color32, CornerRadius, Stroke, Ui};

#[allow(clippy::too_many_arguments)]
pub fn render_composer_plus_menu(
    ui: &mut Ui,
    base_id: egui::Id,
    chat_title: &str,
    skills: &[Skill],
    attachments_count: usize,
    web_research: &mut bool,
    current_thinking: ThinkingMode,
    last_reasoning_mode: ThinkingMode,
    prompt_draft: &mut String,
) -> Option<ChatAction> {
    let mut action = None;
    let popup_id = base_id.with("plus_popup");
    let skills_open_id = base_id.with("plus_skills_open");
    let is_open = ui.memory(|m| m.is_popup_open(popup_id));
    let reasoning_on = current_thinking != ThinkingMode::Off;
    let has_active_opts = *web_research || attachments_count > 0;

    let size = egui::vec2(34.0, 34.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let resp = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Attach files/images, toggle Web Research & Reasoning, manage Skills");

    let fill = if is_open {
        Color32::from_rgba_unmultiplied(ACCENT_INDIGO.r(), ACCENT_INDIGO.g(), ACCENT_INDIGO.b(), 46)
    } else if resp.hovered() {
        Color32::from_rgb(44, 50, 76)
    } else {
        Color32::from_rgb(24, 30, 48)
    };
    let stroke_col = if is_open {
        ACCENT_INDIGO
    } else if *web_research {
        ACCENT_EMERALD
    } else if resp.hovered() {
        Color32::from_rgb(90, 98, 138)
    } else {
        Color32::from_rgb(44, 52, 78)
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(8),
        fill,
        Stroke::new(1.0_f32, stroke_col),
        egui::StrokeKind::Inside,
    );

    let c = rect.center();
    let arm = 5.2_f32;
    let icon_col = if is_open || resp.hovered() { Color32::WHITE } else { TEXT_PRIMARY };
    painter.line_segment([egui::pos2(c.x - arm, c.y), egui::pos2(c.x + arm, c.y)], Stroke::new(1.7_f32, icon_col));
    painter.line_segment([egui::pos2(c.x, c.y - arm), egui::pos2(c.x, c.y + arm)], Stroke::new(1.7_f32, icon_col));

    if has_active_opts {
        let dot_col = if *web_research { ACCENT_EMERALD } else { ACCENT_CYAN };
        painter.circle_filled(egui::pos2(rect.max.x - 6.0, rect.min.y + 6.0), 3.0, dot_col);
    }

    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    let enabled_skills = skills.iter().filter(|s| s.enabled).count();
    let total_skills = skills.len();

    egui::popup_above_or_below_widget(
        ui,
        popup_id,
        &resp,
        egui::AboveOrBelow::Above,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(300.0);
            ui.set_max_width(360.0);

            // 1. Attach a document / image
            let attach_right = if attachments_count > 0 {
                format!("{attachments_count} attached")
            } else {
                "Images, code, text".to_string()
            };
            let attach_right_col = if attachments_count > 0 { ACCENT_CYAN } else { TEXT_MUTED };
            if plus_menu_row(ui, "attach", "Attach a document", None, &attach_right, attach_right_col, None) {
                action = Some(ChatAction::PickAttachments);
                ui.memory_mut(|m| m.close_popup());
            }

            ui.add_space(3.0);
            ui.separator();
            ui.add_space(3.0);

            // 2. Web Research On/Off
            let (web_lbl, web_col) = if *web_research { ("On", ACCENT_EMERALD) } else { ("Off", TEXT_MUTED) };
            if plus_menu_row(ui, "web", "Web Research", None, web_lbl, web_col, None) {
                *web_research = !*web_research;
            }

            // 3. Reasoning On/Off (synced directly with ThinkingMode)
            let (reas_lbl, reas_col) = if reasoning_on {
                (format!("On ({})", current_thinking.label()), ACCENT_EMERALD)
            } else {
                ("Off".to_string(), TEXT_MUTED)
            };
            if plus_menu_row(ui, "reasoning", "Reasoning", None, &reas_lbl, reas_col, None) {
                let next_mode = if reasoning_on {
                    ThinkingMode::Off
                } else if last_reasoning_mode == ThinkingMode::Off {
                    ThinkingMode::High
                } else {
                    last_reasoning_mode
                };
                action = Some(ChatAction::SetThinking(next_mode));
            }

            ui.add_space(3.0);
            ui.separator();
            ui.add_space(3.0);

            // 4. Skills (collapsible inline list with `N Strict` badge)
            let strict_names: Vec<&str> = skills
                .iter()
                .filter(|s| s.enabled && s.strict)
                .map(|s| s.name.as_str())
                .collect();
            let strict_badge_text = (!strict_names.is_empty()).then(|| format!("{} Strict", strict_names.len()));
            let strict_tip = (!strict_names.is_empty()).then(|| {
                format!("Strict skills enabled:\n• {}", strict_names.join("\n• "))
            });
            let mut skills_open = ui.data_mut(|d| d.get_temp::<bool>(skills_open_id).unwrap_or(false));
            let sk_right = format!("{enabled_skills}/{total_skills} {}", if skills_open { "v" } else { ">" });
            if plus_menu_row(
                ui,
                "skills",
                "Skills",
                strict_badge_text.as_deref().map(|t| (t, ACCENT_EMERALD)),
                &sk_right,
                ACCENT_VIOLET,
                strict_tip.as_deref(),
            ) {
                skills_open = !skills_open;
                ui.data_mut(|d| d.insert_temp(skills_open_id, skills_open));
            }

            if skills_open {
                ui.add_space(4.0);
                if let Some(a) = render_skills_filter_panel(
                    ui,
                    base_id.with("plus_sk"),
                    chat_title,
                    skills,
                    Some(prompt_draft),
                    false,
                    210.0,
                ) {
                    action = Some(a);
                }
            }
        },
    );

    action
}

fn plus_menu_row(
    ui: &mut Ui,
    icon_kind: &str,
    title: &str,
    badge: Option<(&str, Color32)>,
    right_text: &str,
    right_color: Color32,
    hover_tip: Option<&str>,
) -> bool {
    let desired = egui::vec2(ui.available_width().max(260.0), 34.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let mut resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if let Some(tip) = hover_tip {
        resp = resp.on_hover_text(tip);
    }
    let painter = ui.painter();

    if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(7), BG_ELEVATED);
    }

    let ic = egui::pos2(rect.min.x + 16.0, rect.center().y);
    let ic_col = if resp.hovered() { Color32::WHITE } else { TEXT_SECONDARY };
    match icon_kind {
        "attach" => {
            let doc = egui::Rect::from_center_size(ic, egui::vec2(11.0, 14.0));
            painter.rect_stroke(doc, CornerRadius::same(2), Stroke::new(1.3_f32, ic_col), egui::StrokeKind::Inside);
            painter.line_segment(
                [egui::pos2(doc.min.x + 2.5, doc.center().y - 1.5), egui::pos2(doc.max.x - 2.5, doc.center().y - 1.5)],
                Stroke::new(1.1_f32, ic_col),
            );
            painter.line_segment(
                [egui::pos2(doc.min.x + 2.5, doc.center().y + 2.0), egui::pos2(doc.max.x - 3.5, doc.center().y + 2.0)],
                Stroke::new(1.1_f32, ic_col),
            );
        }
        "web" => {
            let lens = egui::pos2(ic.x - 1.5, ic.y - 1.5);
            painter.circle_stroke(lens, 5.0, Stroke::new(1.4_f32, ic_col));
            painter.line_segment(
                [egui::pos2(lens.x + 3.6, lens.y + 3.6), egui::pos2(ic.x + 5.5, ic.y + 5.5)],
                Stroke::new(1.5_f32, ic_col),
            );
        }
        "reasoning" => {
            let bulb = egui::pos2(ic.x, ic.y - 1.5);
            painter.circle_stroke(bulb, 4.8, Stroke::new(1.4_f32, ic_col));
            painter.line_segment(
                [egui::pos2(ic.x - 2.5, ic.y + 5.2), egui::pos2(ic.x + 2.5, ic.y + 5.2)],
                Stroke::new(1.4_f32, ic_col),
            );
        }
        _ => {
            painter.line_segment([egui::pos2(ic.x - 5.5, ic.y), egui::pos2(ic.x + 5.5, ic.y)], Stroke::new(1.4_f32, ACCENT_VIOLET));
            painter.line_segment([egui::pos2(ic.x, ic.y - 5.5), egui::pos2(ic.x, ic.y + 5.5)], Stroke::new(1.4_f32, ACCENT_VIOLET));
        }
    }

    let title_galley = painter.layout_no_wrap(
        title.to_string(),
        egui::FontId::proportional(13.0),
        if resp.hovered() { Color32::WHITE } else { TEXT_PRIMARY },
    );
    let title_w = title_galley.size().x;
    painter.galley(
        egui::pos2(rect.min.x + 34.0, rect.center().y - title_galley.size().y * 0.5),
        title_galley,
        TEXT_PRIMARY,
    );

    if let Some((badge_txt, badge_col)) = badge {
        let bg = Color32::from_rgba_unmultiplied(badge_col.r(), badge_col.g(), badge_col.b(), 36);
        let b_galley = painter.layout_no_wrap(
            badge_txt.to_string(),
            egui::FontId::proportional(10.5),
            badge_col,
        );
        let bw = b_galley.size().x + 12.0;
        let bh = 18.0_f32;
        let bx = rect.min.x + 34.0 + title_w + 8.0;
        let b_rect = egui::Rect::from_min_size(egui::pos2(bx, rect.center().y - bh * 0.5), egui::vec2(bw, bh));
        painter.rect(b_rect, CornerRadius::same(9), bg, Stroke::new(1.0_f32, badge_col), egui::StrokeKind::Inside);
        painter.galley(
            egui::pos2(b_rect.center().x - b_galley.size().x * 0.5, b_rect.center().y - b_galley.size().y * 0.5),
            b_galley,
            badge_col,
        );
    }

    let right_galley = painter.layout_no_wrap(
        right_text.to_string(),
        egui::FontId::proportional(11.8),
        right_color,
    );
    painter.galley(
        egui::pos2(rect.max.x - 10.0 - right_galley.size().x, rect.center().y - right_galley.size().y * 0.5),
        right_galley,
        right_color,
    );

    resp.clicked()
}
