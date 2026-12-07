//! Live Company Team Board (Scrollable Kanban + Clickable Task Details Inspector + File Ownership
//! Map + Per-Department Thinking Profiles + Shared Team Discussion Feed + Reassign to Department).

mod details;

use crate::views::chat::thinking_color;
use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    bg_card, bg_elevated, border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_agent::{
    AgentSession, AgentStatus, ChatSession, Department, TeamMessageKind, company_roster,
    department_for_role,
};
use colibri_ide_core::ThinkingMode;
use details::{render_kanban_card, render_task_detail_panel};
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};

pub enum TeamBoardAction {
    FocusAgent(String),
    FocusGeneralChat,
    RecruitSpecialist(String),
    ReassignAgent { agent_id: String, target_role: String },
    SetDepartmentThinking { department: Department, mode: ThinkingMode },
}

pub(super) fn dept_accent(dept: Department) -> Color32 {
    match dept {
        Department::Coordination => accent_indigo(),
        Department::Product => accent_amber(),
        Department::Design => accent_violet(),
        Department::Engineering => accent_cyan(),
        Department::QualityOps => accent_emerald(),
        Department::Marketing => accent_rose(),
    }
}

pub fn render_team_board_view(ui: &mut Ui, chat: Option<&ChatSession>) -> Option<TeamBoardAction> {
    let mut action: Option<TeamBoardAction> = None;
    let Some(chat) = chat else {
        ui.label(RichText::new("No active chat session.").color(text_muted()));
        return None;
    };

    let sel_id_key = egui::Id::new(("team_board_selected_agent", chat.id.as_str()));
    let mut selected_agent_id: Option<String> = ui.data(|d| d.get_temp::<String>(sel_id_key));
    if let Some(ref sid) = selected_agent_id
        && !chat.agents.iter().any(|a| a.id == *sid)
    {
        selected_agent_id = None;
    }

    egui::ScrollArea::vertical()
        .id_salt(("team_board_page_scroll", chat.id.as_str()))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Reserve 10px on the right for the vertical scrollbar and clamp max_width strictly
            // so inner horizontal ScrollAreas overflow & show their scrollbar instead of clipping.
            let page_w = (ui.available_width() - 10.0).max(360.0);
            ui.set_min_width(page_w);
            ui.set_max_width(page_w);
            let card_inner_w = (page_w - 22.0).max(320.0);

            // 1. Header + Department Default Thinking Profiles
            theme::card_frame().show(ui, |ui| {
                ui.set_min_width(card_inner_w);
                ui.set_max_width(card_inner_w);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("TEAM BOARD — {}", chat.title))
                            .size(14.0)
                            .strong()
                            .color(text_primary()),
                    );
                    theme::pill_badge(
                        ui,
                        &format!("{} specialist(s) · {} active", chat.agents.len(), chat.active_agent_count()),
                        accent_cyan(),
                    );
                    if ui.small_button("Open General Chat").clicked() {
                        action = Some(TeamBoardAction::FocusGeneralChat);
                    }
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Department Default Thinking Effort (applies to existing & newly recruited specialists):")
                        .size(10.8)
                        .color(text_muted()),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for &dept in Department::all_recruitable() {
                        let cur = chat.thinking_for_department(dept, ThinkingMode::Medium);
                        let da = dept_accent(dept);
                        egui::Frame::new()
                            .fill(bg_elevated())
                            .stroke(Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(da.r(), da.g(), da.b(), 95),
                            ))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(egui::Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(dept.label()).size(10.8).strong().color(da));
                                    egui::ComboBox::from_id_salt(("dept_think", chat.id.as_str(), dept.short_tag()))
                                        .selected_text(RichText::new(cur.label()).size(10.5).color(thinking_color(cur)))
                                        .width(68.0)
                                        .show_ui(ui, |ui| {
                                            for &m in ThinkingMode::all() {
                                                if ui.selectable_label(cur == m, m.label()).clicked() {
                                                    action = Some(TeamBoardAction::SetDepartmentThinking {
                                                        department: dept,
                                                        mode: m,
                                                    });
                                                }
                                            }
                                        });
                                });
                            });
                    }
                });
            });

            ui.add_space(8.0);

            // 2. Scrollable 4-Column Kanban Board (horizontally scrollable on narrow windows, full-width on wide screens)
            let queued: Vec<&AgentSession> = chat
                .agents
                .iter()
                .filter(|a| matches!(a.status, AgentStatus::Queued | AgentStatus::Planning))
                .collect();
            let active: Vec<&AgentSession> = chat
                .agents
                .iter()
                .filter(|a| matches!(a.status, AgentStatus::Thinking | AgentStatus::Streaming | AgentStatus::RunningTool))
                .collect();
            let waiting: Vec<&AgentSession> = chat
                .agents
                .iter()
                .filter(|a| matches!(a.status, AgentStatus::AwaitingApproval | AgentStatus::Error | AgentStatus::Stopped))
                .collect();
            let done: Vec<&AgentSession> = chat
                .agents
                .iter()
                .filter(|a| matches!(a.status, AgentStatus::Done | AgentStatus::Idle))
                .collect();

            let col_gap = 8.0_f32;
            let col_w = ((page_w - col_gap * 3.0) / 4.0).floor().max(228.0);
            let total_kanban_w = col_w * 4.0 + col_gap * 3.0;
            let kanban_h = 310.0_f32;
            let specs: [(&str, Color32, &[&AgentSession]); 4] = [
                ("Queued / Planning", accent_violet(), &queued),
                ("In Progress", accent_cyan(), &active),
                ("Waiting / Blocked", accent_amber(), &waiting),
                ("Done / Ready", accent_emerald(), &done),
            ];

            let h_scroll_vis = if total_kanban_w > page_w + 1.0 {
                egui::scroll_area::ScrollBarVisibility::AlwaysVisible
            } else {
                egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
            };
            egui::ScrollArea::horizontal()
                .id_salt(("team_board_kanban_hscroll", chat.id.as_str()))
                .max_width(page_w)
                .scroll_bar_visibility(h_scroll_vis)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = col_gap;
                        for (i, (title, accent, items)) in specs.into_iter().enumerate() {
                            ui.allocate_ui_with_layout(
                                egui::vec2(col_w, kanban_h),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    egui::Frame::new()
                                        .fill(bg_card())
                                        .stroke(Stroke::new(1.0_f32, border_subtle()))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(egui::Margin::same(8))
                                        .show(ui, |ui| {
                                            let inner_w = (col_w - 18.0).max(180.0);
                                            ui.set_min_width(inner_w);
                                            ui.set_max_width(inner_w);
                                            ui.set_min_height(kanban_h - 18.0);
                                            ui.horizontal(|ui| {
                                                ui.label(RichText::new(title).size(11.5).strong().color(accent));
                                                theme::pill_badge(ui, &items.len().to_string(), accent);
                                            });
                                            ui.separator();
                                            egui::ScrollArea::vertical()
                                                .id_salt(("kanban_col", chat.id.as_str(), i))
                                                .auto_shrink([false, false])
                                                .max_height((kanban_h - 56.0).max(140.0))
                                                .show(ui, |ui| {
                                                    ui.set_width((inner_w - 6.0).max(160.0));
                                                    if items.is_empty() {
                                                        ui.label(RichText::new("—").size(11.0).color(text_muted()));
                                                    } else {
                                                        for ag in items {
                                                            let is_sel = selected_agent_id.as_deref() == Some(ag.id.as_str());
                                                            let (card_act, clicked_card) =
                                                                render_kanban_card(ui, chat, ag, is_sel);
                                                            if let Some(a) = card_act {
                                                                action = Some(a);
                                                            }
                                                            if clicked_card {
                                                                selected_agent_id = if is_sel {
                                                                    None
                                                                } else {
                                                                    Some(ag.id.clone())
                                                                };
                                                            }
                                                            ui.add_space(6.0);
                                                        }
                                                    }
                                                });
                                        });
                                },
                            );
                        }
                    });
                });

            // 3. Task Details Drawer (shown when a Kanban card is clicked)
            if let Some(ref sel_id) = selected_agent_id
                && let Some(sel_agent) = chat.agents.iter().find(|a| a.id == *sel_id)
            {
                ui.add_space(8.0);
                let (detail_act, close_clicked) =
                    render_task_detail_panel(ui, chat, sel_agent, card_inner_w);
                if let Some(a) = detail_act {
                    action = Some(a);
                }
                if close_clicked {
                    selected_agent_id = None;
                }
            }

            ui.add_space(8.0);

            // 4. Bottom Split: File Ownership Map + Shared Team Discussion Feed
            // Always give each side an explicit `top_down` vertical layout so Frame contents never stack left-to-right!
            if page_w >= 680.0 {
                let half_w = ((page_w - 8.0) / 2.0).floor().max(260.0);
                let half_inner_w = (half_w - 22.0).max(220.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.allocate_ui_with_layout(
                        egui::vec2(half_w, 10.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            render_file_ownership_card(ui, chat, half_inner_w, &mut action);
                        },
                    );
                    ui.allocate_ui_with_layout(
                        egui::vec2(half_w, 10.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            render_discussion_card(ui, chat, half_inner_w);
                        },
                    );
                });
            } else {
                render_file_ownership_card(ui, chat, card_inner_w, &mut action);
                ui.add_space(8.0);
                render_discussion_card(ui, chat, card_inner_w);
            }

            ui.add_space(12.0);
        });

    ui.data_mut(|d| {
        if let Some(sid) = selected_agent_id {
            d.insert_temp(sel_id_key, sid);
        } else {
            d.remove::<String>(sel_id_key);
        }
    });

    action
}

