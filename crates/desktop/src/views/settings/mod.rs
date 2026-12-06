//! Dedicated Settings & Multi-Provider LLM Gateway configuration screen.
//! Lets the user switch seamlessly between Local Servers (Colibri default, Ollama, llama.cpp, LM Studio, Custom)
//! and Cloud Token Gateways (OpenAI, Claude / Claude Code, DeepSeek, Google Gemini).

mod providers;

pub use providers::provider_accent;

use crate::views::theme::{
    self, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_INDIGO, ACCENT_ROSE, ACCENT_VIOLET, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY,
};
use colibri_ide_core::{ColibriModel, GatewaySettings, LlmProvider};
use colibri_ide_runtime::monitor::SystemSnapshot;
use egui::{Color32, CornerRadius, RichText, Ui};
use providers::{full_width_card, render_provider_grid};
use std::path::Path;

pub enum SettingsAction {
    SelectProvider(LlmProvider),
    SaveAndTest,
    SelectModel(ColibriModel),
    ApplyCustomModel(String),
    AddModelDir,
    RemoveModelDir(usize),
}

#[allow(clippy::too_many_arguments)]
pub fn render_settings_view(
    ui: &mut Ui,
    gateway: &mut GatewaySettings,
    sys: &SystemSnapshot,
    models: &[ColibriModel],
    selected_model_id: &str,
    show_token: &mut bool,
    status_note: Option<&str>,
    settings_path: &Path,
) -> Option<SettingsAction> {
    let mut action = None;

    egui::ScrollArea::vertical()
        .id_salt("settings_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Reserve 8px on the right for the vertical scrollbar so cards never clip at the edge
            let page_w = (ui.available_width() - 8.0).max(360.0);
            ui.set_width(page_w);

            // Top Banner
            full_width_card(ui, page_w, |ui| {
                let banner_w = ui.available_width();
                let active = gateway.active_provider;
                let render_title_and_badges = |ui: &mut Ui| {
                    ui.label(
                        RichText::new("LLM GATEWAY & PROVIDER SETTINGS")
                            .size(14.0)
                            .strong()
                            .color(ACCENT_INDIGO),
                    );
                    theme::pill_badge(ui, active.label(), provider_accent(active));
                    theme::status_dot(
                        ui,
                        if sys.health.online { ACCENT_EMERALD } else { ACCENT_ROSE },
                        sys.health.online,
                    );
                    theme::pill_badge(
                        ui,
                        if sys.health.online { "ONLINE" } else { "OFFLINE" },
                        if sys.health.online { ACCENT_EMERALD } else { ACCENT_ROSE },
                    );
                };
                let render_save_btn = |ui: &mut Ui, act: &mut Option<SettingsAction>| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save & Test Connection")
                                    .size(12.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(ACCENT_EMERALD)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        *act = Some(SettingsAction::SaveAndTest);
                    }
                };
                if banner_w >= 660.0 {
                    ui.horizontal(|ui| {
                        render_title_and_badges(ui);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            render_save_btn(ui, &mut action);
                        });
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        render_title_and_badges(ui);
                        render_save_btn(ui, &mut action);
                    });
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Choose any local LLM server (Colibri by default) or connect a cloud provider token (OpenAI, Claude / Claude Code, DeepSeek, Google Gemini). Each provider remembers its own URL and token independently.",
                    )
                    .size(11.5)
                    .color(TEXT_SECONDARY),
                );
                if let Some(note) = status_note {
                    ui.add_space(4.0);
                    let lower = note.to_lowercase();
                    let is_err = ["error", "offline", "failed", "cannot", "invalid", "token"]
                        .iter()
                        .any(|kw| lower.contains(kw));
                    ui.label(
                        RichText::new(note)
                            .size(11.5)
                            .color(if is_err { ACCENT_ROSE } else { ACCENT_EMERALD }),
                    );
                }
            });

            ui.add_space(10.0);

            // Section 1: Local LLM Servers
            full_width_card(ui, page_w, |ui| {
                ui.label(
                    RichText::new("LOCAL LLM SERVERS")
                        .size(11.5)
                        .strong()
                        .color(ACCENT_CYAN),
                );
                ui.add_space(6.0);
                render_provider_grid(ui, gateway, LlmProvider::local_providers(), &mut action);
            });

            ui.add_space(8.0);

            // Section 2: Cloud API Providers (Token-Based)
            full_width_card(ui, page_w, |ui| {
                ui.label(
                    RichText::new("CLOUD API PROVIDERS (TOKEN)")
                        .size(11.5)
                        .strong()
                        .color(ACCENT_VIOLET),
                );
                ui.add_space(6.0);
                render_provider_grid(ui, gateway, LlmProvider::cloud_providers(), &mut action);
            });

            ui.add_space(10.0);

            // Section 3: Active Gateway Credentials & Model Selection
            let active_provider = gateway.active_provider;
            let accent = provider_accent(active_provider);
            full_width_card(ui, page_w, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("CONFIGURE: {}", active_provider.label().to_uppercase()))
                            .size(13.0)
                            .strong()
                            .color(accent),
                    );
                    if active_provider == LlmProvider::Colibri {
                        theme::pill_badge(ui, "Default Gateway", ACCENT_EMERALD);
                    }
                });
                ui.add_space(2.0);
                ui.label(
                    RichText::new(active_provider.description())
                        .size(11.5)
                        .color(TEXT_MUTED),
                );
                ui.add_space(10.0);

                let content_w = ui.available_width();
                let label_w = 128.0;
                let row_gap = 10.0;
                let field_area_w = (content_w - label_w - row_gap).max(200.0);

                let profile = gateway.active_profile_mut();

                // Row 1: Server / API URL
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(label_w, 24.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new("Server / API URL:").size(12.0).color(TEXT_SECONDARY));
                        },
                    );
                    let reset_btn_w = 78.0;
                    let input_w = (field_area_w - reset_btn_w - 8.0).max(140.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut profile.base_url)
                            .desired_width(input_w)
                            .hint_text(active_provider.default_base_url()),
                    );
                    if ui
                        .add_sized(egui::vec2(reset_btn_w, 24.0), egui::Button::new(RichText::new("Reset URL").size(11.5)))
                        .on_hover_text(format!("Reset to {}", active_provider.default_base_url()))
                        .clicked()
                    {
                        profile.base_url = active_provider.default_base_url().to_string();
                    }
                });

                ui.add_space(6.0);

                // Row 2: API Token / Key
                let tok_label = if active_provider == LlmProvider::AnthropicClaude {
                    "Claude Token:"
                } else {
                    "API Token / Key:"
                };
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(label_w, 24.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new(tok_label).size(12.0).color(TEXT_SECONDARY));
                        },
                    );
                    let has_key = !profile.api_key.is_empty();
                    let btns_w = if has_key { 186.0 } else { 132.0 };
                    let input_w = (field_area_w - btns_w - 8.0).max(140.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut profile.api_key)
                            .password(!*show_token)
                            .desired_width(input_w)
                            .hint_text(active_provider.token_hint()),
                    );
                    if ui
                        .add_sized(
                            egui::vec2(48.0, 24.0),
                            egui::Button::new(RichText::new(if *show_token { "Hide" } else { "Show" }).size(11.5)),
                        )
                        .clicked()
                    {
                        *show_token = !*show_token;
                    }
                    if ui
                        .add_sized(
                            egui::vec2(72.0, 24.0),
                            egui::Button::new(RichText::new("Load ENV").size(11.5)),
                        )
                        .on_hover_text(format!(
                            "Load from environment ({})",
                            active_provider.env_key_names().join(", ")
                        ))
                        .clicked()
                        && let Some(env_tok) = active_provider.read_env_token()
                    {
                        profile.api_key = env_tok;
                    }
                    if has_key
                        && ui
                            .add_sized(
                                egui::vec2(48.0, 24.0),
                                egui::Button::new(RichText::new("Clear").size(11.5).color(ACCENT_ROSE)),
                            )
                            .clicked()
                    {
                        profile.api_key.clear();
                    }
                });

                ui.add_space(6.0);

                // Row 3: Active Model
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(label_w, 24.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new("Active Model:").size(12.0).color(TEXT_SECONDARY));
                        },
                    );
                    let use_btn_w = 82.0;
                    let remaining_w = (field_area_w - use_btn_w - 16.0).max(180.0);
                    let combo_w = (remaining_w * 0.56).clamp(150.0, 280.0);
                    let custom_w = (remaining_w - combo_w - 8.0).max(110.0);

                    let current_lbl = if selected_model_id.is_empty() {
                        "(select model)"
                    } else {
                        selected_model_id
                    };
                    egui::ComboBox::from_id_salt("settings_model_combo")
                        .selected_text(RichText::new(current_lbl).monospace().size(11.5))
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            if models.is_empty() {
                                ui.label(
                                    RichText::new("No models fetched yet — click Save & Test")
                                        .size(11.0)
                                        .color(TEXT_MUTED),
                                );
                            } else {
                                for m in models {
                                    let tag = if m.is_loaded { "[LIVE]" } else { "[DISK]" };
                                    if ui
                                        .selectable_label(
                                            m.id == selected_model_id,
                                            format!("{tag} {} ({})", m.display_name, m.id),
                                        )
                                        .clicked()
                                    {
                                        profile.preferred_model = m.id.clone();
                                        action = Some(SettingsAction::SelectModel(m.clone()));
                                    }
                                }
                            }
                        });

                    ui.add(
                        egui::TextEdit::singleline(&mut profile.preferred_model)
                            .desired_width(custom_w)
                            .hint_text("or custom model ID..."),
                    );
                    if ui
                        .add_sized(
                            egui::vec2(use_btn_w, 24.0),
                            egui::Button::new(RichText::new("Use Model").size(11.5).color(Color32::WHITE))
                                .fill(ACCENT_INDIGO)
                                .corner_radius(CornerRadius::same(6)),
                        )
                        .clicked()
                        && !profile.preferred_model.trim().is_empty()
                    {
                        action = Some(SettingsAction::ApplyCustomModel(
                            profile.preferred_model.trim().to_string(),
                        ));
                    }
                });

                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save & Connect")
                                    .size(12.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(ACCENT_INDIGO)
                            .corner_radius(CornerRadius::same(7)),
                        )
                        .clicked()
                    {
                        action = Some(SettingsAction::SaveAndTest);
                    }
                    ui.label(
                        RichText::new(format!("Saved locally (0600): {}", settings_path.display()))
                            .size(10.5)
                            .monospace()
                            .color(TEXT_MUTED),
                    );
                });
            });

            // Section 4: Colibri Local Engine Options (when Colibri is active)
            if gateway.active_provider == LlmProvider::Colibri {
                ui.add_space(10.0);
                full_width_card(ui, page_w, |ui| {
                    ui.label(
                        RichText::new("COLIBRI LOCAL ENGINE LAUNCH OPTIONS")
                            .size(12.0)
                            .strong()
                            .color(ACCENT_CYAN),
                    );
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("KV Slots:").size(12.0).color(TEXT_SECONDARY));
                        ui.add(egui::DragValue::new(&mut gateway.kv_slots).range(1..=8));
                        ui.add_space(12.0);
                        ui.label(RichText::new("Context (--ctx):").size(12.0).color(TEXT_SECONDARY));
                        egui::ComboBox::from_id_salt("set_ctx_len")
                            .selected_text(if gateway.ctx_len == 0 {
                                "Auto".to_string()
                            } else {
                                gateway.ctx_len.to_string()
                            })
                            .width(96.0)
                            .show_ui(ui, |ui| {
                                for &c in &[0u64, 16384, 32768, 65536, 131072] {
                                    ui.selectable_value(
                                        &mut gateway.ctx_len,
                                        c,
                                        if c == 0 { "Auto".to_string() } else { c.to_string() },
                                    );
                                }
                            });
                        ui.add_space(12.0);
                        ui.label(RichText::new("GPU:").size(12.0).color(TEXT_SECONDARY));
                        egui::ComboBox::from_id_salt("set_gpu_mode")
                            .selected_text(gateway.gpu_mode.as_str())
                            .width(86.0)
                            .show_ui(ui, |ui| {
                                for g in ["auto", "none"] {
                                    if ui.selectable_label(gateway.gpu_mode == g, g).clicked() {
                                        gateway.gpu_mode = g.to_string();
                                    }
                                }
                            });
                    });

                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Extra Local Model Directories:").size(11.5).color(TEXT_SECONDARY));
                        if ui.small_button("+ Add Folder").clicked() {
                            action = Some(SettingsAction::AddModelDir);
                        }
                    });
                    if gateway.extra_model_dirs.is_empty() {
                        ui.label(
                            RichText::new("Default scan: ~/colibri-models")
                                .size(11.0)
                                .monospace()
                                .color(TEXT_MUTED),
                        );
                    } else {
                        for (idx, dir) in gateway.extra_model_dirs.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(dir.display().to_string()).monospace().size(11.0).color(TEXT_PRIMARY));
                                if ui.small_button(RichText::new("×").color(ACCENT_ROSE)).clicked() {
                                    action = Some(SettingsAction::RemoveModelDir(idx));
                                }
                            });
                        }
                    }
                });
            }

            // Section 5: Inference Defaults
            ui.add_space(10.0);
            full_width_card(ui, page_w, |ui| {
                ui.label(
                    RichText::new("INFERENCE DEFAULTS")
                        .size(12.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Temperature:").size(12.0).color(TEXT_SECONDARY));
                    ui.add(egui::Slider::new(&mut gateway.temperature, 0.0..=1.5).fixed_decimals(2));
                });
            });

            ui.add_space(12.0);
        });

    action
}
