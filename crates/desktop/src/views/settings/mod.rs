//! Dedicated Settings & Multi-Provider LLM Gateway configuration screen.
//! Lets the user switch seamlessly between Local Servers (Colibri default, Ollama, llama.cpp, LM Studio, Custom)
//! and Cloud Token Gateways (OpenAI, Claude / Claude Code, DeepSeek, Google Gemini).

mod providers;

pub use providers::provider_accent;

use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    bg_canvas, bg_elevated, border_strong, border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_core::{ClaudeAuthMode, ColibriModel, GatewaySettings, LlmProvider, UiThemeMode};
use colibri_ide_llm::ClaudeCliAuthStatus;
use colibri_ide_runtime::monitor::SystemSnapshot;
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};
use providers::{full_width_card, render_provider_grid};
use std::path::Path;

pub enum SettingsAction {
    SelectProvider(LlmProvider),
    SetClaudeAuthMode(ClaudeAuthMode),
    ClaudeCodeLogin,
    ClaudeCodeLogout,
    ClaudeCodeCheckStatus,
    SetTheme(UiThemeMode),
    SaveAndTest,
    LoadEnv,
    RefreshModels,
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
    is_busy: bool,
    claude_cli_auth: &ClaudeCliAuthStatus,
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
                            .color(accent_indigo()),
                    );
                    theme::pill_badge(ui, active.label(), provider_accent(active));
                    theme::status_dot(
                        ui,
                        if sys.health.online { accent_emerald() } else { accent_rose() },
                        sys.health.online,
                    );
                    theme::pill_badge(
                        ui,
                        if sys.health.online { "ONLINE" } else { "OFFLINE" },
                        if sys.health.online { accent_emerald() } else { accent_rose() },
                    );
                };
                let render_save_btn = |ui: &mut Ui, act: &mut Option<SettingsAction>| {
                    if is_busy {
                        ui.spinner();
                    }
                    if ui
                        .add_enabled(
                            !is_busy,
                            egui::Button::new(
                                RichText::new(if is_busy { "Connecting..." } else { "Save & Test Connection" })
                                    .size(12.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(accent_emerald())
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
                    .color(text_secondary()),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Appearance / Theme:")
                            .size(11.5)
                            .strong()
                            .color(text_secondary()),
                    );
                    for &mode in UiThemeMode::all() {
                        let tip = match mode {
                            UiThemeMode::System => "Automatically match macOS / OS appearance",
                            UiThemeMode::Light => "Force Light theme",
                            UiThemeMode::Dark => "Force Dark theme",
                        };
                        if theme::theme_mode_pill_button(
                            ui,
                            mode,
                            gateway.theme_mode == mode,
                            true,
                            tip,
                        )
                        .clicked()
                        {
                            gateway.theme_mode = mode;
                            action = Some(SettingsAction::SetTheme(mode));
                        }
                    }
                });
                if let Some(note) = status_note {
                    ui.add_space(4.0);
                    render_status_note(ui, note, is_busy);
                }
            });

            ui.add_space(10.0);

            // Section 1: Local LLM Servers
            full_width_card(ui, page_w, |ui| {
                ui.label(
                    RichText::new("LOCAL LLM SERVERS")
                        .size(11.5)
                        .strong()
                        .color(accent_cyan()),
                );
                ui.add_space(6.0);
                ui.add_enabled_ui(!is_busy, |ui| {
                    render_provider_grid(ui, gateway, LlmProvider::local_providers(), &mut action);
                });
            });

            ui.add_space(8.0);

            // Section 2: Cloud API Providers (Token-Based)
            full_width_card(ui, page_w, |ui| {
                ui.label(
                    RichText::new("CLOUD API PROVIDERS (TOKEN)")
                        .size(11.5)
                        .strong()
                        .color(accent_violet()),
                );
                ui.add_space(6.0);
                ui.add_enabled_ui(!is_busy, |ui| {
                    render_provider_grid(ui, gateway, LlmProvider::cloud_providers(), &mut action);
                });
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
                        theme::pill_badge(ui, "Default Gateway", accent_emerald());
                    }
                });
                ui.add_space(2.0);
                ui.label(
                    RichText::new(active_provider.description())
                        .size(11.5)
                        .color(text_muted()),
                );
                ui.add_space(10.0);

                let content_w = ui.available_width();
                let label_w = 128.0;
                let row_gap = 10.0;
                let field_area_w = (content_w - label_w - row_gap).max(200.0);

                let claude_mode = gateway.claude_auth_mode;
                let use_claude_sub = active_provider == LlmProvider::AnthropicClaude
                    && claude_mode == ClaudeAuthMode::ClaudeCodeSubscription;
                let profile = gateway.active_profile_mut();

                ui.add_enabled_ui(!is_busy, |ui| {
                // Mutually exclusive Claude authentication selector: Subscription OR Anthropic API Key
                if active_provider == LlmProvider::AnthropicClaude {
                    ui.horizontal_wrapped(|ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(label_w, 24.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.label(RichText::new("Auth Method:").size(12.0).color(text_secondary()));
                            },
                        );
                        for mode in [ClaudeAuthMode::ClaudeCodeSubscription, ClaudeAuthMode::ApiKey] {
                            let active = claude_mode == mode;
                            let tip = match mode {
                                ClaudeAuthMode::ClaudeCodeSubscription => {
                                    "Use your Claude Pro / Max / Ultra subscription via official Claude Code login (API key is ignored)"
                                }
                                ClaudeAuthMode::ApiKey => {
                                    "Use a pay-as-you-go Anthropic API key from console.anthropic.com (subscription is ignored)"
                                }
                            };
                            let btn = egui::Button::new(
                                RichText::new(mode.label())
                                    .size(11.5)
                                    .strong()
                                    .color(if active { Color32::WHITE } else { text_primary() }),
                            )
                            .fill(if active { accent_amber() } else { bg_elevated() })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if active { accent_amber() } else { border_subtle() },
                            ))
                            .corner_radius(CornerRadius::same(7));
                            if ui.add(btn).on_hover_text(tip).clicked() && !active {
                                action = Some(SettingsAction::SetClaudeAuthMode(mode));
                            }
                        }
                    });
                    ui.add_space(8.0);
                }

                if use_claude_sub {
                    render_claude_subscription_panel(ui, claude_cli_auth, &mut action);
                    ui.add_space(8.0);
                } else {
                // Row 1: Server / API URL
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(label_w, 24.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new("Server / API URL:").size(12.0).color(text_secondary()));
                        },
                    );
                    let reset_btn_w = 78.0;
                    let input_w = (field_area_w - reset_btn_w - 8.0).max(140.0);
                    let url_resp = ui.add(
                        egui::TextEdit::singleline(&mut profile.base_url)
                            .desired_width(input_w)
                            .hint_text(active_provider.default_base_url()),
                    );
                    if url_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        action = Some(SettingsAction::SaveAndTest);
                    }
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
                    "Anthropic API Key:"
                } else {
                    "API Token / Key:"
                };
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(label_w, 24.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new(tok_label).size(12.0).color(text_secondary()));
                        },
                    );
                    let has_key = !profile.api_key.is_empty();
                    let btns_w = if has_key { 186.0 } else { 132.0 };
                    let input_w = (field_area_w - btns_w - 8.0).max(140.0);
                    let key_resp = ui.add(
                        egui::TextEdit::singleline(&mut profile.api_key)
                            .password(!*show_token)
                            .desired_width(input_w)
                            .hint_text(active_provider.token_hint()),
                    );
                    if key_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        action = Some(SettingsAction::SaveAndTest);
                    }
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
                            "Load token from ENV, .env, or shell profile ({}) & fetch models",
                            active_provider.env_key_names().join(", ")
                        ))
                        .clicked()
                    {
                        action = Some(SettingsAction::LoadEnv);
                    }
                    if has_key
                        && ui
                            .add_sized(
                                egui::vec2(48.0, 24.0),
                                egui::Button::new(RichText::new("Clear").size(11.5).color(accent_rose())),
                            )
                            .clicked()
                    {
                        profile.api_key.clear();
                    }
                });

                ui.add_space(6.0);
                }

                // Row 3: Active Model
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(label_w, 24.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new("Active Model:").size(12.0).color(text_secondary()));
                        },
                    );
                    let fetch_btn_w = 28.0;
                    let use_btn_w = 82.0;
                    let remaining_w = (field_area_w - fetch_btn_w - use_btn_w - 22.0).max(160.0);
                    let combo_w = (remaining_w * 0.56).clamp(140.0, 270.0);
                    let custom_w = (remaining_w - combo_w - 8.0).max(100.0);

                    let current_lbl = if !selected_model_id.is_empty() {
                        selected_model_id
                    } else if !profile.preferred_model.is_empty() {
                        profile.preferred_model.as_str()
                    } else {
                        "(select model)"
                    };
                    egui::ComboBox::from_id_salt("settings_model_combo")
                        .selected_text(RichText::new(current_lbl).monospace().size(11.5))
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            if models.is_empty() {
                                ui.label(
                                    RichText::new("No models loaded yet — click ↻ or Save & Connect")
                                        .size(11.0)
                                        .color(text_muted()),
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

                    if ui
                        .add_sized(
                            egui::vec2(fetch_btn_w, 24.0),
                            egui::Button::new(RichText::new("↻").size(13.0)),
                        )
                        .on_hover_text("Save credentials & fetch available models")
                        .clicked()
                    {
                        action = Some(SettingsAction::RefreshModels);
                    }

                    let custom_resp = ui.add(
                        egui::TextEdit::singleline(&mut profile.preferred_model)
                            .desired_width(custom_w)
                            .hint_text("or custom model ID..."),
                    );
                    if custom_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !profile.preferred_model.trim().is_empty()
                    {
                        action = Some(SettingsAction::ApplyCustomModel(
                            profile.preferred_model.trim().to_string(),
                        ));
                    }
                    if ui
                        .add_sized(
                            egui::vec2(use_btn_w, 24.0),
                            egui::Button::new(RichText::new("Use Model").size(11.5).color(Color32::WHITE))
                                .fill(accent_indigo())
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
                                RichText::new(if is_busy { "Connecting..." } else { "Save & Connect" })
                                    .size(12.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(accent_indigo())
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
                            .color(text_muted()),
                    );
                });
                });
                if let Some(note) = status_note {
                    ui.add_space(6.0);
                    render_status_note(ui, note, is_busy);
                }
            });

            // Section 4: Colibri Local Engine Options (when Colibri is active)
            if gateway.active_provider == LlmProvider::Colibri {
                ui.add_space(10.0);
                full_width_card(ui, page_w, |ui| {
                    ui.label(
                        RichText::new("COLIBRI LOCAL ENGINE LAUNCH OPTIONS")
                            .size(12.0)
                            .strong()
                            .color(accent_cyan()),
                    );
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("KV Slots:").size(12.0).color(text_secondary()));
                        ui.add(egui::DragValue::new(&mut gateway.kv_slots).range(1..=8));
                        ui.add_space(12.0);
                        ui.label(RichText::new("Context (--ctx):").size(12.0).color(text_secondary()));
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
                        ui.label(RichText::new("GPU:").size(12.0).color(text_secondary()));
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
                        ui.label(RichText::new("Extra Local Model Directories:").size(11.5).color(text_secondary()));
                        if ui.small_button("+ Add Folder").clicked() {
                            action = Some(SettingsAction::AddModelDir);
                        }
                    });
                    if gateway.extra_model_dirs.is_empty() {
                        ui.label(
                            RichText::new("Default scan: ~/colibri-models")
                                .size(11.0)
                                .monospace()
                                .color(text_muted()),
                        );
                    } else {
                        for (idx, dir) in gateway.extra_model_dirs.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(dir.display().to_string()).monospace().size(11.0).color(text_primary()));
                                if ui.small_button(RichText::new("×").color(accent_rose())).clicked() {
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
                        .color(text_primary()),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Temperature:").size(12.0).color(text_secondary()));
                    ui.add(egui::Slider::new(&mut gateway.temperature, 0.0..=1.5).fixed_decimals(2));
                });
            });

            ui.add_space(12.0);
        });

    action
}

