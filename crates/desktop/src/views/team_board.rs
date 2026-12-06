//! Live Company Team Board (Kanban + File Ownership Map + Per-Department Thinking Profiles
//! + Shared Team Discussion Feed + Reassign to Department).

use crate::views::chat::{status_color, thinking_color};
use crate::views::theme::{
    self, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_INDIGO, ACCENT_ROSE, ACCENT_VIOLET,
    BG_CARD, BG_ELEVATED, BORDER_SUBTLE, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use colibri_ide_agent::{
    AgentSession, AgentStatus, ChatSession, Department, TeamMessageKind, company_roster,
    department_for_role,
};
use colibri_ide_core::{ThinkingMode, ellipsis};
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};

pub enum TeamBoardAction {
    FocusAgent(String),
    FocusGeneralChat,
    RecruitSpecialist(String),
    ReassignAgent { agent_id: String, target_role: String },
    SetDepartmentThinking { department: Department, mode: ThinkingMode },
}

fn dept_accent(dept: Department) -> Color32 {
    match dept {
        Department::Coordination => ACCENT_INDIGO,
        Department::Product => ACCENT_AMBER,
        Department::Design => ACCENT_VIOLET,
        Department::Engineering => ACCENT_CYAN,
        Department::QualityOps => ACCENT_EMERALD,
        Department::Marketing => ACCENT_ROSE,
    }
}

pub fn render_team_board_view(ui: &mut Ui, chat: Option<&ChatSession>) -> Option<TeamBoardAction> {
    let mut action: Option<TeamBoardAction> = None;
    let Some(chat) = chat else {
        ui.label(RichText::new("No active chat session.").color(TEXT_MUTED));
        return None;
    };

    // 1. Header + Department Default Thinking Profiles
    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("🏢 TEAM BOARD — {}", chat.title))
                    .size(14.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            theme::pill_badge(
                ui,
                &format!("{} specialist(s) · {} active", chat.agents.len(), chat.active_agent_count()),
                ACCENT_CYAN,
            );
            if ui.small_button("🌐 Open General Chat").clicked() {
                action = Some(TeamBoardAction::FocusGeneralChat);
            }
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new("Department Default Thinking Effort (applies to existing & newly recruited specialists):")
                .size(10.8)
                .color(TEXT_MUTED),
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for &dept in Department::all_recruitable() {
                let cur = chat.thinking_for_department(dept, ThinkingMode::Medium);
                egui::Frame::new()
                    .fill(BG_ELEVATED)
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(dept_accent(dept).r(), dept_accent(dept).g(), dept_accent(dept).b(), 95)))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(dept.label()).size(10.8).strong().color(dept_accent(dept)));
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

    // 2. 4-Column Kanban Board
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

    let kanban_h = (ui.available_height() * 0.54).max(200.0);
    ui.columns(4, |cols| {
        let specs: [(&str, Color32, &[&AgentSession]); 4] = [
            ("⏳ Queued / Planning", ACCENT_VIOLET, &queued),
            ("⚡ In Progress", ACCENT_CYAN, &active),
            ("⏸ Waiting / Blocked", ACCENT_AMBER, &waiting),
            ("✅ Done / Ready", ACCENT_EMERALD, &done),
        ];
        for (i, (title, accent, items)) in specs.into_iter().enumerate() {
            let ui = &mut cols[i];
            egui::Frame::new()
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_height(kanban_h);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).size(11.5).strong().color(accent));
                        theme::pill_badge(ui, &items.len().to_string(), accent);
                    });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt(("kanban_col", i))
                        .max_height((kanban_h - 36.0).max(120.0))
                        .show(ui, |ui| {
                            if items.is_empty() {
                                ui.label(RichText::new("—").size(11.0).color(TEXT_MUTED));
                            } else {
                                for ag in items {
                                    if let Some(a) = render_kanban_card(ui, ag) {
                                        action = Some(a);
                                    }
                                    ui.add_space(6.0);
                                }
                            }
                        });
                });
        }
    });

    ui.add_space(8.0);

    // 3. Bottom Split: File Ownership Map + Shared Team Discussion Feed
    ui.columns(2, |cols| {
        // Left: Owned Files Map + On-Demand Quick Recruit
        theme::card_frame().show(&mut cols[0], |ui| {
            ui.label(RichText::new("📁 FILE OWNERSHIP MAP (Parallel Conflict-Free)").size(11.5).strong().color(ACCENT_CYAN));
            ui.add_space(4.0);
            let mut any_owned = false;
            for ag in &chat.agents {
                if !ag.owned_files.is_empty() {
                    any_owned = true;
                    ui.horizontal_wrapped(|ui| {
                        let d = department_for_role(&ag.role);
                        theme::pill_badge(ui, &ag.role, dept_accent(d));
                        for f in &ag.owned_files {
                            ui.label(RichText::new(format!("📄 {f}")).monospace().size(10.8).color(TEXT_PRIMARY));
                        }
                    });
                }
            }
            if !any_owned {
                ui.label(
                    RichText::new("No exclusive file locks assigned yet. When Orchestrator splits multi-file work, each specialist's owned files appear here.")
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
            }
            ui.separator();
            ui.label(RichText::new("Quick Recruit Specialist:").size(10.8).color(TEXT_MUTED));
            ui.horizontal_wrapped(|ui| {
                for sp in company_roster().iter().filter(|p| p.department != Department::Coordination) {
                    let in_chat = chat.agents.iter().any(|a| a.role.eq_ignore_ascii_case(sp.role));
                    if !in_chat && ui.small_button(format!("+ {}", sp.role)).on_hover_text(sp.summary).clicked() {
                        action = Some(TeamBoardAction::RecruitSpecialist(sp.role.to_string()));
                    }
                }
            });
        });

        // Right: Shared Team Discussion Feed
        theme::card_frame().show(&mut cols[1], |ui| {
            ui.label(
                RichText::new(format!("🤝 TEAM DISCUSSION BOARD ({})", chat.team_board.len()))
                    .size(11.5)
                    .strong()
                    .color(ACCENT_VIOLET),
            );
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .id_salt("team_board_feed")
                .max_height((ui.available_height() - 10.0).max(120.0))
                .show(ui, |ui| {
                    if chat.team_board.is_empty() {
                        ui.label(
                            RichText::new("Specialists post proposals, critiques, decisions, and handoffs here as they collaborate.")
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    } else {
                        for m in chat.team_board.iter().rev() {
                            let col = match m.kind {
                                TeamMessageKind::Decision => ACCENT_EMERALD,
                                TeamMessageKind::Handoff => ACCENT_INDIGO,
                                TeamMessageKind::Proposal => ACCENT_CYAN,
                                TeamMessageKind::Critique => ACCENT_AMBER,
                                TeamMessageKind::Question => ACCENT_VIOLET,
                                TeamMessageKind::Status => TEXT_SECONDARY,
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!("{} → {}", m.from_role, m.to_role))
                                        .size(11.0)
                                        .strong()
                                        .color(col),
                                );
                                theme::pill_badge(ui, m.kind.label(), col);
                                ui.label(RichText::new(m.timestamp.format("%H:%M:%S").to_string()).size(9.8).monospace().color(TEXT_MUTED));
                            });
                            ui.label(RichText::new(&m.content).size(11.2).color(TEXT_PRIMARY));
                            ui.add_space(5.0);
                        }
                    }
                });
        });
    });

    action
}

