//! Sub-tab renderers for the built-in Testing Browser:
//! Interactive CDP viewport, Readable DOM & Links, Console, Network/API Tester, and Source/Headers.

use super::{BrowserAction, BrowserTextureCache};
use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, bg_card,
    bg_elevated, border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_core::truncate_str;
use colibri_ide_runtime::browser::{BrowserPage, NetworkLogEntry, TestingBrowser};
use egui::{Color32, CornerRadius, RichText, Sense, Stroke, Ui, Vec2};

pub(super) fn render_visual_tab(
    ui: &mut Ui,
    browser: &TestingBrowser,
    cache: &mut BrowserTextureCache,
    type_input: &mut String,
    page: Option<&BrowserPage>,
) -> Option<BrowserAction> {
    let mut action = None;

    egui::Frame::new()
        .fill(bg_card())
        .stroke(Stroke::new(1.0_f32, border_subtle()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Interact:").size(11.0).color(accent_cyan()));
                let tw = (ui.available_width() - 330.0).max(120.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(type_input)
                        .desired_width(tw)
                        .hint_text("Type into focused input on page (Enter to submit)..."),
                );
                let submit_enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.small_button("Type").clicked() || submit_enter) && !type_input.is_empty() {
                    action = Some(BrowserAction::InteractType {
                        text: std::mem::take(type_input),
                        submit: submit_enter,
                    });
                }
                if ui.small_button("⏎ Enter").clicked() {
                    action = Some(BrowserAction::InteractKey("Enter".into()));
                }
                if ui.small_button("⎋ Esc").clicked() {
                    action = Some(BrowserAction::InteractKey("Escape".into()));
                }
                if ui.small_button("⬆ Up").clicked() {
                    action = Some(BrowserAction::InteractScroll { x: 400.0, y: 300.0, dx: 0.0, dy: -420.0 });
                }
                if ui.small_button("⬇ Down").clicked() {
                    action = Some(BrowserAction::InteractScroll { x: 400.0, y: 300.0, dx: 0.0, dy: 420.0 });
                }
                if ui.small_button("📸 Frame").clicked() {
                    action = Some(BrowserAction::RefreshFrame);
                }
            });
        });
    ui.add_space(6.0);

    let Some(p) = page else {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new("Enter a URL above or click a Quick Test endpoint to open the interactive CDP browser.")
                    .color(text_muted()),
            );
        });
        return action;
    };

    let Some(ref shot) = p.screenshot else {
        theme::code_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Visual CDP frame not rendered yet. Ensure `Live CDP` is checked and click `Go` or `📸 Frame`.")
                    .size(11.5)
                    .color(text_muted()),
            );
            ui.add_space(6.0);
            let avail_h = (ui.available_height() - 6.0).max(240.0);
            egui::ScrollArea::vertical()
                .id_salt("browser_text_fallback")
                .auto_shrink([false, false])
                .max_height(avail_h)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(&p.readable_text).monospace().size(12.0));
                });
        });
        return action;
    };

    cache.sync(ui.ctx(), shot);
    if let Some(ref tex) = cache.texture {
        let (vw, vh) = browser.viewport();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "Interactive CDP viewport ({vw}×{vh}) — click anywhere on the page or scroll mouse wheel to interact"
                ))
                .size(10.5)
                .color(text_muted()),
            );
            if let Some(note) = browser.last_interaction() {
                ui.label(RichText::new(format!("· {note}")).size(10.5).color(accent_cyan()));
            }
        });
        ui.add_space(3.0);
        egui::ScrollArea::both()
            .id_salt("browser_cdp_viewport")
            .drag_to_scroll(false)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail_w = ui.available_width().max(320.0);
                let scale = (avail_w / (shot.width as f32).max(1.0)).min(1.0);
                let disp_size = Vec2::new(shot.width as f32 * scale, shot.height as f32 * scale);
                let (rect, resp) = ui.allocate_exact_size(disp_size, Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                ui.painter().image(
                    tex.id(),
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );

                let now = ui.input(|i| i.time);
                if resp.clicked()
                    && let Some(pos) = resp.interact_pointer_pos()
                {
                    let rel_x = ((pos.x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0);
                    let rel_y = ((pos.y - rect.min.y) / rect.height().max(1.0)).clamp(0.0, 1.0);
                    cache.last_click_rel = Some((rel_x, rel_y, now));
                    action = Some(BrowserAction::InteractClick {
                        x: f64::from(rel_x) * f64::from(vw),
                        y: f64::from(rel_y) * f64::from(vh),
                    });
                }

                if let Some((rx, ry, clicked_at)) = cache.last_click_rel {
                    let age = (now - clicked_at) as f32;
                    if (0.0..0.65).contains(&age) {
                        let t = age / 0.65;
                        let alpha = ((1.0 - t) * 220.0) as u8;
                        let center = egui::pos2(rect.min.x + rx * rect.width(), rect.min.y + ry * rect.height());
                        let col = Color32::from_rgba_unmultiplied(accent_cyan().r(), accent_cyan().g(), accent_cyan().b(), alpha);
                        ui.painter().circle_stroke(center, 5.0 + t * 14.0, Stroke::new(2.0_f32, col));
                        ui.painter().circle_filled(center, 3.0, col);
                        ui.ctx().request_repaint();
                    }
                }

                if action.is_none()
                    && resp.hovered()
                    && !browser.is_loading()
                    && now - cache.last_scroll_sent_at >= 0.065
                {
                    let scroll_delta = ui.input(|i| i.raw_scroll_delta);
                    if scroll_delta.y.abs() > 4.0 || scroll_delta.x.abs() > 4.0 {
                        cache.last_scroll_sent_at = now;
                        let hover_pos = ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center());
                        let rel_x = ((hover_pos.x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0);
                        let rel_y = ((hover_pos.y - rect.min.y) / rect.height().max(1.0)).clamp(0.0, 1.0);
                        action = Some(BrowserAction::InteractScroll {
                            x: f64::from(rel_x) * f64::from(vw),
                            y: f64::from(rel_y) * f64::from(vh),
                            dx: f64::from(-scroll_delta.x * 2.4),
                            dy: f64::from(-scroll_delta.y * 2.4),
                        });
                    }
                }
            });
    }
    action
}

