//! Chronological chat timeline rendering: user turns, assistant streaming turns,
//! collapsible tool execution cards, interactive `ask_user` choice cards, and Team Board cards.

use super::tool_cards::render_tool_card;
use super::{ChatAction, thinking_color};
use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    text_muted, text_primary, text_secondary,
};
use colibri_ide_agent::{
    AgentFleet, AgentSession, TeamBoardMessage, TeamMessageKind, TimelineItem, UserQuestionCard,
};
use colibri_ide_core::ThinkingMode;
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};

pub(super) fn render_timeline_item(
    ui: &mut Ui,
    chat_id: &str,
    session: &AgentSession,
    fleet: &AgentFleet,
    item_idx: usize,
    is_last_user: bool,
    item: &TimelineItem,
) -> Option<ChatAction> {
    match item {
        TimelineItem::User { text, screen_note, delegated_by, timestamp } => {
            render_user_item(
                ui,
                chat_id,
                session,
                item_idx,
                is_last_user,
                text,
                screen_note.as_deref(),
                delegated_by.as_deref(),
                *timestamp,
            )
        }
        TimelineItem::Assistant { .. } => {
            render_assistant_item(ui, chat_id, session, fleet, item_idx, item)
        }
        TimelineItem::Question(card) => render_question_item(ui, &session.role, card),
        TimelineItem::TeamMessage(tm) => {
            render_team_message_item(ui, tm);
            None
        }
        TimelineItem::Notice { text, is_error, timestamp } => {
            render_notice_item(ui, text, *is_error, *timestamp);
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_user_item(
    ui: &mut Ui,
    chat_id: &str,
    session: &AgentSession,
    item_idx: usize,
    is_last_user: bool,
    text: &str,
    screen_note: Option<&str>,
    delegated_by: Option<&str>,
    timestamp: chrono::DateTime<chrono::Local>,
) -> Option<ChatAction> {
    let mut action = None;
    let card_col_id = egui::Id::new(("timeline_card_collapsed", chat_id, &session.id, item_idx));
    let card_collapsed = ui.data(|d| d.get_temp::<bool>(card_col_id).unwrap_or(false));
    if let Some(from_role) = delegated_by {
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(139, 92, 246, 14))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(139, 92, 246, 70)))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(egui::Margin::symmetric(11, 8))
            .show(ui, |ui| {
                let mut child_interacted = false;
                let hdr_resp = ui
                    .horizontal(|ui| {
                        let chev = theme::paint_collapse_chevron(ui, card_collapsed, text_muted());
                        if chev.hovered() || chev.clicked() {
                            child_interacted = true;
                        }
                        if chev.clicked() {
                            ui.data_mut(|d| d.insert_temp(card_col_id, !card_collapsed));
                        }
                        ui.label(
                            RichText::new(format!("DELEGATED BY {}", from_role.to_uppercase()))
                                .size(10.5)
                                .strong()
                                .color(accent_violet()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(timestamp.format("%H:%M:%S").to_string()).size(10.5).color(text_muted()));
                        });
                    })
                    .response;
                toggle_header_collapse(ui, hdr_resp.rect, card_col_id, card_collapsed, child_interacted);
                if !card_collapsed {
                    ui.add_space(4.0);
                    ui.label(RichText::new(text).size(12.2).color(text_secondary()));
                }
            });
        ui.add_space(6.0);
        return action;
    }
    let edit_flag_id = egui::Id::new(("edit_last_user_on", chat_id, &session.id));
    let edit_buf_id = egui::Id::new(("edit_last_user_buf", chat_id, &session.id));
    let editing = is_last_user && ui.data(|d| d.get_temp::<bool>(edit_flag_id).unwrap_or(false));

    egui::Frame::new()
        .fill(theme::bg_user_bubble())
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(accent_indigo().r(), accent_indigo().g(), accent_indigo().b(), 95),
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            let mut child_interacted = false;
            let hdr_resp = ui
                .horizontal(|ui| {
                    let chev = theme::paint_collapse_chevron(ui, card_collapsed && !editing, text_muted());
                    if chev.hovered() || chev.clicked() {
                        child_interacted = true;
                    }
                    if chev.clicked() && !editing {
                        ui.data_mut(|d| d.insert_temp(card_col_id, !card_collapsed));
                    }
                    ui.label(RichText::new("YOU").size(11.0).strong().color(accent_indigo()));
                    if let Some(note) = screen_note {
                        theme::pill_badge(ui, note, accent_cyan());
                    }
                    if card_collapsed && !editing {
                        ui.label(
                            RichText::new(colibri_ide_core::ellipsis(
                                text.lines().next().unwrap_or("").trim(),
                                64,
                            ))
                            .size(11.5)
                            .color(text_muted()),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(timestamp.format("%H:%M:%S").to_string()).size(10.5).color(text_muted()));
                        if is_last_user && !editing {
                            let edit_resp = ui
                                .small_button("Edit")
                                .on_hover_text("Edit this message, abort current request, and restart related agents");
                            if edit_resp.hovered() || edit_resp.clicked() {
                                child_interacted = true;
                            }
                            if edit_resp.clicked() {
                                ui.data_mut(|d| {
                                    d.insert_temp(edit_flag_id, true);
                                    d.insert_temp(edit_buf_id, text.to_string());
                                    d.insert_temp(card_col_id, false);
                                });
                            }
                        }
                    });
                })
                .response;
            if !editing {
                toggle_header_collapse(ui, hdr_resp.rect, card_col_id, card_collapsed, child_interacted);
            }
            if editing || !card_collapsed {
                ui.add_space(4.0);
                if editing {
                    let mut draft = ui.data_mut(|d| d.get_temp::<String>(edit_buf_id).unwrap_or_else(|| text.to_string()));
                    let resp = ui.add(
                        egui::TextEdit::multiline(&mut draft)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                    );
                    let cmd_enter = resp.has_focus()
                        && ui.input(|i| (i.modifiers.command || i.modifiers.ctrl) && i.key_pressed(egui::Key::Enter));
                    let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if (ui
                            .add(
                                egui::Button::new(RichText::new("⚡ Save & Restart Agents").size(11.5).strong().color(Color32::WHITE))
                                    .fill(accent_indigo()),
                            )
                            .clicked()
                            || cmd_enter)
                            && !draft.trim().is_empty()
                        {
                            action = Some(ChatAction::EditLastUserMessage(draft.clone()));
                            ui.data_mut(|d| d.insert_temp(edit_flag_id, false));
                        }
                        if ui.small_button("Cancel").clicked() || esc {
                            ui.data_mut(|d| d.insert_temp(edit_flag_id, false));
                        }
                    });
                    ui.data_mut(|d| d.insert_temp(edit_buf_id, draft));
                } else {
                    ui.label(RichText::new(text).size(13.5).color(text_primary()));
                }
            }
        });
    ui.add_space(8.0);
    action
}

