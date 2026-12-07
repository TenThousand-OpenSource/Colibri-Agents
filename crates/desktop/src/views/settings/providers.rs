//! Responsive provider selection card grid and card layout helpers for Settings.

use super::SettingsAction;
use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_violet, bg_card,
    border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_core::{ClaudeAuthMode, GatewaySettings, LlmProvider};
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};

/// Renders a standard `theme::card_frame()` forced cleanly to 100% of `page_w`.
pub(super) fn full_width_card(ui: &mut Ui, page_w: f32, add_contents: impl FnOnce(&mut Ui)) {
    let inner_w = (page_w - 24.0).max(260.0);
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(inner_w);
        ui.set_max_width(inner_w);
        add_contents(ui);
    });
}

/// Renders providers as an aligned, responsive equal-width, equal-height card grid
/// that never overflows horizontally or creates mismatched staggered rows.
pub(super) fn render_provider_grid(
    ui: &mut Ui,
    gateway: &GatewaySettings,
    providers: &[LlmProvider],
    action: &mut Option<SettingsAction>,
) {
    let avail_w = ui.available_width().max(240.0);
    let gap = 8.0_f32;
    let min_card_w = 178.0_f32;
    let cols = (((avail_w + gap) / (min_card_w + gap)).floor() as usize)
        .clamp(1, providers.len().min(5));
    let card_w = ((avail_w - gap * (cols.saturating_sub(1) as f32)) / cols as f32)
        .floor()
        .max(150.0);
    let card_h = 58.0_f32;

    for (row_idx, chunk) in providers.chunks(cols).enumerate() {
        if row_idx > 0 {
            ui.add_space(gap);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &prov in chunk {
                let selected = gateway.active_provider == prov;
                let accent = provider_accent(prov);
                let prof = gateway.profile(prov);
                let has_token = !prof.api_key.trim().is_empty();

                let fill = if selected {
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 38)
                } else {
                    bg_card()
                };
                let stroke = Stroke::new(
                    if selected { 1.5_f32 } else { 1.0_f32 },
                    if selected { accent } else { border_subtle() },
                );

                let resp = ui
                    .allocate_ui_with_layout(
                        egui::vec2(card_w, card_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::Frame::new()
                                .fill(fill)
                                .stroke(stroke)
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(egui::Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    let inner_w = (card_w - 20.0).max(120.0);
                                    let inner_h = (card_h - 16.0).max(34.0);
                                    ui.set_min_size(egui::vec2(inner_w, inner_h));
                                    ui.set_max_size(egui::vec2(inner_w, inner_h));

                                    ui.horizontal(|ui| {
                                        theme::status_dot(
                                            ui,
                                            if selected { accent } else { text_muted() },
                                            selected,
                                        );
                                        ui.label(
                                            RichText::new(prov.short_name())
                                                .size(12.5)
                                                .strong()
                                                .color(if selected {
                                                    if theme::is_dark() { Color32::WHITE } else { accent }
                                                } else {
                                                    text_primary()
                                                }),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if selected {
                                                    theme::pill_badge(ui, "ACTIVE", accent);
                                                } else if prov == LlmProvider::AnthropicClaude
                                                    && gateway.claude_auth_mode
                                                        == ClaudeAuthMode::ClaudeCodeSubscription
                                                {
                                                    theme::pill_badge(ui, "Claude Sub", accent_amber());
                                                } else if prov.requires_api_key() {
                                                    if has_token {
                                                        theme::pill_badge(ui, "Key Set", accent_emerald());
                                                    } else {
                                                        theme::pill_badge(ui, "Token", Color32::from_rgb(129, 140, 248));
                                                    }
                                                } else if prov == LlmProvider::Colibri {
                                                    theme::pill_badge(ui, "Default", accent_indigo());
                                                }
                                            },
                                        );
                                    });

                                    ui.add_space(4.0);

                                    let max_chars = ((inner_w / 6.4).floor() as usize).max(16);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(colibri_ide_core::ellipsis(&prof.base_url, max_chars))
                                                .monospace()
                                                .size(10.2)
                                                .color(if selected { text_secondary() } else { text_muted() }),
                                        )
                                        .truncate(),
                                    );
                                });
                        },
                    )
                    .response
                    .interact(egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(prov.description());

                if resp.clicked() {
                    *action = Some(SettingsAction::SelectProvider(prov));
                }
            }
        });
    }
}

pub fn provider_accent(provider: LlmProvider) -> Color32 {
    match provider {
        LlmProvider::Colibri => accent_indigo(),
        LlmProvider::Ollama | LlmProvider::LlamaCpp | LlmProvider::LmStudio | LlmProvider::CustomLocal => accent_cyan(),
        LlmProvider::OpenAi => accent_emerald(),
        LlmProvider::AnthropicClaude => accent_amber(),
        LlmProvider::DeepSeek => Color32::from_rgb(56, 189, 248),
        LlmProvider::Gemini => accent_violet(),
    }
}