pub(super) fn render_dom_links_tab(
    ui: &mut Ui,
    page: Option<&BrowserPage>,
    url_input: &mut String,
    render_visual: bool,
) -> Option<BrowserAction> {
    let p = page?;
    let mut action = None;
    let col_h = (ui.available_height() - 42.0).max(240.0);
    ui.columns(2, |cols| {
        cols[0].group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Readable DOM Text").strong().color(accent_cyan()));
            egui::ScrollArea::vertical()
                .id_salt("b_txt")
                .auto_shrink([false, false])
                .max_height(col_h)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(&p.readable_text).size(12.0).color(text_primary()));
                });
        });
        cols[1].group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(format!("Links ({})", p.links.len())).strong().color(accent_indigo()));
            egui::ScrollArea::vertical()
                .id_salt("b_lnk")
                .auto_shrink([false, false])
                .max_height(col_h)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for l in &p.links {
                        if ui
                            .link(format!("{}  ->  {}", truncate_str(&l.text, 34), truncate_str(&l.href, 48)))
                            .clicked()
                        {
                            *url_input = l.href.clone();
                            action = Some(BrowserAction::Navigate {
                                url: l.href.clone(),
                                visual: render_visual,
                                push_history: true,
                            });
                        }
                    }
                });
        });
    });
    action
}

pub(super) fn render_console_tab(
    ui: &mut Ui,
    browser: &TestingBrowser,
    native_logs: &std::collections::VecDeque<super::NativeConsoleEntry>,
) {
    let cdp_logs = browser.cdp().console_logs();
    let total = native_logs.len() + cdp_logs.len();
    theme::code_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(format!("Live Browser Console & JS Errors ({total})"))
                .strong()
                .color(accent_amber()),
        );
        ui.separator();
        let avail_h = (ui.available_height() - 6.0).max(240.0);
        egui::ScrollArea::vertical()
            .id_salt("b_console")
            .auto_shrink([false, false])
            .max_height(avail_h)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if total == 0 {
                    ui.label(
                        RichText::new("No console messages captured yet. Browse or interact with the page in Live Browser tab.")
                            .color(text_muted()),
                    );
                } else {
                    for entry in native_logs {
                        let col = if entry.level == "error" {
                            accent_rose()
                        } else if entry.level == "warn" {
                            accent_amber()
                        } else {
                            text_secondary()
                        };
                        ui.label(
                            RichText::new(format!("[webkit:{}] {}", entry.level, entry.message))
                                .monospace()
                                .size(11.5)
                                .color(col),
                        );
                    }
                    for line in &cdp_logs {
                        let col = if line.contains("error") || line.contains("pageerror") {
                            accent_rose()
                        } else if line.contains("warn") {
                            accent_amber()
                        } else {
                            text_secondary()
                        };
                        ui.label(RichText::new(line).monospace().size(11.5).color(col));
                    }
                }
            });
    });
}

