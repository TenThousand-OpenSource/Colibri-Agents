//! Built-in Testing Browser view: toolbar, responsive viewport switcher, and sub-tab router.

mod tabs;

use crate::views::theme::{
    self, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_INDIGO, ACCENT_ROSE, ACCENT_VIOLET,
    BG_ELEVATED, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use colibri_ide_runtime::browser::{BrowserScreenshot, TestingBrowser};
use egui::{Color32, ColorImage, RichText, TextureHandle, TextureOptions, Ui};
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
    ApplyViewport { width: u32, height: u32 },
    InteractClick { x: f64, y: f64 },
    InteractScroll { x: f64, y: f64, dx: f64, dy: f64 },
    InteractType { text: String, submit: bool },
    InteractKey(String),
    RefreshFrame,
    ApiRequest { method: String, url: String, body: String },
    AskAgentToTestUrl(String),
}

#[allow(clippy::too_many_arguments)]
pub fn render_browser_view(
    ui: &mut Ui,
    browser: &TestingBrowser,
    cache: &mut BrowserTextureCache,
    url_input: &mut String,
    type_input: &mut String,
    sub_tab: &mut BrowserSubTab,
    render_visual: &mut bool,
    api_method: &mut String,
    api_body: &mut String,
) -> Option<BrowserAction> {
    let mut action = None;
    let page = browser.current_page();
    let net_log = browser.network_log();

    if let Some(ref p) = page
        && !p.final_url.is_empty()
        && cache.last_synced_url != p.final_url
    {
        cache.last_synced_url = p.final_url.clone();
        *url_input = p.final_url.clone();
    }
    if browser.is_loading() || browser.is_interacting() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
    }

    theme::card_frame().show(ui, |ui| {
        // Row 1: Navigation + URL bar
        ui.horizontal(|ui| {
            if ui.add_enabled(browser.can_go_back(), egui::Button::new("◀")).clicked() {
                action = Some(BrowserAction::GoBack);
            }
            if ui.add_enabled(browser.can_go_forward(), egui::Button::new("▶")).clicked() {
                action = Some(BrowserAction::GoForward);
            }
            if ui.button("↻").on_hover_text("Reload page").clicked() && !url_input.trim().is_empty() {
                action = Some(BrowserAction::Navigate {
                    url: url_input.clone(),
                    visual: *render_visual,
                    push_history: false,
                });
            }
            let url_w = (ui.available_width() - 95.0).max(140.0);
            let resp = ui.add(
                egui::TextEdit::singleline(url_input)
                    .desired_width(url_w)
                    .hint_text("https://... or http://127.0.0.1:3000"),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui
                .add(egui::Button::new(RichText::new("Go").color(Color32::WHITE)).fill(ACCENT_INDIGO))
                .clicked()
                || enter)
                && !url_input.trim().is_empty()
            {
                action = Some(BrowserAction::Navigate {
                    url: url_input.clone(),
                    visual: *render_visual,
                    push_history: true,
                });
            }
            if browser.is_loading() || browser.is_interacting() {
                ui.spinner();
            }
        });

        // Row 2: Live CDP toggle, Responsive Viewport switcher, Sub-tabs, Ask Agent
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let prev_vis = *render_visual;
            ui.checkbox(render_visual, "Live CDP");
            if *render_visual && !prev_vis && !url_input.trim().is_empty() {
                action = Some(BrowserAction::Navigate {
                    url: url_input.clone(),
                    visual: true,
                    push_history: false,
                });
            }

            let (vw, vh) = browser.viewport();
            egui::ComboBox::from_id_salt("browser_vp")
                .selected_text(format!("📐 {vw}×{vh}"))
                .width(116.0)
                .show_ui(ui, |ui| {
                    for (w, h, lbl) in [
                        (1440, 900, "1440×900 Desktop"),
                        (1280, 800, "1280×800 Laptop"),
                        (1024, 768, "1024×768 Tablet"),
                        (390, 844, "390×844 Mobile"),
                    ] {
                        if ui.selectable_label(vw == w && vh == h, lbl).clicked() {
                            action = Some(BrowserAction::ApplyViewport { width: w, height: h });
                        }
                    }
                });

            ui.separator();
            for (tab, lbl) in [
                (BrowserSubTab::Visual, "🖥 Interactive"),
                (BrowserSubTab::DomLinks, "📝 DOM & Links"),
                (BrowserSubTab::Console, "🧪 Console"),
                (BrowserSubTab::NetworkApi, "🌐 Network & API"),
                (BrowserSubTab::SourceHeaders, "<> Source"),
            ] {
                let active = *sub_tab == tab;
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(lbl)
                                .size(11.0)
                                .color(if active { Color32::WHITE } else { TEXT_SECONDARY }),
                        )
                        .fill(if active { ACCENT_INDIGO } else { BG_ELEVATED }),
                    )
                    .clicked()
                {
                    *sub_tab = tab;
                }
            }

            ui.separator();
            if ui.button("🤖 Ask Agent").clicked() {
                let target = page.as_ref().map(|p| p.final_url.clone()).unwrap_or_else(|| url_input.clone());
                action = Some(BrowserAction::AskAgentToTestUrl(target));
            }
        });

        // Row 3: Quick Test URLs
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Quick:").size(10.5).color(TEXT_MUTED));
            for preset in [
                "http://127.0.0.1:8000/health",
                "http://127.0.0.1:3000",
                "http://127.0.0.1:5173",
                "http://127.0.0.1:8080",
            ] {
                if ui.small_button(preset).clicked() {
                    *url_input = preset.to_string();
                    action = Some(BrowserAction::Navigate {
                        url: preset.to_string(),
                        visual: *render_visual,
                        push_history: true,
                    });
                }
            }
        });
    });

    if let Some(err) = browser.last_error() {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("⚠ {err}")).color(ACCENT_ROSE).size(12.0));
    }

    if let Some(ref p) = page {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let sc = if p.status < 300 {
                ACCENT_EMERALD
            } else if p.status < 400 {
                ACCENT_AMBER
            } else {
                ACCENT_ROSE
            };
            theme::pill_badge(ui, &format!("HTTP {}", p.status), sc);
            theme::pill_badge(ui, &format!("{} ms", p.latency_ms), ACCENT_CYAN);
            theme::pill_badge(ui, &format!("{} B", p.raw_body.len()), ACCENT_VIOLET);
            ui.label(RichText::new(&p.title).strong().color(TEXT_PRIMARY));
        });
    }

    ui.add_space(6.0);
    let tab_action = match *sub_tab {
        BrowserSubTab::Visual => render_visual_tab(ui, browser, cache, type_input, page.as_ref()),
        BrowserSubTab::DomLinks => render_dom_links_tab(ui, page.as_ref(), url_input, *render_visual),
        BrowserSubTab::Console => {
            render_console_tab(ui, browser);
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

    action.or(tab_action)
}
