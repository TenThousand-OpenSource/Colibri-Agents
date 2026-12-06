use egui::{Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use std::collections::VecDeque;

pub const BG_CANVAS: Color32 = Color32::from_rgb(10, 13, 20);
pub const BG_PANEL: Color32 = Color32::from_rgb(15, 19, 30);
pub const BG_CARD: Color32 = Color32::from_rgb(22, 27, 41);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(30, 37, 56);
pub const BG_CODE: Color32 = Color32::from_rgb(12, 16, 26);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(38, 47, 69);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(59, 73, 107);

pub const ACCENT_INDIGO: Color32 = Color32::from_rgb(108, 114, 255);
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 189, 248);
pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(16, 185, 129);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(245, 158, 11);
pub const ACCENT_ROSE: Color32 = Color32::from_rgb(244, 63, 94);
pub const ACCENT_VIOLET: Color32 = Color32::from_rgb(167, 139, 250);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(184, 196, 214);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(118, 132, 158);

pub fn apply_colibri_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.dark_mode = true;
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_CANVAS;
    visuals.faint_bg_color = Color32::from_rgb(19, 24, 37);
    visuals.code_bg_color = BG_CODE;

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_CARD;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(41, 50, 74);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(35, 43, 64);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_INDIGO);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = ACCENT_INDIGO;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_CYAN);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(108, 114, 255, 72);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_INDIGO);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.window_corner_radius = CornerRadius::same(12);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.window_margin = egui::Margin::same(12);
    ctx.set_style(style);
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(10))
}

pub fn code_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_CODE)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(8))
}

pub fn pill_badge(ui: &mut Ui, label: &str, accent: Color32) {
    let fill = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 34);
    let border = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 120);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(11.0), accent);
    let size = Vec2::new(galley.size().x + 16.0, (galley.size().y + 5.0).max(20.0));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(10),
        fill,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        accent,
    );
}

pub fn status_dot(ui: &mut Ui, color: Color32, active: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    if active {
        let pulse = ((ui.input(|i| i.time) * 3.5).sin() * 0.5 + 0.5) as f32;
        let glow = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (40.0 + pulse * 80.0) as u8);
        painter.circle_filled(center, 4.5 + pulse * 1.8, glow);
    }
    painter.circle_filled(center, 3.5, color);
}

pub fn sparkline_chart(
    ui: &mut Ui,
    title: &str,
    current_text: &str,
    values: &VecDeque<f32>,
    accent: Color32,
    fixed_max: Option<f32>,
    height: f32,
) {
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(12.0).color(TEXT_MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(current_text).size(13.0).strong().color(accent));
            });
        });
        ui.add_space(4.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(6), BG_CODE);

        for frac in [0.25, 0.5, 0.75] {
            let y = rect.bottom() - rect.height() * frac;
            painter.line_segment(
                [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(148, 163, 184, 30)),
            );
        }
        if values.len() < 2 {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "sampling...", FontId::proportional(11.0), TEXT_MUTED);
            return;
        }
        let max_val = fixed_max
            .unwrap_or_else(|| values.iter().copied().fold(1.0_f32, f32::max).max(1.0) * 1.15)
            .max(1.0);
        let n = values.len();
        let pts: Vec<Pos2> = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let x = rect.left() + (i as f32 / (n - 1) as f32) * rect.width();
                let y = rect.bottom() - (*v / max_val).clamp(0.0, 1.0) * (rect.height() - 6.0) - 3.0;
                Pos2::new(x, y)
            })
            .collect();

        let fill = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 36);
        for pair in pts.windows(2) {
            painter.add(egui::Shape::convex_polygon(
                vec![pair[0], pair[1], Pos2::new(pair[1].x, rect.bottom()), Pos2::new(pair[0].x, rect.bottom())],
                fill,
                Stroke::NONE,
            ));
        }
        painter.add(egui::Shape::line(pts, Stroke::new(2.0_f32, accent)));
    });
}

