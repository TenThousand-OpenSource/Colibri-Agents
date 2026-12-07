//! Adaptive Dark & Light design system for Colibri Agents.
//!
//! Registers bespoke `egui::Visuals` for both `egui::Theme::Dark` and `egui::Theme::Light`,
//! syncs the active palette every frame with macOS / user `UiThemeMode`, and exposes fast
//! zero-allocation color accessors so every card, editor, badge, and diff looks crisp in both modes.

use colibri_ide_core::UiThemeMode;
use egui::{Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub bg_canvas: Color32,
    pub bg_panel: Color32,
    pub bg_card: Color32,
    pub bg_elevated: Color32,
    pub bg_code: Color32,
    pub bg_faint: Color32,
    pub bg_hover: Color32,
    pub bg_hover_weak: Color32,
    pub bg_user_bubble: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub accent_indigo: Color32,
    pub accent_cyan: Color32,
    pub accent_emerald: Color32,
    pub accent_amber: Color32,
    pub accent_rose: Color32,
    pub accent_violet: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub code_text: Color32,
    pub diff_add_fg: Color32,
    pub diff_del_fg: Color32,
}

const DARK_PALETTE: ThemePalette = ThemePalette {
    bg_canvas: Color32::from_rgb(10, 13, 20),
    bg_panel: Color32::from_rgb(15, 19, 30),
    bg_card: Color32::from_rgb(22, 27, 41),
    bg_elevated: Color32::from_rgb(30, 37, 56),
    bg_code: Color32::from_rgb(12, 16, 26),
    bg_faint: Color32::from_rgb(19, 24, 37),
    bg_hover: Color32::from_rgb(41, 50, 74),
    bg_hover_weak: Color32::from_rgb(35, 43, 64),
    bg_user_bubble: Color32::from_rgb(26, 33, 54),
    border_subtle: Color32::from_rgb(38, 47, 69),
    border_strong: Color32::from_rgb(59, 73, 107),
    accent_indigo: Color32::from_rgb(108, 114, 255),
    accent_cyan: Color32::from_rgb(56, 189, 248),
    accent_emerald: Color32::from_rgb(16, 185, 129),
    accent_amber: Color32::from_rgb(245, 158, 11),
    accent_rose: Color32::from_rgb(244, 63, 94),
    accent_violet: Color32::from_rgb(167, 139, 250),
    text_primary: Color32::from_rgb(241, 245, 249),
    text_secondary: Color32::from_rgb(184, 196, 214),
    text_muted: Color32::from_rgb(118, 132, 158),
    code_text: Color32::from_rgb(219, 234, 254),
    diff_add_fg: Color32::from_rgb(134, 239, 172),
    diff_del_fg: Color32::from_rgb(253, 164, 175),
};

const LIGHT_PALETTE: ThemePalette = ThemePalette {
    bg_canvas: Color32::from_rgb(244, 246, 250),
    bg_panel: Color32::from_rgb(248, 250, 252),
    bg_card: Color32::from_rgb(255, 255, 255),
    bg_elevated: Color32::from_rgb(236, 240, 247),
    bg_code: Color32::from_rgb(241, 245, 249),
    bg_faint: Color32::from_rgb(244, 247, 251),
    bg_hover: Color32::from_rgb(226, 232, 240),
    bg_hover_weak: Color32::from_rgb(233, 238, 246),
    bg_user_bubble: Color32::from_rgb(238, 242, 255),
    border_subtle: Color32::from_rgb(218, 224, 235),
    border_strong: Color32::from_rgb(182, 193, 212),
    accent_indigo: Color32::from_rgb(79, 70, 229),
    accent_cyan: Color32::from_rgb(2, 132, 199),
    accent_emerald: Color32::from_rgb(5, 150, 105),
    accent_amber: Color32::from_rgb(202, 110, 4),
    accent_rose: Color32::from_rgb(225, 29, 72),
    accent_violet: Color32::from_rgb(124, 58, 237),
    text_primary: Color32::from_rgb(15, 23, 42),
    text_secondary: Color32::from_rgb(51, 65, 85),
    text_muted: Color32::from_rgb(100, 116, 139),
    code_text: Color32::from_rgb(30, 41, 59),
    diff_add_fg: Color32::from_rgb(21, 128, 61),
    diff_del_fg: Color32::from_rgb(190, 18, 60),
};