fn render_assistant_item(
    ui: &mut Ui,
    chat_id: &str,
    session: &AgentSession,
    fleet: &AgentFleet,
    item_idx: usize,
    item: &TimelineItem,
) -> Option<ChatAction> {
    let TimelineItem::Assistant {
        thinking,
        thinking_collapsed,
        thinking_secs,
        content,
        tools,
        usage,
        model_id,
        thinking_mode,
        streaming,
        step_number,
        duration_secs,
        timestamp,
    } = item
    else {
        return None;
    };
    let mut action = None;
            // Show Worker Context Inspector ONLY on Step 1 (where the task brief was actually sent),
            // never repeating the same initial prompt on Step 2, Step 3, etc.
            let show_worker_ctx = *step_number <= 1 && session.last_context.is_some();
            let ctx_open_id = egui::Id::new(("timeline_worker_ctx_open", chat_id, &session.id, item_idx));
            let ctx_open = show_worker_ctx
                && ui.data(|d| d.get_temp::<bool>(ctx_open_id).unwrap_or(false));
            let card_col_id = egui::Id::new(("timeline_card_collapsed", chat_id, &session.id, item_idx));
            let card_collapsed = ui.data(|d| d.get_temp::<bool>(card_col_id).unwrap_or(false));

            theme::card_frame().show(ui, |ui| {
                let mut child_interacted = false;
                let hdr_resp = ui
                    .horizontal(|ui| {
                        let chev = theme::paint_collapse_chevron(ui, card_collapsed, text_muted());
                        if chev.hovered() || chev.clicked() {
                            child_interacted = true;
                        }
                        if chev.clicked() {
                            ui.data_mut(|d| d.insert_temp(card_col_id, !card_collapsed));
                        }
                        let is_direct_assistant = session.role == colibri_ide_agent::ORCHESTRATOR_ROLE
                            && session
                                .last_context
                                .as_ref()
                                .is_some_and(|c| c.fast_casual_mode);
                        let display_role = if is_direct_assistant {
                            "Assistant"
                        } else {
                            session.role.as_str()
                        };
                        if is_direct_assistant {
                            ui.label(RichText::new(display_role).size(12.0).strong().color(accent_cyan()));
                        } else {
                            let role_resp = ui
                                .add(egui::Button::new(RichText::new(display_role).size(12.0).strong().color(accent_cyan())).frame(false))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!("Click to focus on `{}`", session.role));
                            if role_resp.hovered() || role_resp.clicked() {
                                child_interacted = true;
                            }
                            if role_resp.clicked() {
                                action = Some(ChatAction::FocusAgent(session.id.clone()));
                            }
                        }
                        theme::pill_badge(ui, model_id, accent_violet());
                        if *step_number > 0 {
                            theme::pill_badge(ui, &format!("Step {step_number}"), accent_indigo());
                        }
                        let think_pill = if *thinking_mode == ThinkingMode::Off {
                            "Fast (Think Off)".to_string()
                        } else {
                            format!("Think: {}", thinking_mode.label())
                        };
                        theme::pill_badge(ui, &think_pill, thinking_color(*thinking_mode));
                        if *streaming && session.status.is_executing() {
                            ui.spinner();
                            let elapsed = (chrono::Local::now() - *timestamp).num_seconds().max(0);
                            theme::pill_badge(
                                ui,
                                &crate::views::progress::format_elapsed_hms(elapsed),
                                accent_amber(),
                            );
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                        }
                        if show_worker_ctx && let Some(ref wctx) = session.last_context {
                            let arrow = if ctx_open { "v" } else { ">" };
                            let lbl = format!("{} {arrow}", crate::views::progress::worker_context_badge_text(wctx));
                            let ctx_btn = ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(lbl)
                                            .size(10.8)
                                            .color(if ctx_open { Color32::WHITE } else { accent_cyan() }),
                                    )
                                    .fill(if ctx_open {
                                        accent_indigo()
                                    } else {
                                        Color32::from_rgba_unmultiplied(34, 211, 238, 22)
                                    })
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        if ctx_open {
                                            accent_indigo()
                                        } else {
                                            Color32::from_rgba_unmultiplied(34, 211, 238, 70)
                                        },
                                    ))
                                    .corner_radius(CornerRadius::same(7)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Click to inspect this worker's exact instruction, scoped skills, and tools");
                            if ctx_btn.hovered() || ctx_btn.clicked() {
                                child_interacted = true;
                            }
                            if ctx_btn.clicked() {
                                ui.data_mut(|d| {
                                    d.insert_temp(ctx_open_id, !ctx_open);
                                    if !ctx_open {
                                        d.insert_temp(card_col_id, false);
                                    }
                                });
                            }
                        }
                        if card_collapsed && !tools.is_empty() {
                            theme::pill_badge(
                                ui,
                                &format!("{} tool{}", tools.len(), if tools.len() == 1 { "" } else { "s" }),
                                text_muted(),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(timestamp.format("%H:%M:%S").to_string()).size(10.5).color(text_muted()));
                            if !*streaming
                                && let Some(dur) = *duration_secs
                            {
                                ui.label(
                                    RichText::new(crate::views::progress::format_duration_secs(dur))
                                        .size(10.5)
                                        .monospace()
                                        .color(accent_emerald()),
                                );
                            }
                            if usage.completion_tokens > 0 {
                                ui.label(
                                    RichText::new(format!("{} tok · {:.1} tok/s", usage.completion_tokens, usage.tokens_per_sec))
                                        .size(10.5)
                                        .monospace()
                                        .color(text_muted()),
                                );
                            }
                        });
                    })
                    .response;
                toggle_header_collapse(ui, hdr_resp.rect, card_col_id, card_collapsed, child_interacted);

                if !card_collapsed {
                    if ctx_open && let Some(ref wctx) = session.last_context {
                        ui.add_space(6.0);
                        crate::views::progress::render_worker_context_inspector(
                            ui,
                            session,
                            wctx,
                            ctx_open_id.with("panel"),
                        );
                    }

                    if !thinking.is_empty() {
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 14))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(245, 158, 11, 70)))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                let arrow = if *thinking_collapsed { "▶" } else { "▼" };
                                let hdr = format!("{arrow} Thought ({:.1}s · {} chars)", thinking_secs, thinking.chars().count());
                                if ui.button(RichText::new(hdr).size(11.5).strong().color(accent_amber())).clicked() {
                                    fleet.toggle_thinking_collapsed(chat_id, &session.id, item_idx);
                                }
                                if !*thinking_collapsed {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(thinking).size(12.2).italics().color(text_secondary()));
                                }
                            });
                    }

                    if !content.is_empty() {
                        ui.add_space(6.0);
                        theme::render_markdown(ui, content);
                    }

                    for (tool_idx, card) in tools.iter().enumerate() {
                        if let Some(a) = render_tool_card(ui, chat_id, &session.id, fleet, item_idx, tool_idx, card) {
                            action = Some(a);
                        }
                    }
                }
            });
            ui.add_space(8.0);
    action
}

