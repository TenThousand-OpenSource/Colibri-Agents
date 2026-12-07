//! Built-in Native WebKit Browser (hardware-accelerated `WKWebView` on macOS,
//! with automatic headless-CDP fallback on other platforms / tests), Chrome-style
//! Device Dimensions / Fit-to-Window / Network Throttling toolbar, live JS console capture,
//! DOM & Links inspector, and Network/API tester.

pub mod device;
pub mod native;
mod tabs;

pub use device::{BrowserDeviceState, DevicePreset, ThrottlingPreset, ZoomPreset};
pub use native::{NativeConsoleEntry, NativeWebView, ThrottleProfile, normalize_browser_url};

use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    bg_canvas, bg_elevated, border_strong, text_muted, text_primary, text_secondary,
};
use colibri_ide_runtime::browser::{BrowserScreenshot, TestingBrowser};
use egui::{
    Color32, ColorImage, CornerRadius, Rect, RichText, Stroke, TextureHandle, TextureOptions, Ui,
};
use std::path::Path;
use tabs::{
    render_console_tab, render_dom_links_tab, render_network_api_tab, render_source_headers_tab,
    render_visual_tab,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserSubTab {
    Visual,
    DomLinks,
    Console,
    NetworkApi,
    SourceHeaders,
}

#[derive(Default)]
pub struct BrowserTextureCache {
    pub shot_id: u64,
    pub texture: Option<TextureHandle>,
    pub last_synced_url: String,
    pub last_click_rel: Option<(f32, f32, f64)>,
    pub last_scroll_sent_at: f64,
    pub device: BrowserDeviceState,
    pub last_native_url: String,
}

impl BrowserTextureCache {
    pub fn sync(&mut self, ctx: &egui::Context, shot: &BrowserScreenshot) {
        if self.shot_id == shot.id && self.texture.is_some() {
            return;
        }
        let img = ColorImage::from_rgba_unmultiplied([shot.width, shot.height], &shot.rgba);
        self.texture = Some(ctx.load_texture(
            format!("browser_shot_{}", shot.id),
            img,
            TextureOptions::LINEAR,
        ));
        self.shot_id = shot.id;
    }
}

pub enum BrowserAction {
    Navigate { url: String, visual: bool, push_history: bool },
    GoBack,
    GoForward,
    Reload,
    StopLoading,
    OpenExternal(String),
    ApplyViewport { width: u32, height: u32 },
    InteractClick { x: f64, y: f64 },
    InteractScroll { x: f64, y: f64, dx: f64, dy: f64 },
    InteractType { text: String, submit: bool },
    InteractKey(String),
    RefreshFrame,
    ApiRequest { method: String, url: String, body: String },
    AskAgentToTestUrl(String),
}

pub struct BrowserViewResult {
    pub action: Option<BrowserAction>,
    /// Exact logical viewport rectangle where the native `WKWebView` should be positioned this frame.
    pub native_rect: Option<Rect>,
    /// WebKit `pageZoom` factor (Fit-to-window or explicit zoom preset).
    pub page_zoom: f64,
    /// Whether to emulate a mobile User-Agent string.
    pub mobile_ua: bool,
    /// Active network throttling profile.
    pub throttle: ThrottleProfile,
}

#[allow(clippy::too_many_arguments)]
pub fn render_browser_view(
    ui: &mut Ui,
    browser: &TestingBrowser,
    native_wv: &NativeWebView,
    cache: &mut BrowserTextureCache,
    url_input: &mut String,
    type_input: &mut String,
    sub_tab: &mut BrowserSubTab,
    render_visual: &mut bool,
    api_method: &mut String,
    api_body: &mut String,
    _workspace: Option<&Path>,
) -> BrowserViewResult {
    let mut action = None;
    let mut native_rect = None;
    let mut page_zoom = 1.0_f64;
    let native_active = native_wv.is_attached();
    let page = browser.current_page();
    let net_log = browser.network_log();

    // Sync URL bar when the user clicks links inside the native WebView
    if native_active
        && !native_wv.state.url.is_empty()
        && cache.last_native_url != native_wv.state.url
    {
        cache.last_native_url = native_wv.state.url.clone();
        *url_input = native_wv.state.url.clone();
    } else if !native_active
        && let Some(ref p) = page
        && !p.final_url.is_empty()
        && cache.last_synced_url != p.final_url
    {
        cache.last_synced_url = p.final_url.clone();
        *url_input = p.final_url.clone();
    }

    let is_loading = if native_active {
        native_wv.state.is_loading
    } else {
        browser.is_loading() || browser.is_interacting()
    };
    if is_loading {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(60));
    }

    let can_back = if native_active {
        native_wv.state.can_go_back
    } else {
        browser.can_go_back()
    };
    let can_fwd = if native_active {
        native_wv.state.can_go_forward
    } else {
        browser.can_go_forward()
    };

    theme::card_frame().show(ui, |ui| {
        // Row 1: Navigation + URL bar + Go + External
        ui.horizontal(|ui| {
            if ui
                .add_enabled(can_back, egui::Button::new("◀"))
                .on_hover_text("Back")
                .clicked()
            {
                action = Some(BrowserAction::GoBack);
            }
            if ui
                .add_enabled(can_fwd, egui::Button::new("▶"))
                .on_hover_text("Forward")
                .clicked()
            {
                action = Some(BrowserAction::GoForward);
            }
            if is_loading && native_active {
                if ui.button("×").on_hover_text("Stop loading").clicked() {
                    action = Some(BrowserAction::StopLoading);
                }
            } else if ui.button("↻").on_hover_text("Reload page").clicked()
                && !url_input.trim().is_empty()
            {
                action = Some(if native_active {
                    BrowserAction::Reload
                } else {
                    BrowserAction::Navigate {
                        url: url_input.clone(),
                        visual: *render_visual,
                        push_history: false,
                    }
                });
            }
            let url_w = (ui.available_width() - 160.0).max(140.0);
            let resp = ui.add(
                egui::TextEdit::singleline(url_input)
                    .desired_width(url_w)
                    .hint_text("https://... , http://127.0.0.1:3000 , or file:///path/index.html"),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui
                .add(
                    egui::Button::new(RichText::new("Go").color(Color32::WHITE))
                        .fill(accent_indigo()),
                )
                .clicked()
                || enter)
                && !url_input.trim().is_empty()
            {
                *sub_tab = BrowserSubTab::Visual;
                action = Some(BrowserAction::Navigate {
                    url: url_input.clone(),
                    visual: *render_visual,
                    push_history: true,
                });
            }
            if ui
                .button("External")
                .on_hover_text("Open current URL in system browser")
                .clicked()
                && !url_input.trim().is_empty()
            {
                action = Some(BrowserAction::OpenExternal(url_input.clone()));
            }
            if is_loading {
                ui.spinner();
            }
        });

        // Native loading progress bar
        if native_active && native_wv.state.is_loading {
            ui.add_space(4.0);
            theme::progress_bar(ui, native_wv.state.progress.max(0.08), accent_indigo(), 3.0);
        }

        // Row 2: Sub-tabs + Ask Agent (and CDP fallback toggle only when native WebView isn't active)
        ui.add_space(5.0);
        ui.horizontal_wrapped(|ui| {
            if !native_active {
                let prev_vis = *render_visual;
                ui.checkbox(render_visual, "Live CDP");
                if *render_visual && !prev_vis && !url_input.trim().is_empty() {
                    action = Some(BrowserAction::Navigate {
                        url: url_input.clone(),
                        visual: true,
                        push_history: false,
                    });
                }
                ui.separator();
            }

            let console_count = native_wv.console_logs.len() + browser.cdp().console_logs().len();
            let console_lbl = if console_count > 0 {
                format!("Console ({console_count})")
            } else {
                "Console".to_string()
            };
            for (tab, lbl) in [
                (BrowserSubTab::Visual, "Live Browser".to_string()),
                (BrowserSubTab::DomLinks, "DOM & Links".to_string()),
                (BrowserSubTab::Console, console_lbl),
                (BrowserSubTab::NetworkApi, "Network & API".to_string()),
                (BrowserSubTab::SourceHeaders, "Source".to_string()),
            ] {
                let active = *sub_tab == tab;
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(lbl)
                                .size(11.0)
                                .color(if active { Color32::WHITE } else { text_secondary() }),
                        )
                        .fill(if active { accent_indigo() } else { bg_elevated() })
                        .corner_radius(CornerRadius::same(6)),
                    )
                    .clicked()
                {
                    *sub_tab = tab;
                }
            }

            ui.separator();
            if ui
                .button("Ask Agent")
                .on_hover_text("Ask AI agent to inspect & test this URL")
                .clicked()
            {
                let target = if native_active && !native_wv.state.url.is_empty() {
                    native_wv.state.url.clone()
                } else {
                    page.as_ref()
                        .map(|p| p.final_url.clone())
                        .unwrap_or_else(|| url_input.clone())
                };
                action = Some(BrowserAction::AskAgentToTestUrl(target));
            }
        });

        // Row 3: Chrome DevTools-style Device Toolbar (Dimensions dropdown, W × H, Fit to window / Zoom, Throttling)
        if *sub_tab == BrowserSubTab::Visual {
            ui.add_space(5.0);
            let vp_changed = device::render_device_toolbar(ui, &mut cache.device, native_wv);
            if vp_changed && !native_active {
                action = Some(BrowserAction::ApplyViewport {
                    width: cache.device.width,
                    height: cache.device.height,
                });
            }
        }
    });

    // Status / Error line
    let active_err = if native_active {
        native_wv.state.last_error.as_deref()
    } else {
        None
    }
    .filter(|s| !s.is_empty());
    if let Some(err) = active_err {
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("Error: {err}"))
                .color(accent_rose())
                .size(11.5),
        );
    } else if !native_active
        && let Some(err) = browser.last_error()
    {
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("Error: {err}"))
                .color(accent_rose())
                .size(11.5),
        );
    }

    // Compact title / HTTP metadata strip
    let live_title = if native_active && !native_wv.state.title.is_empty() {
        Some(native_wv.state.title.as_str())
    } else {
        page.as_ref()
            .map(|p| p.title.as_str())
            .filter(|t| !t.is_empty())
    };
    if live_title.is_some() || page.is_some() {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if let Some(ref p) = page {
                let sc = if p.status < 300 {
                    accent_emerald()
                } else if p.status < 400 {
                    accent_amber()
                } else {
                    accent_rose()
                };
                theme::pill_badge(ui, &format!("HTTP {}", p.status), sc);
                theme::pill_badge(ui, &format!("{} ms", p.latency_ms), accent_cyan());
                theme::pill_badge(ui, &format!("{} B", p.raw_body.len()), accent_violet());
            }
            if let Some(t) = live_title {
                ui.label(RichText::new(t).strong().size(11.8).color(text_primary()));
            }
        });
    }

    ui.add_space(6.0);
    let tab_action = match *sub_tab {
        BrowserSubTab::Visual => {
            if native_active {
                let avail = ui.available_size();
                let container_size = egui::vec2(avail.x.max(240.0), avail.y.max(220.0));
                let (container_rect, _) =
                    ui.allocate_exact_size(container_size, egui::Sense::hover());

                let resolved = cache.device.resolve_viewport(container_rect.size());
                page_zoom = resolved.page_zoom;

                let target_rect = if resolved.is_framed_device {
                    Rect::from_center_size(container_rect.center(), resolved.frame_size)
                } else {
                    container_rect.shrink(2.0)
                };

                // Paint crisp subtle canvas behind/around the native WKWebView viewport
                ui.painter().rect(
                    container_rect,
                    CornerRadius::same(10),
                    bg_canvas(),
                    Stroke::new(1.0_f32, border_strong()),
                    egui::StrokeKind::Inside,
                );
                if resolved.is_framed_device {
                    ui.painter().rect_stroke(
                        target_rect.expand(1.5),
                        CornerRadius::same(10),
                        Stroke::new(1.5_f32, accent_cyan()),
                        egui::StrokeKind::Outside,
                    );
                }
                if native_wv.state.url.is_empty() && !native_wv.state.is_loading {
                    ui.painter().text(
                        target_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Enter a URL above to start browsing",
                        egui::FontId::proportional(13.0),
                        text_muted(),
                    );
                }
                native_rect = Some(target_rect);
                None
            } else {
                render_visual_tab(ui, browser, cache, type_input, page.as_ref())
            }
        }
        BrowserSubTab::DomLinks => {
            render_dom_links_tab(ui, page.as_ref(), url_input, *render_visual)
        }
        BrowserSubTab::Console => {
            render_console_tab(ui, browser, &native_wv.console_logs);
            None
        }
        BrowserSubTab::NetworkApi => {
            render_network_api_tab(ui, &net_log, url_input, api_method, api_body)
        }
        BrowserSubTab::SourceHeaders => {
            render_source_headers_tab(ui, page.as_ref());
            None
        }
    };

    BrowserViewResult {
        action: action.or(tab_action),
        native_rect,
        page_zoom,
        mobile_ua: cache.device.preset.is_mobile_ua(),
        throttle: cache.device.throttle_profile(),
    }
}
