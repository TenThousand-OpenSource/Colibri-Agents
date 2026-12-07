mod mentions;
mod plus_menu;
mod send_ring;
mod skills_dropdown;

pub use mentions::{extract_at_mention_query, render_at_mention_suggestions, render_attachment_chips};
pub use plus_menu::render_composer_plus_menu;
pub use send_ring::{
    ContextBudget, SendButtonOutcome, compute_context_budget, render_send_button_with_context_ring,
};
pub use skills_dropdown::render_chat_skills_dropdown;

use crate::views::chat::{ChatAction, thinking_color};
use crate::views::theme::{
    accent_cyan, accent_emerald, accent_indigo, accent_rose, bg_card, bg_elevated, border_strong,
    text_muted, text_secondary,
};
use colibri_ide_agent::{AgentSession, ExecutionPolicy, PromptAttachment, SpawnStrategy};
use colibri_ide_core::{ColibriModel, LlmProvider, ThinkingMode};
use colibri_ide_runtime::skills::Skill;
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};
use std::path::{Path, PathBuf};

#[allow(clippy::too_many_arguments)]
pub fn render_composer(
    ui: &mut Ui,
    chat_id: &str,
    chat_title: &str,
    session: &AgentSession,
    provider: LlmProvider,
    models: &[ColibriModel],
    skills: &[Skill],
    selected_model_id: &str,
    switching_model: Option<&str>,
    prompt_draft: &mut String,
    prompt_attachments: &mut Vec<PromptAttachment>,
    workspace: Option<&Path>,
    workspace_files: &[PathBuf],
    spawn_strategy: &mut SpawnStrategy,
    fixed_agent_count: &mut usize,
    max_auto_agents: &mut usize,
    attach_screen: &mut bool,
    web_research: &mut bool,
    last_reasoning_mode: ThinkingMode,
    has_screen_frame: bool,
    chat_busy: bool,
    focused_role: Option<&str>,
    server_context_tokens: Option<u64>,
    server_live_prompt_tokens: Option<u64>,
    local_agent_cap: Option<(usize, &str)>,
    model_switch_error: Option<&str>,
) -> Option<ChatAction> {
    let mut action = None;

    egui::Frame::new()
        .fill(bg_card())
        .stroke(Stroke::new(1.0_f32, border_strong()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            // Row 1: Model selector + Thinking effort segmented pills
            ui.horizontal_wrapped(|ui| {
                let prov_tag = provider.short_name();
                let current_label = if let Some(sw) = switching_model {
                    format!("⟳ Switching to {sw}...")
                } else if selected_model_id.is_empty() {
                    format!("[{prov_tag}] Select Model")
                } else {
                    format!("[{prov_tag}] {selected_model_id}")
                };

                egui::ComboBox::from_id_salt("composer_model_picker")
                    .selected_text(RichText::new(current_label).size(12.0).strong())
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        if ui.button(format!("↻ Refresh {prov_tag} Models")).clicked() {
                            action = Some(ChatAction::RefreshModels);
                        }
                        ui.separator();
                        if models.is_empty() {
                            ui.label(
                                RichText::new(format!(
                                    "No models available for {prov_tag} — check token/server in ⚙ Settings"
                                ))
                                .size(11.5)
                                .color(text_muted()),
                            );
                        } else {
                            for m in models {
                                let badge = if m.is_loaded { "[LIVE]" } else { "[DISK]" };
                                let label = if m.size_bytes > 0 {
                                    format!("{badge}  {}  [{} · {}]", m.display_name, m.family, m.size_gb_string())
                                } else {
                                    format!("{badge}  {}  [{}]", m.display_name, m.family)
                                };
                                if ui.selectable_label(m.id == selected_model_id, label).clicked() {
                                    action = Some(ChatAction::SelectModel(m.clone()));
                                }
                            }
                        }
                    });

                ui.separator();
                ui.label(RichText::new("Thinking:").size(11.5).color(text_muted()));
                for &mode in ThinkingMode::all() {
                    let active = session.thinking_mode == mode;
                    let btn = egui::Button::new(
                        RichText::new(mode.label())
                            .size(11.5)
                            .strong()
                            .color(if active { Color32::WHITE } else { text_secondary() }),
                    )
                    .fill(if active { thinking_color(mode) } else { bg_elevated() })
                    .corner_radius(CornerRadius::same(7));
                    if ui.add(btn).on_hover_text(mode.description()).clicked() {
                        action = Some(ChatAction::SetThinking(mode));
                    }
                }
            });

            if let Some(err) = model_switch_error {
                ui.add_space(3.0);
                ui.label(
                    RichText::new(format!("⚠ Model switch error: {}", colibri_ide_core::ellipsis(err, 120)))
                        .size(11.0)
                        .color(accent_rose()),
                )
                .on_hover_text(err);
            }

            ui.add_space(5.0);

            // Live `@`-mentions suggestions (files & company specialists) + attachment preview chips
            render_at_mention_suggestions(ui, prompt_draft, workspace, workspace_files);
            if !prompt_attachments.is_empty() {
                ui.add_space(3.0);
                render_attachment_chips(ui, prompt_attachments);
            }

            // Row 2: Strictly bounded Prompt input + unified Send button (context ring shown ONLY when real server telemetry exists!)
            let live_ctx_limit = server_context_tokens
                .or_else(|| {
                    models
                        .iter()
                        .find(|m| m.is_loaded && m.id == selected_model_id)
                        .and_then(|m| m.context_length)
                })
                .filter(|&c| c > 0);
            let live_ctx_used = server_live_prompt_tokens
                .or_else(|| session.live_context_tokens())
                .filter(|&u| u > 0);
            let ctx_budget = live_ctx_limit
                .zip(live_ctx_used)
                .map(|(limit, used)| compute_context_budget(used, limit));

            let can_send = (!prompt_draft.trim().is_empty() || !prompt_attachments.is_empty())
                && switching_model.is_none();

            let hint = match focused_role {
                Some(role) => format!(
                    "Instruct `{role}` directly — type @ for files/specialists or drop images... (Cmd+Enter)"
                ),
                None => "Message General Chat — type @ for files/specialists or drop images... (Cmd+Enter)".to_string(),
            };
            // Unified sleek input pill: `[+]` | auto-growing frameless multiline input | `[Отправить]`
            let focus_id = egui::Id::new(("composer_input_focus", chat_id));
            let is_focused = ui.data(|d| d.get_temp::<bool>(focus_id)).unwrap_or(false);
            let outer_w = ui.available_width();
            let plus_w = 34.0;
            let btn_w = if ctx_budget.is_some() { 128.0 } else { 100.0 };
            let gap = 8.0;
            let pad_x = 6.0;
            let input_w = (outer_w - pad_x * 2.0 - plus_w - btn_w - gap * 2.0 - 2.0).max(140.0);

            // Smooth auto-height (1 line = 34px aligned flush with buttons; grows cleanly up to 4 lines)
            let chars_per_line = ((input_w - 12.0) / 7.2).max(18.0) as usize;
            let visual_lines: usize = if prompt_draft.is_empty() {
                1
            } else {
                prompt_draft
                    .split('\n')
                    .map(|line| (line.chars().count().max(1)).div_ceil(chars_per_line))
                    .sum::<usize>()
                    .clamp(1, 4)
            };
            let input_h = match visual_lines {
                1 => 34.0_f32,
                2 => 52.0_f32,
                3 => 68.0_f32,
                _ => 84.0_f32,
            };

            let mut now_focused = false;
            let input_stroke = if is_focused {
                Stroke::new(1.2_f32, accent_indigo())
            } else {
                Stroke::new(1.0_f32, border_strong())
            };

            egui::Frame::new()
                .fill(crate::views::theme::bg_canvas())
                .stroke(input_stroke)
                .corner_radius(CornerRadius::same(11))
                .inner_margin(egui::Margin::symmetric(pad_x as i8, 5))
                .show(ui, |ui| {
                    let inner_w = (outer_w - pad_x * 2.0).max(200.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(inner_w, input_h),
                        egui::Layout::left_to_right(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(egui::vec2(inner_w, input_h));
                            ui.set_max_size(egui::vec2(inner_w, input_h));
                            ui.spacing_mut().item_spacing.x = gap;

                            // Left `+` button: explicitly pinned to exact bottom edge of `input_h`
                            ui.allocate_ui_with_layout(
                                egui::vec2(plus_w, input_h),
                                egui::Layout::bottom_up(egui::Align::Center),
                                |ui| {
                                    ui.set_min_size(egui::vec2(plus_w, input_h));
                                    ui.set_max_size(egui::vec2(plus_w, input_h));
                                    if let Some(plus_act) = render_composer_plus_menu(
                                        ui,
                                        egui::Id::new(("composer_plus_menu", chat_id)),
                                        chat_title,
                                        skills,
                                        prompt_attachments.len(),
                                        web_research,
                                        session.thinking_mode,
                                        last_reasoning_mode,
                                        prompt_draft,
                                    ) {
                                        action = Some(plus_act);
                                    }
                                },
                            );

                            // Frameless multiline input strictly clamped to exact `input_h`
                            ui.allocate_ui_with_layout(
                                egui::vec2(input_w, input_h),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_min_size(egui::vec2(input_w, input_h));
                                    ui.set_max_size(egui::vec2(input_w, input_h));
                                    egui::ScrollArea::vertical()
                                        .id_salt(("composer_prompt_scroll", chat_id))
                                        .max_height(input_h)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            let edit_w = (ui.available_width() - 2.0).max(100.0);
                                            let resp = ui.add(
                                                egui::TextEdit::multiline(prompt_draft)
                                                    .frame(false)
                                                    .margin(egui::Margin::symmetric(4, 8))
                                                    .desired_rows(visual_lines)
                                                    .desired_width(edit_w)
                                                    .hint_text(hint),
                                            );
                                            now_focused = resp.has_focus();
                                            if resp.has_focus()
                                                && ui.input(|i| {
                                                    (i.modifiers.command || i.modifiers.ctrl)
                                                        && i.key_pressed(egui::Key::Enter)
                                                })
                                                && can_send
                                            {
                                                action = Some(if chat_busy {
                                                    ChatAction::EnqueuePrompt
                                                } else {
                                                    ChatAction::SendPrompt
                                                });
                                            }
                                        });
                                },
                            );

                            // Right Send button: explicitly pinned to exact same bottom edge of `input_h`
                            ui.allocate_ui_with_layout(
                                egui::vec2(btn_w, input_h),
                                egui::Layout::bottom_up(egui::Align::Center),
                                |ui| {
                                    ui.set_min_size(egui::vec2(btn_w, input_h));
                                    ui.set_max_size(egui::vec2(btn_w, input_h));
                                    let can_compact = session.api_messages.len() > 6;
                                    let send_out = render_send_button_with_context_ring(
                                        ui,
                                        ctx_budget,
                                        can_send,
                                        can_compact,
                                        chat_busy,
                                    );
                                    if send_out.send_clicked {
                                        action = Some(if chat_busy {
                                            ChatAction::EnqueuePrompt
                                        } else {
                                            ChatAction::SendPrompt
                                        });
                                    } else if send_out.compact_clicked {
                                        action = Some(ChatAction::CompactContext(session.id.clone()));
                                    }
                                },
                            );
                        },
                    );
                });

            if now_focused != is_focused {
                ui.data_mut(|d| d.insert_temp(focus_id, now_focused));
                ui.ctx().request_repaint();
            }

            ui.add_space(6.0);

            // Row 3: Policy, Swarm Strategy, Searchable Per-Chat Skills Dropdown, Screen toggle, Launch button
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("composer_policy")
                    .selected_text(RichText::new(session.policy.label()).size(11.5))
                    .width(118.0)
                    .show_ui(ui, |ui| {
                        for p in [ExecutionPolicy::Auto, ExecutionPolicy::Review, ExecutionPolicy::AskOnly] {
                            if ui.selectable_label(session.policy == p, p.label()).clicked() {
                                action = Some(ChatAction::SetPolicy(p));
                            }
                        }
                    });

                egui::ComboBox::from_id_salt("composer_spawn_strategy")
                    .selected_text(RichText::new(spawn_strategy.label()).size(11.5))
                    .width(136.0)
                    .show_ui(ui, |ui| {
                        for s in [SpawnStrategy::Single, SpawnStrategy::AutoScale, SpawnStrategy::FixedCount] {
                            if ui.selectable_label(*spawn_strategy == s, s.label()).clicked() {
                                *spawn_strategy = s;
                            }
                        }
                    });

                let max_cap = local_agent_cap.map(|(c, _)| c).unwrap_or(8);
                match *spawn_strategy {
                    SpawnStrategy::AutoScale => {
                        let tip = match local_agent_cap {
                            Some((c, reason)) => format!(
                                "Local model cap: max {c} agent(s) ({reason}). Increase kv_slots or switch to a cloud provider for higher parallelism."
                            ),
                            None => "Max specialists Auto-Scale Swarm can recruit for one task".to_string(),
                        };
                        ui.label(RichText::new("max agents:").size(11.0).color(text_muted()))
                            .on_hover_text(&tip);
                        ui.add(egui::DragValue::new(max_auto_agents).range(1..=max_cap))
                            .on_hover_text(&tip);
                        if let Some((_, reason)) = local_agent_cap {
                            crate::views::theme::pill_badge(ui, reason, crate::views::theme::accent_amber());
                        }
                    }
                    SpawnStrategy::FixedCount => {
                        ui.label(RichText::new("agents:").size(11.0).color(text_muted()));
                        ui.add(egui::DragValue::new(fixed_agent_count).range(1..=max_cap));
                        if let Some((_, reason)) = local_agent_cap {
                            crate::views::theme::pill_badge(ui, reason, crate::views::theme::accent_amber());
                        }
                    }
                    SpawnStrategy::Single => {}
                }

                ui.separator();

                if *web_research
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("Web Research: ON ×")
                                    .size(11.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(accent_emerald())
                            .corner_radius(CornerRadius::same(7)),
                        )
                        .on_hover_text("Live web search enabled for agents (click to turn off)")
                        .clicked()
                {
                    *web_research = false;
                }

                let scr_lbl = if *attach_screen {
                    if has_screen_frame { "🖥 Screen Attached" } else { "🖥 Attach Screen" }
                } else {
                    "🖥 Screen Off"
                };
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(scr_lbl)
                                .size(11.5)
                                .color(if *attach_screen { Color32::WHITE } else { text_secondary() }),
                        )
                        .fill(if *attach_screen { accent_cyan() } else { bg_elevated() }),
                    )
                    .clicked()
                {
                    *attach_screen = !*attach_screen;
                    if *attach_screen && !has_screen_frame {
                        action = Some(ChatAction::CaptureScreenNow);
                    }
                }
            });
        });

    action
}