static IS_DARK_MODE: AtomicBool = AtomicBool::new(true);

#[inline]
pub fn is_dark() -> bool {
    IS_DARK_MODE.load(Ordering::Relaxed)
}

#[inline]
pub fn palette() -> &'static ThemePalette {
    if is_dark() {
        &DARK_PALETTE
    } else {
        &LIGHT_PALETTE
    }
}

#[inline]
pub fn bg_canvas() -> Color32 { palette().bg_canvas }
#[inline]
pub fn bg_panel() -> Color32 { palette().bg_panel }
#[inline]
pub fn bg_card() -> Color32 { palette().bg_card }
#[inline]
pub fn bg_elevated() -> Color32 { palette().bg_elevated }
#[inline]
pub fn bg_code() -> Color32 { palette().bg_code }
#[inline]
pub fn bg_hover() -> Color32 { palette().bg_hover }
#[inline]
pub fn bg_user_bubble() -> Color32 { palette().bg_user_bubble }
#[inline]
pub fn border_subtle() -> Color32 { palette().border_subtle }
#[inline]
pub fn border_strong() -> Color32 { palette().border_strong }
#[inline]
pub fn accent_indigo() -> Color32 { palette().accent_indigo }
#[inline]
pub fn accent_cyan() -> Color32 { palette().accent_cyan }
#[inline]
pub fn accent_emerald() -> Color32 { palette().accent_emerald }
#[inline]
pub fn accent_amber() -> Color32 { palette().accent_amber }
#[inline]
pub fn accent_rose() -> Color32 { palette().accent_rose }
#[inline]
pub fn accent_violet() -> Color32 { palette().accent_violet }
#[inline]
pub fn text_primary() -> Color32 { palette().text_primary }
#[inline]
pub fn text_secondary() -> Color32 { palette().text_secondary }
#[inline]
pub fn text_muted() -> Color32 { palette().text_muted }

fn build_visuals(p: &ThemePalette, dark: bool) -> egui::Visuals {
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.dark_mode = dark;
    visuals.panel_fill = p.bg_panel;
    visuals.window_fill = p.bg_card;
    visuals.extreme_bg_color = p.bg_canvas;
    visuals.faint_bg_color = p.bg_faint;
    visuals.code_bg_color = p.bg_code;

    visuals.widgets.noninteractive.bg_fill = p.bg_card;
    visuals.widgets.noninteractive.weak_bg_fill = p.bg_panel;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = p.bg_elevated;
    visuals.widgets.inactive.weak_bg_fill = p.bg_card;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = p.bg_hover;
    visuals.widgets.hovered.weak_bg_fill = p.bg_hover_weak;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent_indigo);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = p.bg_hover;
    visuals.widgets.active.weak_bg_fill = p.bg_hover;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, p.accent_indigo);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.widgets.open.bg_fill = p.bg_hover;
    visuals.widgets.open.weak_bg_fill = p.bg_hover_weak;
    visuals.widgets.open.bg_stroke = Stroke::new(1.2_f32, p.accent_indigo);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.open.corner_radius = CornerRadius::same(8);

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
        p.accent_indigo.r(),
        p.accent_indigo.g(),
        p.accent_indigo.b(),
        if dark { 72 } else { 34 },
    );
    visuals.selection.stroke = Stroke::new(1.0_f32, if dark { Color32::WHITE } else { p.accent_indigo });
    visuals.window_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals
}