fn render_question_item(ui: &mut Ui, role: &str, card: &UserQuestionCard) -> Option<ChatAction> {
    let mut action = None;
    let custom_id = egui::Id::new(("q_custom", &card.id));
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(108, 114, 255, 22))
        .stroke(Stroke::new(1.2_f32, accent_indigo()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("❓ Question from {role}")).size(12.0).strong().color(accent_cyan()));
                if card.answered.is_none() {
                    theme::pill_badge(ui, "Choose an option", accent_amber());
                } else {
                    theme::pill_badge(ui, "Answered", accent_emerald());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(card.timestamp.format("%H:%M:%S").to_string()).size(10.5).color(text_muted()));
                });
            });
            ui.add_space(6.0);
            ui.label(RichText::new(&card.question).size(13.5).strong().color(text_primary()));
            if !card.recommendation.is_empty() {
                ui.add_space(3.0);
                ui.label(RichText::new(format!("💡 {}", card.recommendation)).size(11.5).italics().color(text_secondary()));
            }
            ui.add_space(8.0);

            if let Some(ref chosen) = card.answered {
                ui.horizontal(|ui| {
                    theme::pill_badge(ui, &format!("✓ Your choice: {chosen}"), accent_emerald());
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    for (i, opt) in card.options.iter().enumerate() {
                        let fill = if i == 0 { accent_indigo() } else { crate::views::theme::bg_elevated() };
                        let txt_col = if i == 0 { Color32::WHITE } else { text_primary() };
                        if ui
                            .add(
                                egui::Button::new(RichText::new(format!("{}. {}", i + 1, opt)).size(12.0).color(txt_col))
                                    .fill(fill)
                                    .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            action = Some(ChatAction::AnswerQuestion {
                                question_id: card.id.clone(),
                                answer: opt.clone(),
                            });
                        }
                    }
                });
                if card.allow_custom {
                    ui.add_space(6.0);
                    let mut custom = ui.data_mut(|d| d.get_temp::<String>(custom_id).unwrap_or_default());
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 90.0).max(160.0);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut custom)
                                .desired_width(w)
                                .hint_text("Or type your own custom answer..."),
                        );
                        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if (ui.add(egui::Button::new(RichText::new("Send").size(11.5).color(Color32::WHITE)).fill(accent_emerald())).clicked()
                            || enter)
                            && !custom.trim().is_empty()
                        {
                            action = Some(ChatAction::AnswerQuestion {
                                question_id: card.id.clone(),
                                answer: custom.trim().to_string(),
                            });
                            custom.clear();
                        }
                    });
                    ui.data_mut(|d| d.insert_temp(custom_id, custom));
                }
            }
        });
    ui.add_space(8.0);
    action
}