fn render_file_ownership_card(
    ui: &mut Ui,
    chat: &ChatSession,
    inner_w: f32,
    action: &mut Option<TeamBoardAction>,
) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(inner_w);
        ui.set_max_width(inner_w);
        ui.label(
            RichText::new("FILE OWNERSHIP MAP (Parallel Conflict-Free)")
                .size(11.5)
                .strong()
                .color(accent_cyan()),
        );
        ui.add_space(4.0);
        let mut any_owned = false;
        for ag in &chat.agents {
            if !ag.owned_files.is_empty() {
                any_owned = true;
                ui.horizontal_wrapped(|ui| {
                    let d = department_for_role(&ag.role);
                    theme::pill_badge(ui, &ag.role, dept_accent(d));
                    for f in &ag.owned_files {
                        ui.label(RichText::new(f).monospace().size(10.8).color(text_primary()));
                    }
                });
            }
        }
        if !any_owned {
            ui.label(
                RichText::new("No exclusive file locks assigned yet. When Orchestrator splits multi-file work, each specialist's owned files appear here.")
                    .size(11.0)
                    .color(text_muted()),
            );
        }
        ui.separator();
        ui.label(RichText::new("Quick Recruit Specialist:").size(10.8).color(text_muted()));
        ui.horizontal_wrapped(|ui| {
            for sp in company_roster().iter().filter(|p| p.department != Department::Coordination) {
                let in_chat = chat.agents.iter().any(|a| a.role.eq_ignore_ascii_case(sp.role));
                if !in_chat
                    && ui
                        .small_button(format!("+ {}", sp.role))
                        .on_hover_text(sp.summary)
                        .clicked()
                {
                    *action = Some(TeamBoardAction::RecruitSpecialist(sp.role.to_string()));
                }
            }
        });
    });
}