/// Registers both Dark and Light bespoke Colibri visuals on `egui::Context`, loads OS Unicode
/// symbol fallback fonts (arrows `→`, checkmarks `✓`, math/geometric symbols), and sets spacing.
pub fn apply_colibri_theme(ctx: &egui::Context) {
    install_unicode_fallback_fonts(ctx);
    ctx.set_visuals_of(egui::Theme::Dark, build_visuals(&DARK_PALETTE, true));
    ctx.set_visuals_of(egui::Theme::Light, build_visuals(&LIGHT_PALETTE, false));
    IS_DARK_MODE.store(ctx.style().visuals.dark_mode, Ordering::Relaxed);

    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(10.0, 5.0);
        style.spacing.window_margin = egui::Margin::same(12);
    });
}

/// Appends lightweight OS symbol/Unicode fallback fonts to `egui`'s default proportional and
/// monospace families so arrows (`→`, `←`, `⇒`), checkmarks (`✓`, `✗`), bullets (`●`, `○`),
/// and symbols never render as missing-glyph tofu boxes (`□`).
fn install_unicode_fallback_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    #[cfg(target_os = "macos")]
    let candidates: &[(&str, &str)] = &[
        ("apple_symbols", "/System/Library/Fonts/Apple Symbols.ttf"),
        ("apple_sf_fallback", "/System/Library/Fonts/SFNS.ttf"),
    ];
    #[cfg(target_os = "linux")]
    let candidates: &[(&str, &str)] = &[
        ("noto_symbols2", "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf"),
        ("noto_symbols", "/usr/share/fonts/truetype/noto/NotoSansSymbols-Regular.ttf"),
        ("dejavu_sans", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
    ];
    #[cfg(target_os = "windows")]
    let candidates: &[(&str, &str)] = &[
        ("segoe_sym", r"C:\Windows\Fonts\seguisym.ttf"),
        ("segoe_ui", r"C:\Windows\Fonts\segoeui.ttf"),
    ];
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let candidates: &[(&str, &str)] = &[];

    let mut installed_names: Vec<String> = Vec::new();
    for &(name, path) in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.to_string(), egui::FontData::from_owned(bytes).into());
            installed_names.push(name.to_string());
        }
    }

    if !installed_names.is_empty() {
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            if let Some(list) = fonts.families.get_mut(&family) {
                // Insert right after the primary font (index 1) so primary Latin/Cyrillic stays crisp
                // while any missing Unicode arrow/symbol falls back to the OS symbol font before emoji.
                let insert_at = 1.min(list.len());
                for (offset, fname) in installed_names.iter().enumerate() {
                    list.insert(insert_at + offset, fname.clone());
                }
            }
        }
        ctx.set_fonts(fonts);
    }
}

/// Syncs user `UiThemeMode` (`System` / `Dark` / `Light`) and updates the active palette flag
/// at the start of every frame so OS appearance changes take effect seamlessly.
pub fn sync_active_theme(ctx: &egui::Context, mode: UiThemeMode) {
    let pref = match mode {
        UiThemeMode::System => egui::ThemePreference::System,
        UiThemeMode::Dark => egui::ThemePreference::Dark,
        UiThemeMode::Light => egui::ThemePreference::Light,
    };
    if ctx.options(|o| o.theme_preference) != pref {
        ctx.set_theme(pref);
    }
    let dark_now = match mode {
        UiThemeMode::Dark => true,
        UiThemeMode::Light => false,
        UiThemeMode::System => ctx.style().visuals.dark_mode,
    };
    IS_DARK_MODE.store(dark_now, Ordering::Relaxed);
}