fn render_claude_subscription_panel(
    ui: &mut Ui,
    cli_auth: &ClaudeCliAuthStatus,
    action: &mut Option<SettingsAction>,
) {
    let status_col = if cli_auth.logged_in {
        accent_emerald()
    } else if cli_auth.cli_installed {
        accent_amber()
    } else {
        accent_rose()
    };

    egui::Frame::new()
        .fill(bg_canvas())
        .stroke(Stroke::new(1.0_f32, border_strong()))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 2.0).max(200.0));
            ui.horizontal_wrapped(|ui| {
                theme::status_dot(ui, status_col, cli_auth.logged_in);
                ui.label(
                    RichText::new("Claude Code Subscription")
                        .size(12.2)
                        .strong()
                        .color(text_primary()),
                );
                theme::pill_badge(ui, &cli_auth.summary_badge(), status_col);
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Sign in with your Claude Pro / Max / Ultra subscription via official Claude Code browser login. Your Anthropic API key is ignored while Subscription mode is selected.",
                )
                .size(11.0)
                .color(text_secondary()),
            );
            ui.add_space(8.0);

            if cli_auth.logged_in {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Refresh Status").size(11.5).color(text_primary()),
                            )
                            .fill(bg_elevated())
                            .corner_radius(CornerRadius::same(7)),
                        )
                        .clicked()
                    {
                        *action = Some(SettingsAction::ClaudeCodeCheckStatus);
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Sign Out").size(11.5).color(accent_rose()),
                            )
                            .fill(bg_elevated())
                            .corner_radius(CornerRadius::same(7)),
                        )
                        .clicked()
                    {
                        *action = Some(SettingsAction::ClaudeCodeLogout);
                    }
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Login with Claude Code")
                                    .size(12.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(accent_amber())
                            .corner_radius(CornerRadius::same(7)),
                        )
                        .on_hover_text("Opens official Anthropic browser login for your Claude subscription")
                        .clicked()
                    {
                        *action = Some(SettingsAction::ClaudeCodeLogin);
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Check Status").size(11.5).color(text_primary()),
                            )
                            .fill(bg_elevated())
                            .corner_radius(CornerRadius::same(7)),
                        )
                        .clicked()
                    {
                        *action = Some(SettingsAction::ClaudeCodeCheckStatus);
                    }
                });

                if !cli_auth.cli_installed {
                    ui.add_space(6.0);
                    let install_cmd = "curl -fsSL https://claude.ai/install.sh | bash";
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Install Claude Code CLI first:")
                                .size(10.8)
                                .color(text_muted()),
                        );
                        ui.label(
                            RichText::new(install_cmd)
                                .monospace()
                                .size(10.8)
                                .color(accent_cyan()),
                        );
                        if ui.small_button("Copy").clicked() {
                            ui.ctx().copy_text(install_cmd.to_string());
                        }
                    });
                }
            }
        });
}

fn render_status_note(ui: &mut Ui, note: &str, is_busy: bool) {
    let lower = note.to_lowercase();
    let is_loading = is_busy || lower.contains("connecting") || lower.contains("loading env");
    let is_err = !is_loading
        && [
            "error",
            "offline",
            "failed",
            "cannot",
            "invalid",
            "rejected",
            "missing",
            "no token",
        ]
        .iter()
        .any(|kw| lower.contains(kw));
    let note_color = if is_loading {
        accent_cyan()
    } else if is_err {
        accent_rose()
    } else {
        accent_emerald()
    };
    ui.horizontal_wrapped(|ui| {
        if is_loading {
            ui.spinner();
        }
        ui.label(RichText::new(note).size(11.5).strong().color(note_color));
    });
}
