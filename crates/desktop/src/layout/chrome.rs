//! Top navigation bar and bottom system telemetry HUD bar.

use crate::app::{AsyncSharedState, ColibriAgentApp, MainTab};
use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, bg_card,
    bg_elevated, text_muted, text_secondary,
};
use colibri_ide_core::ellipsis;
use colibri_ide_runtime::monitor::SystemSnapshot;
use colibri_ide_runtime::skills::Skill;
use egui::{Color32, CornerRadius, RichText, Stroke};

pub(super) fn render_top_bar(
    app: &mut ColibriAgentApp,
    ctx: &egui::Context,
    sys: &SystemSnapshot,
    shared: &AsyncSharedState,
    total_active: usize,
) {
    egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("⚡ COLIBRI AGENTS").size(13.5).strong().color(accent_indigo()));
            ui.separator();

            for (tab, label) in [
                (MainTab::Agents, "🤖 Chats"),
                (MainTab::TeamBoard, "🏢 Team"),
                (MainTab::Browser, "🌐 Browser"),
                (MainTab::Terminal, "💻 Terminal"),
                (MainTab::Skills, "✨ Skills"),
                (MainTab::Memory, "🧠 Memory"),
                (MainTab::Mobile, "📱 Mobile"),
                (MainTab::ScreenShare, "🖥 Screen"),
                (MainTab::Apps, "🧩 Apps"),
                (MainTab::Monitor, "📊 Monitor"),
                (MainTab::Settings, "⚙ Settings"),
                (MainTab::Logs, "📜 Logs"),
            ] {
                let active = app.active_tab == tab;
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(label)
                                .size(11.5)
                                .strong()
                                .color(if active { Color32::WHITE } else { text_secondary() }),
                        )
                        .fill(if active { accent_indigo() } else { bg_elevated() })
                        .corner_radius(CornerRadius::same(7)),
                    )
                    .clicked()
                {
                    app.active_tab = tab;
                }
            }

            ui.separator();
            let (ws_btn_label, ws_fill, ws_hover) = match &app.workspace {
                Some(ws) => {
                    let name = ws.file_name().and_then(|n| n.to_str()).unwrap_or("workspace");
                    (
                        format!("📂 {name}"),
                        bg_elevated(),
                        format!("Workspace: {} (switching opens a new chat)", ws.display()),
                    )
                }
                None => (
                    "📂 Select workspace".to_string(),
                    accent_indigo(),
                    "Pick a project folder to open as workspace".to_string(),
                ),
            };
            let ws_txt_col = if app.workspace.is_some() {
                theme::text_primary()
            } else {
                Color32::WHITE
            };
            if ui
                .add(
                    egui::Button::new(RichText::new(ws_btn_label).size(11.5).color(ws_txt_col))
                        .fill(ws_fill)
                        .corner_radius(CornerRadius::same(7)),
                )
                .on_hover_text(ws_hover)
                .clicked()
            {
                let mut dlg = rfd::FileDialog::new();
                if let Some(ref cur) = app.workspace {
                    dlg = dlg.set_directory(cur);
                }
                if let Some(picked) = dlg.pick_folder() {
                    app.switch_workspace(picked);
                }
            }

            let sound_on = app.fleet.audio().is_enabled();
            if ui
                .small_button(if sound_on { "🔊" } else { "🔇" })
                .on_hover_text(if sound_on {
                    "Sound alerts ON (click to mute)"
                } else {
                    "Sound alerts MUTED (click to enable)"
                })
                .clicked()
            {
                app.fleet.audio().set_enabled(!sound_on);
            }

            let estop = app.fleet.input().is_emergency_stopped();
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(if estop { "🛑 HALTED" } else { "🛑" })
                            .size(11.0)
                            .color(if estop { Color32::WHITE } else { text_secondary() }),
                    )
                    .fill(if estop { accent_rose() } else { bg_elevated() }),
                )
                .on_hover_text("Emergency Kill-Switch for automated mouse/keyboard input")
                .clicked()
            {
                if estop {
                    app.fleet.input().reset_emergency_stop();
                } else {
                    app.fleet.input().trigger_emergency_stop();
                }
            }

            let tm = app.gateway.theme_mode;
            if theme::theme_mode_pill_button(
                ui,
                tm,
                false,
                true,
                "Switch UI theme: Auto (System) → Light → Dark",
            )
            .clicked()
            {
                app.gateway.theme_mode = tm.next();
                let _ = app.gateway.save_to_disk(&app.settings_path);
                theme::sync_active_theme(ctx, app.gateway.theme_mode);
            }

            if ui.small_button("⌘K").on_hover_text("Open Command Palette (Cmd+K)").clicked() {
                app.cmd_palette_open = true;
            }

            if total_active > 0 {
                theme::pill_badge(ui, &format!("{total_active} running"), accent_cyan());
            }
            let (slots_used, slots_total) = app.fleet.kv_slot_status();
            let slot_col = if slots_used >= slots_total && total_active > slots_total {
                accent_amber()
            } else if slots_used > 0 {
                accent_cyan()
            } else {
                text_muted()
            };
            theme::pill_badge(ui, &format!("Slots {slots_used}/{slots_total}"), slot_col);
            if slots_total == 1
                && total_active > 1
                && sys.health.online
                && app.gateway.active_provider == colibri_ide_core::LlmProvider::Colibri
                && shared.switching_model.is_none()
                && ui
                    .add(
                        egui::Button::new(RichText::new("⚡ ×2 Slots").size(10.8).color(Color32::WHITE))
                            .fill(accent_amber())
                            .corner_radius(CornerRadius::same(7)),
                    )
                    .on_hover_text("Relaunch active Colibri model with --kv-slots 2 for true parallel agent generation")
                    .clicked()
            {
                app.quick_scale_kv_slots(2);
            }
            let prov_name = app.gateway.active_provider.short_name();
            let (gw_lbl, gw_col) = if sys.health.online {
                (
                    format!(
                        "● {prov_name}: {} · {:.1} tok/s",
                        ellipsis(&shared.selected_model_id, 18),
                        sys.active_tps
                    ),
                    accent_emerald(),
                )
            } else if let Some(ref sw) = shared.switching_model {
                (format!("⟳ Loading {sw}..."), accent_amber())
            } else {
                (format!("○ {prov_name} Offline"), accent_rose())
            };
            if ui
                .add(
                    egui::Button::new(RichText::new(gw_lbl).size(11.0).strong().color(gw_col))
                        .fill(Color32::from_rgba_unmultiplied(gw_col.r(), gw_col.g(), gw_col.b(), 26))
                        .stroke(Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(gw_col.r(), gw_col.g(), gw_col.b(), 90),
                        ))
                        .corner_radius(CornerRadius::same(9)),
                )
                .on_hover_text("Click to open ⚙ Settings and configure LLM gateway / API tokens")
                .clicked()
            {
                app.active_tab = MainTab::Settings;
            }

            if ui
                .add(
                    egui::Button::new(RichText::new("⤢ IDE").size(11.0).color(theme::text_primary()))
                        .fill(bg_elevated())
                        .corner_radius(CornerRadius::same(7)),
                )
                .on_hover_text("Open full-screen IDE Focus overlay (Cmd+Shift+E)")
                .clicked()
            {
                app.editor.fullscreen = true;
            }

            let insp_lbl = if app.show_inspector { "◧ Inspector" } else { "◨ Inspector" };
            if ui
                .add(
                    egui::Button::new(RichText::new(insp_lbl).size(11.0))
                        .fill(if app.show_inspector { bg_elevated() } else { bg_card() }),
                )
                .clicked()
            {
                app.show_inspector = !app.show_inspector;
            }
        });
        ui.add_space(3.0);
    });
}