/// Paints a crisp vector Sun (`Light`), Crescent Moon (`Dark`), or Half-Circle (`System`/Auto) icon.
pub fn paint_theme_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    mode: UiThemeMode,
    fg: Color32,
    bg: Color32,
) {
    match mode {
        UiThemeMode::Light => {
            painter.circle_filled(center, radius * 0.44, fg);
            let ray_stroke = Stroke::new(1.25_f32, fg);
            for i in 0..8 {
                let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sin, cos) = angle.sin_cos();
                let p0 = egui::pos2(center.x + cos * radius * 0.66, center.y + sin * radius * 0.66);
                let p1 = egui::pos2(center.x + cos * radius * 1.0, center.y + sin * radius * 1.0);
                painter.line_segment([p0, p1], ray_stroke);
            }
        }
        UiThemeMode::Dark => {
            painter.circle_filled(center, radius * 0.78, fg);
            let cutout_center = egui::pos2(center.x + radius * 0.34, center.y - radius * 0.24);
            painter.circle_filled(cutout_center, radius * 0.64, bg);
        }
        UiThemeMode::System => {
            let r = radius * 0.78;
            // Left filled semicircle for Auto / System contrast icon
            let steps = 12usize;
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let t = (i as f32) / (steps as f32);
                let angle = std::f32::consts::FRAC_PI_2 + t * std::f32::consts::PI;
                pts.push(egui::pos2(center.x + angle.cos() * r, center.y + angle.sin() * r));
            }
            painter.add(egui::Shape::convex_polygon(pts, fg, Stroke::NONE));
            painter.circle_stroke(center, r, Stroke::new(1.3_f32, fg));
        }
    }
}

/// Renders a rounded pill button with a vector Sun/Moon/Auto icon and optional text label.
pub fn theme_mode_pill_button(
    ui: &mut Ui,
    mode: UiThemeMode,
    active: bool,
    show_label: bool,
    hover_text: &str,
) -> egui::Response {
    let label = mode.label();
    let pad_x = 8.0_f32;
    let icon_d = 12.0_f32;
    let gap = if show_label { 5.0_f32 } else { 0.0_f32 };
    let font_id = egui::FontId::proportional(11.2);
    let galley = if show_label {
        Some(ui.painter().layout_no_wrap(
            label.to_string(),
            font_id,
            if active { Color32::WHITE } else { text_primary() },
        ))
    } else {
        None
    };
    let text_w = galley.as_ref().map_or(0.0, |g| g.size().x);
    let size = Vec2::new(pad_x * 2.0 + icon_d + gap + text_w, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = resp.hovered();
    let fill = if active {
        accent_indigo()
    } else if hovered {
        bg_hover()
    } else {
        bg_elevated()
    };
    let stroke_col = if active || hovered {
        accent_indigo()
    } else {
        border_subtle()
    };
    let fg = if active {
        Color32::WHITE
    } else if mode == UiThemeMode::Light {
        accent_amber()
    } else if mode == UiThemeMode::Dark {
        accent_violet()
    } else {
        text_primary()
    };

    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(7),
        fill,
        Stroke::new(1.0_f32, stroke_col),
        egui::StrokeKind::Inside,
    );
    let icon_center = egui::pos2(rect.left() + pad_x + icon_d * 0.5, rect.center().y);
    paint_theme_icon(painter, icon_center, icon_d * 0.52, mode, fg, fill);
    if let Some(g) = galley {
        let txt_pos = egui::pos2(
            rect.left() + pad_x + icon_d + gap,
            rect.center().y - g.size().y * 0.5,
        );
        painter.galley(txt_pos, g, if active { Color32::WHITE } else { text_primary() });
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover_text)
}

