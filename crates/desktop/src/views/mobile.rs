use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    bg_card, bg_elevated, border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_core::truncate_str;
use colibri_ide_runtime::mobile::{MobileManager, MobilePlatform, MobileScreenshot};
use egui::{Color32, ColorImage, CornerRadius, RichText, Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2};

#[derive(Default)]
pub struct MobileTextureCache {
    pub shot_id: u64,
    pub texture: Option<TextureHandle>,
}

impl MobileTextureCache {
    pub fn sync(&mut self, ctx: &egui::Context, shot: &MobileScreenshot) {
        if self.shot_id == shot.id && self.texture.is_some() {
            return;
        }
        let img = ColorImage::from_rgba_unmultiplied([shot.width, shot.height], &shot.rgba);
        self.texture = Some(ctx.load_texture(format!("mobile_shot_{}", shot.id), img, TextureOptions::LINEAR));
        self.shot_id = shot.id;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MobileRightTab {
    #[default]
    UiTree,
    Logs,
}

pub enum MobileAction {
    RefreshDevices,
    SelectDevice(String),
    Boot { platform: MobilePlatform, device_id: String, cold: bool },
    Shutdown { platform: MobilePlatform, device_id: String },
    Screenshot,
    InspectUiTree,
    Tap { x: i32, y: i32 },
    TypeText(String),
    PressKey(String),
    OpenDeeplink(String),
    FetchLogs(String),
    AskAgentToTest(String),
    DebugLogsWithAgent(String),
}

#[allow(clippy::too_many_arguments)]
pub fn render_mobile_view(
    ui: &mut Ui,
    mobile: &MobileManager,
    cache: &mut MobileTextureCache,
    type_input: &mut String,
    deeplink_input: &mut String,
    log_filter: &mut String,
    right_tab: &mut MobileRightTab,
) -> Option<MobileAction> {
    let mut action = None;
    let devices = mobile.snapshot_devices();
    let selected = mobile.selected_device();
    let screenshot = mobile.latest_screenshot();
    let ui_nodes = mobile.latest_ui_tree();
    let dev_logs = mobile.latest_logs();

    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("📱 MOBILE SIMULATOR & EMULATOR").size(13.5).strong().color(accent_cyan()));
            ui.separator();
            if ui.add(egui::Button::new(RichText::new("↻ Scan Devices").color(Color32::WHITE)).fill(accent_indigo())).clicked() {
                action = Some(MobileAction::RefreshDevices);
            }
            if let Some(ref dev) = selected {
                if !dev.is_booted() {
                    if ui.add(egui::Button::new(RichText::new("▶ Boot").color(Color32::WHITE)).fill(accent_emerald())).clicked() {
                        action = Some(MobileAction::Boot { platform: dev.platform, device_id: dev.id.clone(), cold: false });
                    }
                } else {
                    if ui.add(egui::Button::new(RichText::new("⏹ Shutdown").color(Color32::WHITE)).fill(accent_rose())).clicked() {
                        action = Some(MobileAction::Shutdown { platform: dev.platform, device_id: dev.id.clone() });
                    }
                    if ui.button("📸 Screenshot").clicked() {
                        action = Some(MobileAction::Screenshot);
                    }
                    if ui.button("🌳 UI Tree").clicked() {
                        *right_tab = MobileRightTab::UiTree;
                        action = Some(MobileAction::InspectUiTree);
                    }
                    if ui.button("📜 Logs").clicked() {
                        *right_tab = MobileRightTab::Logs;
                        action = Some(MobileAction::FetchLogs(log_filter.clone()));
                    }
                }
                if ui.button("🤖 Test with Agent").clicked() {
                    action = Some(MobileAction::AskAgentToTest(format!("{} ({} / {})", dev.name, dev.platform.label(), dev.id)));
                }
            }
            if mobile.is_loading() {
                ui.spinner();
            }
        });
    });

    if let Some(err) = mobile.last_error() {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("⚠ {err}")).size(11.5).color(accent_rose()));
    }

    ui.add_space(8.0);
    let total_w = ui.available_width().max(560.0);
    let left_w = (total_w * 0.28).clamp(200.0, 290.0);
    let right_w = (total_w * 0.34).clamp(220.0, 380.0);
    let center_w = (total_w - left_w - right_w - 20.0).max(240.0);
    let avail_h = ui.available_height().max(300.0);

    ui.horizontal_top(|ui| {
        // Column 1: Devices & Simulators list
        ui.allocate_ui_with_layout(egui::vec2(left_w, avail_h), egui::Layout::top_down(egui::Align::Min), |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_width((left_w - 18.0).max(160.0));
                ui.label(RichText::new(format!("Devices ({})", devices.len())).strong().color(text_primary()));
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("mob_devs")
                    .auto_shrink([false, false])
                    .max_height(avail_h - 56.0)
                    .show(ui, |ui| {
                    if devices.is_empty() {
                        ui.label(RichText::new("Click 'Scan Devices' to list iOS Simulators & Android Emulators/AVDs.").size(11.0).color(text_muted()));
                    } else {
                        for d in &devices {
                            let is_sel = selected.as_ref().is_some_and(|s| s.id == d.id);
                            egui::Frame::new()
                                .fill(if is_sel { Color32::from_rgba_unmultiplied(108, 114, 255, 38) } else { bg_card() })
                                .stroke(Stroke::new(1.0_f32, if is_sel { accent_indigo() } else { border_subtle() }))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(egui::Margin::same(6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        theme::status_dot(ui, if d.is_booted() { accent_emerald() } else { text_muted() }, d.is_booted());
                                        let pc = if d.platform == MobilePlatform::Ios { accent_cyan() } else { accent_emerald() };
                                        theme::pill_badge(ui, d.platform.label(), pc);
                                        if ui.add(egui::Button::new(RichText::new(truncate_str(&d.name, 18)).strong().size(11.5)).frame(false)).clicked() {
                                            action = Some(MobileAction::SelectDevice(d.id.clone()));
                                        }
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(RichText::new(format!("{} · {}", d.state, truncate_str(&d.runtime, 18))).size(10.0).color(text_muted()));
                                        if !d.is_booted() && ui.small_button("▶").on_hover_text("Boot").clicked() {
                                            action = Some(MobileAction::Boot { platform: d.platform, device_id: d.id.clone(), cold: false });
                                        }
                                    });
                                });
                            ui.add_space(4.0);
                        }
                    }
                });
            });
        });

        ui.add_space(8.0);

        // Column 2: Interactive Phone Screen (click to tap + type + keys + deeplinks)
        ui.allocate_ui_with_layout(egui::vec2(center_w, avail_h), egui::Layout::top_down(egui::Align::Min), |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_width((center_w - 18.0).max(200.0));
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("◀ Back").clicked() { action = Some(MobileAction::PressKey("back".into())); }
                    if ui.small_button("⌂ Home").clicked() { action = Some(MobileAction::PressKey("home".into())); }
                    if ui.small_button("⏎ Enter").clicked() { action = Some(MobileAction::PressKey("enter".into())); }
                    if ui.small_button("↻ Rotate").clicked() { action = Some(MobileAction::PressKey("rotate".into())); }
                    if ui.small_button("📸").on_hover_text("Refresh screen").clicked() { action = Some(MobileAction::Screenshot); }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let tw = (center_w - 92.0).max(110.0);
                    let resp = ui.add(egui::TextEdit::singleline(type_input).desired_width(tw).hint_text("Type text into device..."));
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.small_button("Type").clicked() || enter) && !type_input.is_empty() {
                        action = Some(MobileAction::TypeText(std::mem::take(type_input)));
                    }
                });
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    let dw = (center_w - 102.0).max(110.0);
                    ui.add(egui::TextEdit::singleline(deeplink_input).desired_width(dw).hint_text("myapp://deeplink or https://..."));
                    if ui.small_button("Open URL").clicked() && !deeplink_input.trim().is_empty() {
                        action = Some(MobileAction::OpenDeeplink(deeplink_input.trim().to_string()));
                    }
                });
                ui.separator();

                let screen_h = (avail_h - 140.0).max(160.0);
                if let Some(ref shot) = screenshot {
                    cache.sync(ui.ctx(), shot);
                    if let Some(ref tex) = cache.texture {
                        ui.label(RichText::new(format!("{}×{} — click anywhere to tap device", shot.width, shot.height)).size(10.0).color(text_muted()));
                        egui::ScrollArea::both()
                            .id_salt("mob_scr")
                            .drag_to_scroll(false)
                            .auto_shrink([false, false])
                            .max_height(screen_h)
                            .show(ui, |ui| {
                            let max_w = (center_w - 30.0).max(160.0);
                            let scale = (max_w / (shot.width as f32).max(1.0)).min(screen_h / (shot.height as f32).max(1.0)).min(1.0);
                            let sz = Vec2::new(shot.width as f32 * scale, shot.height as f32 * scale);
                            let (rect, resp) = ui.allocate_exact_size(sz, Sense::click());
                            ui.painter().image(
                                tex.id(),
                                rect,
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                            if resp.clicked()
                                && let Some(pos) = resp.interact_pointer_pos()
                            {
                                let rx = ((pos.x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0);
                                let ry = ((pos.y - rect.min.y) / rect.height().max(1.0)).clamp(0.0, 1.0);
                                action = Some(MobileAction::Tap {
                                    x: (rx * shot.width as f32).round() as i32,
                                    y: (ry * shot.height as f32).round() as i32,
                                });
                            }
                        });
                    }
                } else {
                    ui.add_space(20.0);
                    ui.label(RichText::new("Boot a simulator/emulator and click '📸 Screenshot' to view & interact with the live phone screen.").size(11.5).color(text_muted()));
                }
            });
        });

        ui.add_space(8.0);

        // Column 3: UI Tree (clickable elements!) & Live Device Logs (`logcat` / iOS syslog)
        ui.allocate_ui_with_layout(egui::vec2(right_w, avail_h), egui::Layout::top_down(egui::Align::Min), |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_width((right_w - 18.0).max(180.0));
                ui.horizontal_wrapped(|ui| {
                    for (t, lbl) in [(MobileRightTab::UiTree, format!("🌳 UI Tree ({})", ui_nodes.len())), (MobileRightTab::Logs, format!("📜 Logs ({})", dev_logs.len()))] {
                        let active = *right_tab == t;
                        if ui.add(egui::Button::new(RichText::new(lbl).size(11.0).color(if active { Color32::WHITE } else { text_secondary() })).fill(if active { accent_indigo() } else { bg_elevated() })).clicked() {
                            *right_tab = t;
                        }
                    }
                });
                ui.separator();

                match *right_tab {
                    MobileRightTab::UiTree => {
                        egui::ScrollArea::vertical()
                            .id_salt("mob_tree")
                            .auto_shrink([false, false])
                            .max_height(avail_h - 80.0)
                            .show(ui, |ui| {
                            if ui_nodes.is_empty() {
                                ui.label(RichText::new("Click '🌳 UI Tree' to inspect buttons, text inputs & coordinates.").size(11.0).color(text_muted()));
                            } else {
                                for n in &ui_nodes {
                                    let (cx, cy) = n.center();
                                    ui.horizontal_wrapped(|ui| {
                                        theme::pill_badge(ui, &n.role, accent_violet());
                                        let label = if !n.text.is_empty() { &n.text } else if !n.resource_id.is_empty() { &n.resource_id } else { "(element)" };
                                        if ui.small_button(format!("Tap ({cx},{cy})")).clicked() {
                                            action = Some(MobileAction::Tap { x: cx, y: cy });
                                        }
                                        ui.label(RichText::new(truncate_str(label, 28)).size(11.0).color(text_primary()));
                                    });
                                }
                            }
                        });
                    }
                    MobileRightTab::Logs => {
                        ui.horizontal(|ui| {
                            let fw = (right_w - 110.0).max(90.0);
                            ui.add(egui::TextEdit::singleline(log_filter).desired_width(fw).hint_text("Filter logs..."));
                            if ui.small_button("↻").clicked() {
                                action = Some(MobileAction::FetchLogs(log_filter.clone()));
                            }
                            if !dev_logs.is_empty() && ui.small_button("🤖").on_hover_text("Debug logs with Agent").clicked() {
                                let tail = dev_logs.iter().rev().take(60).rev().cloned().collect::<Vec<_>>().join("\n");
                                action = Some(MobileAction::DebugLogsWithAgent(tail));
                            }
                        });
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical()
                            .id_salt("mob_logs")
                            .auto_shrink([false, false])
                            .max_height(avail_h - 112.0)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                            if dev_logs.is_empty() {
                                ui.label(RichText::new("Click '📜 Logs' to fetch `logcat` / iOS Simulator logs.").size(11.0).color(text_muted()));
                            } else {
                                for l in &dev_logs {
                                    let col = if l.contains("FATAL") || l.contains("ERROR") || l.contains("Exception") {
                                        accent_rose()
                                    } else if l.contains("WARN") {
                                        accent_amber()
                                    } else {
                                        text_secondary()
                                    };
                                    ui.label(RichText::new(l).monospace().size(10.5).color(col));
                                }
                            }
                        });
                    }
                }
            });
        });
    });

    action
}