pub(super) fn render_bottom_hud(
    app: &ColibriAgentApp,
    ctx: &egui::Context,
    sys: &SystemSnapshot,
    skills: &[Skill],
    total_active: usize,
    total_chats: usize,
) {
    egui::TopBottomPanel::bottom("bottom_hud").exact_height(26.0).show(ctx, |ui| {
        ui.horizontal_centered(|ui| {
            ui.label(
                RichText::new(format!(
                    "CPU {:.0}%  |  RAM {:.1}/{:.0} GB  |  Chats: {total_chats}  |  Running: {total_active}  |  Skills: {} ({} strict)  |  {}: {}",
                    sys.cpu_usage,
                    sys.ram_used_gb,
                    sys.ram_total_gb,
                    skills.iter().filter(|s| s.enabled).count(),
                    skills.iter().filter(|s| s.enabled && s.strict).count(),
                    app.gateway.active_provider.short_name(),
                    app.backend_url
                ))
                .size(11.0)
                .monospace()
                .color(text_muted()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(last) = app.logs.snapshot().last() {
                    let msg = ellipsis(&last.message, 56);
                    ui.label(
                        RichText::new(format!("[{}] {}", last.source, msg))
                            .size(10.5)
                            .monospace()
                            .color(text_secondary()),
                    );
                }
            });
        });
    });
}