fn render_discussion_card(ui: &mut Ui, chat: &ChatSession, inner_w: f32) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(inner_w);
        ui.set_max_width(inner_w);
        ui.label(
            RichText::new(format!("TEAM DISCUSSION BOARD ({})", chat.team_board.len()))
                .size(11.5)
                .strong()
                .color(accent_violet()),
        );
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .id_salt(("team_board_feed", chat.id.as_str()))
            .auto_shrink([false, true])
            .max_height(240.0)
            .show(ui, |ui| {
                if chat.team_board.is_empty() {
                    ui.label(
                        RichText::new("Specialists post proposals, critiques, decisions, and handoffs here as they collaborate.")
                            .size(11.0)
                            .color(text_muted()),
                    );
                } else {
                    for m in chat.team_board.iter().rev() {
                        let col = match m.kind {
                            TeamMessageKind::Decision => accent_emerald(),
                            TeamMessageKind::Handoff => accent_indigo(),
                            TeamMessageKind::Proposal => accent_cyan(),
                            TeamMessageKind::Critique => accent_amber(),
                            TeamMessageKind::Question => accent_violet(),
                            TeamMessageKind::Status => text_secondary(),
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!("{} -> {}", m.from_role, m.to_role))
                                    .size(11.0)
                                    .strong()
                                    .color(col),
                            );
                            theme::pill_badge(ui, m.kind.label(), col);
                            ui.label(
                                RichText::new(m.timestamp.format("%H:%M:%S").to_string())
                                    .size(9.8)
                                    .monospace()
                                    .color(text_muted()),
                            );
                        });
                        ui.label(RichText::new(&m.content).size(11.2).color(text_primary()));
                        ui.add_space(5.0);
                    }
                }
            });
    });
}