/// Paints a crisp clickable vector collapse chevron (`>` when collapsed, `v` when expanded) — never a missing-glyph box.
pub fn paint_collapse_chevron(ui: &mut Ui, collapsed: bool, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), egui::Sense::click());
    let c = rect.center();
    let s = 3.4_f32;
    let stroke = Stroke::new(1.5_f32, if resp.hovered() { text_primary() } else { color });
    let painter = ui.painter();
    if collapsed {
        let p0 = egui::pos2(c.x - s * 0.45, c.y - s);
        let p1 = egui::pos2(c.x + s * 0.65, c.y);
        let p2 = egui::pos2(c.x - s * 0.45, c.y + s);
        painter.line_segment([p0, p1], stroke);
        painter.line_segment([p1, p2], stroke);
    } else {
        let p0 = egui::pos2(c.x - s, c.y - s * 0.4);
        let p1 = egui::pos2(c.x, c.y + s * 0.65);
        let p2 = egui::pos2(c.x + s, c.y - s * 0.4);
        painter.line_segment([p0, p1], stroke);
        painter.line_segment([p1, p2], stroke);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn card_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new()
        .fill(p.bg_card)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(10))
}

pub fn code_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new()
        .fill(p.bg_code)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(8))
}

pub fn pill_badge(ui: &mut Ui, label: &str, accent: Color32) {
    let dark = is_dark();
    let fill = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), if dark { 34 } else { 24 });
    let border = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), if dark { 120 } else { 115 });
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
    let p = palette();
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(12.0).color(p.text_muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(current_text).size(13.0).strong().color(accent));
            });
        });
        ui.add_space(4.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(6), p.bg_code);

        let grid_col = if is_dark() {
            Color32::from_rgba_unmultiplied(148, 163, 184, 30)
        } else {
            Color32::from_rgba_unmultiplied(100, 116, 139, 40)
        };
        for frac in [0.25, 0.5, 0.75] {
            let y = rect.bottom() - rect.height() * frac;
            painter.line_segment(
                [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                Stroke::new(0.5_f32, grid_col),
            );
        }
        if values.len() < 2 {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "sampling...", FontId::proportional(11.0), p.text_muted);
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

        let fill = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), if is_dark() { 36 } else { 26 });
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
    let p = palette();
    let dark = is_dark();
    code_frame().show(ui, |ui| {
        egui::ScrollArea::horizontal().max_height(240.0).show(ui, |ui| {
            for line in diff.lines().take(200) {
                let (bg, fg) = if line.starts_with('+') && !line.starts_with("+++") {
                    (Color32::from_rgba_unmultiplied(16, 185, 129, if dark { 28 } else { 32 }), p.diff_add_fg)
                } else if line.starts_with('-') && !line.starts_with("---") {
                    (Color32::from_rgba_unmultiplied(244, 63, 94, if dark { 28 } else { 26 }), p.diff_del_fg)
                } else if line.starts_with("@@") {
                    (Color32::from_rgba_unmultiplied(2, 132, 199, 22), p.accent_cyan)
                } else {
                    (Color32::TRANSPARENT, p.text_secondary)
                };
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(320.0), 16.0), Sense::hover());
                if bg != Color32::TRANSPARENT {
                    ui.painter().rect_filled(rect, 2.0, bg);
                }
                ui.painter().text(
                    Pos2::new(rect.left() + 4.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    line,
                    FontId::monospace(11.5),
                    fg,
                );
            }
        });
    });
}

pub fn render_markdown(ui: &mut Ui, text: &str) {
    let p = palette();
    let mut in_code = false;
    let mut lang = String::new();
    let mut code_buf = String::new();
    let mut para_buf = String::new();

    let flush = |ui: &mut Ui, buf: &mut String| {
        for line in buf.trim().lines() {
            if let Some(h) = line.strip_prefix("### ") {
                ui.add(egui::Label::new(build_inline_markdown_job(h, 14.5, p.accent_cyan, true, p)).wrap().selectable(true));
            } else if let Some(h) = line.strip_prefix("## ") {
                ui.add(egui::Label::new(build_inline_markdown_job(h, 15.5, p.text_primary, true, p)).wrap().selectable(true));
            } else if let Some(h) = line.strip_prefix("# ") {
                ui.add(egui::Label::new(build_inline_markdown_job(h, 17.0, p.text_primary, true, p)).wrap().selectable(true));
            } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new("•").size(13.5).color(p.accent_indigo).strong());
                    ui.add(egui::Label::new(build_inline_markdown_job(item, 13.5, p.text_primary, false, p)).wrap().selectable(true));
                });
            } else if line.trim().is_empty() {
                ui.add_space(4.0);
            } else {
                ui.add(egui::Label::new(build_inline_markdown_job(line, 13.5, p.text_primary, false, p)).wrap().selectable(true));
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
    let p = palette();
    ui.add_space(4.0);
    code_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(if lang.is_empty() { "code" } else { lang }).size(11.0).monospace().color(p.accent_cyan));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(code.to_string());
                }
            });
        });
        ui.separator();
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(code.trim_end_matches('\n'))
                        .monospace()
                        .size(12.2)
                        .color(p.code_text),
                )
                .selectable(true),
            );
        });
    });
    ui.add_space(4.0);
}