pub fn render_diff_block(ui: &mut Ui, diff: &str) {
    code_frame().show(ui, |ui| {
        egui::ScrollArea::horizontal().max_height(240.0).show(ui, |ui| {
            for line in diff.lines().take(200) {
                let (bg, fg) = if line.starts_with('+') && !line.starts_with("+++") {
                    (Color32::from_rgba_unmultiplied(16, 185, 129, 28), Color32::from_rgb(134, 239, 172))
                } else if line.starts_with('-') && !line.starts_with("---") {
                    (Color32::from_rgba_unmultiplied(244, 63, 94, 28), Color32::from_rgb(253, 164, 175))
                } else if line.starts_with("@@") {
                    (Color32::from_rgba_unmultiplied(56, 189, 248, 22), ACCENT_CYAN)
                } else {
                    (Color32::TRANSPARENT, TEXT_SECONDARY)
                };
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(320.0), 16.0), Sense::hover());
                if bg != Color32::TRANSPARENT {
                    ui.painter().rect_filled(rect, 2.0, bg);
                }
                ui.painter().text(Pos2::new(rect.left() + 4.0, rect.center().y), egui::Align2::LEFT_CENTER, line, FontId::monospace(11.5), fg);
            }
        });
    });
}

pub fn render_markdown(ui: &mut Ui, text: &str) {
    let mut in_code = false;
    let mut lang = String::new();
    let mut code_buf = String::new();
    let mut para_buf = String::new();

    let flush = |ui: &mut Ui, buf: &mut String| {
        for line in buf.trim().lines() {
            if let Some(h) = line.strip_prefix("### ") {
                ui.label(RichText::new(h).size(14.5).strong().color(ACCENT_CYAN));
            } else if let Some(h) = line.strip_prefix("## ") {
                ui.label(RichText::new(h).size(15.5).strong().color(TEXT_PRIMARY));
            } else if let Some(h) = line.strip_prefix("# ") {
                ui.label(RichText::new(h).size(17.0).strong().color(TEXT_PRIMARY));
            } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("•").color(ACCENT_INDIGO).strong());
                    ui.label(RichText::new(item).size(13.5).color(TEXT_PRIMARY));
                });
            } else {
                ui.label(RichText::new(line).size(13.5).color(TEXT_PRIMARY));
            }
        }
        buf.clear();
    };

    for line in text.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("```") {
            if !in_code {
                flush(ui, &mut para_buf);
                in_code = true;
                lang = rest.trim().to_string();
                code_buf.clear();
            } else {
                render_code_card(ui, &lang, &code_buf);
                in_code = false;
                lang.clear();
                code_buf.clear();
            }
        } else if in_code {
            code_buf.push_str(line);
            code_buf.push('\n');
        } else {
            para_buf.push_str(line);
            para_buf.push('\n');
        }
    }
    if in_code && !code_buf.is_empty() {
        render_code_card(ui, &lang, &code_buf);
    } else {
        flush(ui, &mut para_buf);
    }
}

fn render_code_card(ui: &mut Ui, lang: &str, code: &str) {
    ui.add_space(4.0);
    code_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(if lang.is_empty() { "code" } else { lang }).size(11.0).monospace().color(ACCENT_CYAN));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(code.to_string());
                }
            });
        });
        ui.separator();
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.add(egui::Label::new(
                RichText::new(code.trim_end_matches('\n')).monospace().size(12.2).color(Color32::from_rgb(219, 234, 254)),
            ).selectable(true));
        });
    });
    ui.add_space(4.0);
}

pub fn progress_bar(ui: &mut Ui, fraction: f32, accent: Color32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let r = CornerRadius::same((height / 2.0) as u8);
    ui.painter().rect_filled(rect, r, BG_CODE);
    ui.painter().rect_filled(Rect::from_min_size(rect.min, Vec2::new(rect.width() * fraction.clamp(0.0, 1.0), rect.height())), r, accent);
}