fn render_kanban_card(ui: &mut Ui, ag: &AgentSession) -> Option<TeamBoardAction> {
    let mut action: Option<TeamBoardAction> = None;
    let dept = department_for_role(&ag.role);
    let accent = dept_accent(dept);

    egui::Frame::new()
        .fill(BG_ELEVATED)
        .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 100)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                theme::status_dot(ui, status_color(ag.status), ag.status.is_active());
                ui.label(RichText::new(&ag.role).size(11.5).strong().color(TEXT_PRIMARY));
                ui.label(RichText::new(dept.short_tag()).size(9.0).strong().color(accent));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(ag.status.label()).size(10.0).color(status_color(ag.status)));
                ui.label(RichText::new(format!("· {}", ag.thinking_mode.label())).size(10.0).color(thinking_color(ag.thinking_mode)));
                if ag.step_count > 0 {
                    ui.label(RichText::new(format!("· step {}", ag.step_count)).size(10.0).color(TEXT_MUTED));
                }
            });
            let focus = if !ag.current_focus.is_empty() {
                ag.current_focus.as_str()
            } else {
                ag.last_activity.as_str()
            };
            if !focus.is_empty() && focus != "Ready" {
                ui.label(RichText::new(ellipsis(focus, 48)).size(10.0).color(TEXT_SECONDARY));
            }
            if !ag.owned_files.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for f in &ag.owned_files {
                        ui.label(RichText::new(format!("📄 {f}")).monospace().size(9.5).color(ACCENT_CYAN));
                    }
                });
            }
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("Open").on_hover_text("Focus this specialist in Chat").clicked() {
                    action = Some(TeamBoardAction::FocusAgent(ag.id.clone()));
                }
                egui::ComboBox::from_id_salt(("reassign_cb", ag.id.as_str()))
                    .selected_text(RichText::new("↪ Reassign").size(10.0))
                    .width(96.0)
                    .show_ui(ui, |ui| {
                        for sp in company_roster().iter().filter(|p| p.department != Department::Coordination && !p.role.eq_ignore_ascii_case(&ag.role)) {
                            if ui.selectable_label(false, sp.role).clicked() {
                                action = Some(TeamBoardAction::ReassignAgent {
                                    agent_id: ag.id.clone(),
                                    target_role: sp.role.to_string(),
                                });
                            }
                        }
                    });
            });
        });

    action
}
