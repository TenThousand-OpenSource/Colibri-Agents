//! Unified Send button with embedded real-telemetry circular Context Remaining Ring Gauge.

use crate::views::theme::{accent_amber, accent_emerald, accent_indigo, accent_rose, bg_card};
use egui::{Color32, CornerRadius, Stroke, Ui};

#[derive(Debug, Clone, Copy)]
pub struct ContextBudget {
    pub used_tokens: u64,
    pub limit_tokens: u64,
    pub remaining_tokens: u64,
    pub remaining_frac: f32,
    pub remaining_pct: f32,
    pub used_pct: f32,
}

pub fn compute_context_budget(used_tokens: u64, limit_tokens: u64) -> ContextBudget {
    let limit = limit_tokens.max(1);
    let remaining_tokens = limit.saturating_sub(used_tokens);
    let remaining_frac = (remaining_tokens as f32 / limit as f32).clamp(0.0, 1.0);
    let remaining_pct = remaining_frac * 100.0;
    let used_pct = (100.0 - remaining_pct).clamp(0.0, 100.0);
    ContextBudget {
        used_tokens,
        limit_tokens: limit,
        remaining_tokens,
        remaining_frac,
        remaining_pct,
        used_pct,
    }
}

/// Paints the circular context-remaining ring gauge centered at `center` with radius `r`.
fn paint_context_ring(
    ui: &Ui,
    center: egui::Pos2,
    r: f32,
    budget: ContextBudget,
    hovered: bool,
    busy: bool,
    backing_disc: Option<Color32>,
) {
    let core_bg = backing_disc.unwrap_or(bg_card());
    let painter = ui.painter();
    let color = if budget.remaining_pct > 40.0 {
        accent_emerald()
    } else if budget.remaining_pct > 15.0 {
        accent_amber()
    } else {
        accent_rose()
    };

    if let Some(disc) = backing_disc {
        painter.circle_filled(center, r + 2.2, disc);
    }

    let track_bg = Color32::from_rgba_unmultiplied(148, 163, 184, 28);
    let track_ring = Color32::from_rgba_unmultiplied(148, 163, 184, 82);
    painter.circle_filled(center, r, track_bg);
    painter.circle_stroke(center, r, Stroke::new(2.0_f32, track_ring));

    if budget.remaining_frac > 0.004 {
        let segments = ((budget.remaining_frac * 44.0).ceil() as usize).max(2);
        let start_angle = -std::f32::consts::FRAC_PI_2;
        let sweep = budget.remaining_frac * std::f32::consts::TAU;

        let mut arc_pts = Vec::with_capacity(segments + 1);
        for i in 0..=segments {
            let t = i as f32 / segments as f32;
            let angle = start_angle + sweep * t;
            arc_pts.push(center + egui::vec2(angle.cos() * r, angle.sin() * r));
        }

        let fill_alpha = if hovered { 105 } else { 68 };
        let fill_color = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), fill_alpha);
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(center, fill_color);
        for &p in &arc_pts {
            mesh.colored_vertex(p, fill_color);
        }
        for i in 0..segments {
            mesh.add_triangle(0, (i + 1) as u32, (i + 2) as u32);
        }
        painter.add(egui::Shape::mesh(mesh));
        painter.add(egui::Shape::line(arc_pts, Stroke::new(2.4_f32, color)));
    }

    if busy {
        let angle = (ui.input(|i| i.time) as f32) * 3.2 - std::f32::consts::FRAC_PI_2;
        let dot_pos = center + egui::vec2(angle.cos() * r, angle.sin() * r);
        painter.circle_filled(dot_pos, 2.0, Color32::WHITE);
        ui.ctx().request_repaint();
    }

    painter.circle_filled(center, (r * 0.34).max(2.6), core_bg);
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SendButtonOutcome {
    pub send_clicked: bool,
    pub compact_clicked: bool,
}