/// Parses inline `**bold**` and `` `code` `` spans into a wrapped, selectable `egui::text::LayoutJob`.
fn build_inline_markdown_job(
    text: &str,
    size: f32,
    base_color: Color32,
    default_strong: bool,
    p: &ThemePalette,
) -> egui::text::LayoutJob {
    use egui::text::TextFormat;
    let mut job = egui::text::LayoutJob::default();
    let normal_fmt = TextFormat {
        font_id: FontId::proportional(size),
        color: base_color,
        ..Default::default()
    };
    let bold_color = if default_strong {
        base_color
    } else if is_dark() {
        Color32::WHITE
    } else {
        Color32::from_rgb(15, 23, 42)
    };
    let bold_fmt = TextFormat {
        font_id: FontId::proportional(size + 0.3),
        color: bold_color,
        ..Default::default()
    };
    let code_fmt = TextFormat {
        font_id: FontId::monospace((size - 1.2).max(10.5)),
        color: p.accent_cyan,
        background: p.bg_code,
        ..Default::default()
    };

    let mut rest = text;
    while !rest.is_empty() {
        let next_bold = rest.find("**");
        let next_code = rest.find('`');
        let pick_bold = match (next_bold, next_code) {
            (Some(b), Some(c)) => Some(b <= c),
            (Some(_), None) => Some(true),
            (None, Some(_)) => Some(false),
            (None, None) => None,
        };
        match pick_bold {
            Some(true) => {
                let b = next_bold.unwrap_or(0);
                if b > 0 {
                    job.append(&rest[..b], 0.0, if default_strong { bold_fmt.clone() } else { normal_fmt.clone() });
                }
                let after = &rest[b + 2..];
                if let Some(end) = after.find("**") {
                    job.append(&after[..end], 0.0, bold_fmt.clone());
                    rest = &after[end + 2..];
                } else {
                    job.append("**", 0.0, normal_fmt.clone());
                    rest = after;
                }
            }
            Some(false) => {
                let c = next_code.unwrap_or(0);
                if c > 0 {
                    job.append(&rest[..c], 0.0, if default_strong { bold_fmt.clone() } else { normal_fmt.clone() });
                }
                let after = &rest[c + 1..];
                if let Some(end) = after.find('`') {
                    job.append(&format!(" {} ", &after[..end]), 0.0, code_fmt.clone());
                    rest = &after[end + 1..];
                } else {
                    job.append("`", 0.0, normal_fmt.clone());
                    rest = after;
                }
            }
            None => {
                job.append(rest, 0.0, if default_strong { bold_fmt.clone() } else { normal_fmt.clone() });
                break;
            }
        }
    }
    job
}

pub fn progress_bar(ui: &mut Ui, fraction: f32, accent: Color32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let r = CornerRadius::same((height / 2.0) as u8);
    ui.painter().rect_filled(rect, r, bg_code());
    ui.painter().rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(rect.width() * fraction.clamp(0.0, 1.0), rect.height())),
        r,
        accent,
    );
}
