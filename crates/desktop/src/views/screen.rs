use crate::views::theme::{
    self, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_INDIGO, ACCENT_ROSE, BG_ELEVATED,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use colibri_ide_runtime::screen::{ScreenFrame, ScreenManager};
use egui::{Color32, ColorImage, CornerRadius, RichText, Stroke, TextureHandle, TextureOptions, Ui, Vec2};

#[derive(Default)]
pub struct ScreenTextureCache {
    pub frame_id: u64,
    pub texture: Option<TextureHandle>,
}

impl ScreenTextureCache {
    pub fn sync(&mut self, ctx: &egui::Context, frame: &ScreenFrame) {
        if self.frame_id == frame.id && self.texture.is_some() {
            return;
        }
        let img = ColorImage::from_rgba_unmultiplied([frame.width, frame.height], &frame.rgba);
        self.texture = Some(ctx.load_texture(format!("screen_{}", frame.id), img, TextureOptions::LINEAR));
        self.frame_id = frame.id;
    }
}

pub enum ScreenViewAction {
    CaptureOnce,
}

pub fn render_screen_share_view(
    ui: &mut Ui,
    screen: &ScreenManager,
    cache: &mut ScreenTextureCache,
    attach_to_agents: &mut bool,
) -> Option<ScreenViewAction> {
    let mut action = None;
    let mut cfg = screen.config();
    let latest = screen.latest();
    let history = screen.history();

    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("🖥 LIVE SCREEN SHARING").size(14.5).strong().color(ACCENT_CYAN));
            theme::pill_badge(ui, if cfg.live_sharing { "● LIVE" } else { "STANDBY" }, if cfg.live_sharing { ACCENT_EMERALD } else { TEXT_MUTED });
            ui.separator();
            if ui.add(egui::Button::new(RichText::new(if cfg.live_sharing { "⏹ Stop Live" } else { "▶ Start Live" }).color(Color32::WHITE)).fill(if cfg.live_sharing { ACCENT_ROSE } else { ACCENT_EMERALD })).clicked() {
                cfg.live_sharing = !cfg.live_sharing;
                screen.set_config(cfg.clone());
            }
            if ui.add(egui::Button::new(RichText::new("📸 Capture").color(Color32::WHITE)).fill(ACCENT_INDIGO)).clicked() {
                action = Some(ScreenViewAction::CaptureOnce);
            }
            ui.label(RichText::new("Display:").size(12.0).color(TEXT_MUTED));
            if ui.add(egui::DragValue::new(&mut cfg.display_index).range(1..=4)).changed() {
                screen.set_config(cfg.clone());
            }
            ui.label(RichText::new("Interval ms:").size(12.0).color(TEXT_MUTED));
            if ui.add(egui::DragValue::new(&mut cfg.interval_ms).speed(100).range(400..=5000)).changed() {
                screen.set_config(cfg.clone());
            }
            ui.checkbox(attach_to_agents, "Auto-Attach to Agents");
        });
    });

    if let Some(err) = screen.last_error() {
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(244, 63, 94, 24))
            .stroke(Stroke::new(1.0_f32, ACCENT_ROSE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| { ui.label(RichText::new(err).size(12.0).color(ACCENT_ROSE)); });
    }

    ui.add_space(8.0);
    theme::code_frame().show(ui, |ui| {
        if let Some(ref frame) = latest {
            cache.sync(ui.ctx(), frame);
            ui.horizontal(|ui| {
                theme::pill_badge(ui, &format!("#{}", frame.id), ACCENT_CYAN);
                theme::pill_badge(ui, &format!("{}×{}", frame.width, frame.height), ACCENT_INDIGO);
                theme::pill_badge(ui, &format!("App: {}", frame.active_app), ACCENT_EMERALD);
                if !frame.active_window.is_empty() {
                    ui.label(RichText::new(&frame.active_window).size(11.5).color(TEXT_SECONDARY));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Copy Path").clicked() {
                        ui.ctx().copy_text(frame.saved_path.display().to_string());
                    }
                });
            });
            ui.add_space(8.0);
            if let Some(ref tex) = cache.texture {
                let avail = ui.available_size();
                let aspect = frame.width as f32 / (frame.height.max(1) as f32);
                let mut w = avail.x.max(200.0);
                let mut h = w / aspect;
                let max_h = (avail.y - 80.0).max(240.0);
                if h > max_h { h = max_h; w = h * aspect; }
                ui.centered_and_justified(|ui| { ui.image((tex.id(), Vec2::new(w, h))); });
            }
        } else {
            ui.vertical_centered(|ui| {
                ui.add_space(60.0);
                ui.label(RichText::new("No screen frame captured yet").size(15.0).strong().color(TEXT_PRIMARY));
                ui.label(RichText::new("Click 'Start Live' or 'Capture' to share your screen with local agents.").size(12.0).color(TEXT_MUTED));
                ui.add_space(60.0);
            });
        }
    });

    if !history.is_empty() {
        ui.add_space(8.0);
        theme::card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("Snapshots ({}):", history.len())).size(11.5).color(TEXT_MUTED));
                for f in history.iter().rev().take(6) {
                    if ui.add(egui::Button::new(RichText::new(format!("#{} {}", f.id, f.active_app)).size(11.0)).fill(BG_ELEVATED)).clicked() {
                        ui.ctx().copy_text(f.saved_path.display().to_string());
                    }
                }
            });
        });
    }
    action
}

pub fn render_mini_screen_preview(
    ui: &mut Ui,
    screen: &ScreenManager,
    cache: &mut ScreenTextureCache,
) -> Option<ScreenViewAction> {
    let mut action = None;
    let cfg = screen.config();
    ui.horizontal(|ui| {
        if ui.small_button("📸 Snap").clicked() { action = Some(ScreenViewAction::CaptureOnce); }
        let mut live = cfg.live_sharing;
        if ui.toggle_value(&mut live, "Live").changed() {
            let mut next = cfg;
            next.live_sharing = live;
            screen.set_config(next);
        }
        if screen.is_capturing() { ui.spinner(); }
    });
    ui.add_space(4.0);
    if let Some(ref frame) = screen.latest() {
        cache.sync(ui.ctx(), frame);
        ui.label(RichText::new(format!("{} · {}", frame.active_app, frame.captured_at.format("%H:%M:%S"))).size(11.0).color(ACCENT_AMBER));
        if let Some(ref tex) = cache.texture {
            let w = ui.available_width().max(120.0);
            let h = (w / (frame.width as f32 / (frame.height.max(1) as f32))).min(200.0);
            ui.image((tex.id(), Vec2::new(w, h)));
        }
    } else {
        ui.label(RichText::new("Click Snap or Live to preview screen").size(11.5).color(TEXT_MUTED));
    }
    action
}