/// Renders the unified Send button, embedding the circular context-remaining ring ONLY when
/// the live model/server has reported real context limit and token usage (`budget = Some(...)`).
pub fn render_send_button_with_context_ring(
    ui: &mut Ui,
    budget: Option<ContextBudget>,
    can_send: bool,
    can_compact: bool,
    busy: bool,
) -> SendButtonOutcome {
    let show_ring = budget.is_some();
    let size = egui::vec2(if show_ring { 128.0 } else { 100.0 }, 34.0);
    let sense = if can_send || (show_ring && can_compact) {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, mut resp) = ui.allocate_exact_size(size, sense);
    if can_send {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }

    let hovered = resp.hovered();
    let pressed = can_send && resp.is_pointer_button_down_on();

    let (fill, stroke_col, text_col) = if !can_send {
        (
            crate::views::theme::bg_elevated(),
            crate::views::theme::border_strong(),
            crate::views::theme::text_muted(),
        )
    } else if pressed {
        (
            Color32::from_rgb(82, 86, 224),
            Color32::from_rgba_unmultiplied(199, 210, 254, 170),
            Color32::WHITE,
        )
    } else if hovered {
        (
            Color32::from_rgb(114, 118, 255),
            if busy {
                Color32::from_rgba_unmultiplied(245, 158, 11, 210)
            } else {
                Color32::from_rgba_unmultiplied(199, 210, 254, 175)
            },
            Color32::WHITE,
        )
    } else if busy {
        (
            Color32::from_rgb(86, 90, 226),
            Color32::from_rgba_unmultiplied(245, 158, 11, 150),
            Color32::WHITE,
        )
    } else {
        (
            accent_indigo(),
            Color32::from_rgba_unmultiplied(165, 180, 252, 110),
            Color32::WHITE,
        )
    };

    let rounding = CornerRadius::same(8);
    let painter = ui.painter();
    painter.rect(rect, rounding, fill, Stroke::new(1.0_f32, stroke_col), egui::StrokeKind::Inside);

    let font_id = egui::FontId::proportional(12.5);
    let galley = painter.layout_no_wrap("Отправить".to_string(), font_id, text_col);

    if let Some(b) = budget {
        let ring_center = egui::pos2(rect.min.x + 19.0, rect.center().y);
        let disc_bg = if crate::views::theme::is_dark() {
            Color32::from_rgb(18, 22, 36)
        } else {
            Color32::from_rgb(30, 41, 59)
        };
        paint_context_ring(ui, ring_center, 8.0, b, hovered, busy, Some(disc_bg));
        let text_x = (ring_center.x + 13.5 + ((rect.max.x - 8.0) - (ring_center.x + 13.5) - galley.size().x) * 0.5)
            .max(ring_center.x + 12.5);
        let text_pos = egui::pos2(text_x, rect.center().y - galley.size().y * 0.5);
        painter.galley(text_pos, galley, text_col);
    } else {
        let text_pos = egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, text_col);
    }

    let mut tip = if busy {
        "Агенты работают — сообщение автоматически попадёт в очередь (Cmd+Enter).\nНажмите `↑ Send Now` в очереди, чтобы запустить сразу.".to_string()
    } else {
        "Отправить сообщение (Cmd+Enter)".to_string()
    };
    if let Some(b) = budget {
        tip.push_str(&format!(
            "\n\nДоступно контекста: {:.0}% ({:.1}k / {:.1}k tok)\nИспользовано: {:.0}% ({:.1}k tok)",
            b.remaining_pct,
            b.remaining_tokens as f32 / 1000.0,
            b.limit_tokens as f32 / 1000.0,
            b.used_pct,
            b.used_tokens as f32 / 1000.0,
        ));
        if can_compact {
            tip.push_str("\nПравый клик (ПКМ) — сжать историю (Compact)");
        }
    }
    let resp = resp.on_hover_text(tip);

    SendButtonOutcome {
        send_clicked: can_send && resp.clicked(),
        compact_clicked: show_ring && can_compact && resp.secondary_clicked(),
    }
}