pub(super) fn render_network_api_tab(
    ui: &mut Ui,
    net_log: &[NetworkLogEntry],
    url_input: &mut String,
    api_method: &mut String,
    api_body: &mut String,
) -> Option<BrowserAction> {
    let mut action = None;
    theme::card_frame().show(ui, |ui| {
        ui.label(RichText::new("HTTP / REST API Tester").strong().color(accent_cyan()));
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("api_m")
                .selected_text(api_method.as_str())
                .width(80.0)
                .show_ui(ui, |ui| {
                    for m in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
                        ui.selectable_value(api_method, m.to_string(), m);
                    }
                });
            let aw = (ui.available_width() - 100.0).max(160.0);
            ui.add(egui::TextEdit::singleline(url_input).desired_width(aw));
            if ui
                .add(egui::Button::new(RichText::new("Send").color(Color32::WHITE)).fill(accent_emerald()))
                .clicked()
            {
                action = Some(BrowserAction::ApiRequest {
                    method: api_method.clone(),
                    url: url_input.clone(),
                    body: api_body.clone(),
                });
            }
        });
        if matches!(api_method.as_str(), "POST" | "PUT" | "PATCH") {
            ui.add(
                egui::TextEdit::multiline(api_body)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .code_editor()
                    .hint_text("{\"key\":\"value\"}"),
            );
        }
    });
    ui.add_space(6.0);
    let avail_h = (ui.available_height() - 6.0).max(220.0);
    egui::ScrollArea::vertical()
        .id_salt("b_net")
        .auto_shrink([false, false])
        .max_height(avail_h)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for e in net_log.iter().rev() {
                egui::Frame::new()
                    .fill(bg_elevated())
                    .corner_radius(CornerRadius::same(6))
                    .stroke(Stroke::new(1.0_f32, border_subtle()))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            theme::pill_badge(ui, &e.method, accent_indigo());
                            let sc = if e.status < 300 {
                                accent_emerald()
                            } else if e.status < 400 {
                                accent_amber()
                            } else {
                                accent_rose()
                            };
                            theme::pill_badge(ui, &e.status.to_string(), sc);
                            ui.label(RichText::new(&e.url).monospace().size(11.5));
                            ui.label(
                                RichText::new(format!("{}ms · {}B", e.latency_ms, e.size_bytes))
                                    .size(10.5)
                                    .color(text_muted()),
                            );
                        });
                        if !e.body_preview.is_empty() {
                            ui.label(
                                RichText::new(truncate_str(&e.body_preview, 260))
                                    .monospace()
                                    .size(11.0)
                                    .color(text_secondary()),
                            );
                        }
                    });
                ui.add_space(4.0);
            }
        });
    action
}

pub(super) fn render_source_headers_tab(ui: &mut Ui, page: Option<&BrowserPage>) {
    let Some(p) = page else { return };
    let col_h = (ui.available_height() - 42.0).max(240.0);
    ui.columns(2, |cols| {
        cols[0].group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Response Headers").strong().color(accent_amber()));
            egui::ScrollArea::vertical()
                .id_salt("b_hdr")
                .auto_shrink([false, false])
                .max_height(col_h)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (k, v) in &p.headers {
                        ui.label(RichText::new(format!("{k}: {v}")).monospace().size(11.0).color(text_secondary()));
                    }
                });
        });
        cols[1].group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Raw Source").strong().color(accent_cyan()));
            egui::ScrollArea::vertical()
                .id_salt("b_src")
                .auto_shrink([false, false])
                .max_height(col_h)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(truncate_str(&p.raw_body, 16_000)).monospace().size(11.0));
                });
        });
    });
}