fn render_team_message_item(ui: &mut Ui, tm: &TeamBoardMessage) {
    let accent = match tm.kind {
        TeamMessageKind::Decision => accent_emerald(),
        TeamMessageKind::Handoff => accent_indigo(),
        TeamMessageKind::Proposal => accent_cyan(),
        TeamMessageKind::Critique => accent_amber(),
        TeamMessageKind::Question => accent_violet(),
        TeamMessageKind::Status => text_secondary(),
    };
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 18))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 95)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("🤝 {} → {}", tm.from_role, tm.to_role))
                        .size(11.2)
                        .strong()
                        .color(accent),
                );
                theme::pill_badge(ui, tm.kind.label(), accent);
                ui.label(
                    RichText::new(tm.timestamp.format("%H:%M:%S").to_string())
                        .size(10.0)
                        .monospace()
                        .color(text_muted()),
                );
            });
            ui.add_space(3.0);
            ui.label(RichText::new(&tm.content).size(12.2).color(text_primary()));
        });
    ui.add_space(6.0);
}

fn render_notice_item(ui: &mut Ui, text: &str, is_error: bool, timestamp: chrono::DateTime<chrono::Local>) {
    let c = if is_error { accent_rose() } else { accent_cyan() };
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 20))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 85)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(timestamp.format("%H:%M:%S").to_string()).size(10.5).monospace().color(text_muted()));
                ui.label(RichText::new(text).size(12.0).color(c));
            });
        });
    ui.add_space(6.0);
}

/// Makes non-button areas of a timeline card header click-to-collapse/expand without placing
/// an `interact` overlay on top of child buttons (which would steal clicks from
/// `N skills · M tools >`, role focus, or `Edit`).
fn toggle_header_collapse(
    ui: &mut Ui,
    header_rect: egui::Rect,
    collapse_id: egui::Id,
    collapsed: bool,
    child_interacted: bool,
) {
    if child_interacted {
        return;
    }
    if ui.rect_contains_pointer(header_rect) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_filled(
            header_rect.expand2(egui::vec2(4.0, 2.0)),
            CornerRadius::same(6),
            Color32::from_rgba_unmultiplied(148, 163, 184, 14),
        );
        if ui.input(|i| i.pointer.primary_clicked()) {
            ui.data_mut(|d| d.insert_temp(collapse_id, !collapsed));
        }
    }
}
