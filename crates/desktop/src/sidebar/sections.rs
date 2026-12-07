//! Chats list section and on-demand Company Specialist Team section in the left sidebar.

use super::{ClickableCardConfig, card_label, clickable_card, dept_color};
use crate::app::{ColibriAgentApp, MainTab};
use crate::views::chat;
use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    text_muted, text_primary,
};
use colibri_ide_agent::{
    ChatSession, Department, ExecutionPolicy, department_for_role, specialists_by_department,
};
use colibri_ide_core::{ThinkingMode, ellipsis};
use egui::{Color32, RichText};

#[derive(Default)]
pub(super) struct SidebarDeferred {
    pub switch_chat: Option<String>,
    pub delete_chat: Option<String>,
    pub commit_rename: Option<(String, String)>,
    pub cancel_rename: bool,
    pub resume_agent_req: Option<(String, String)>,
    pub resume_all_chat: Option<String>,
}

pub(super) fn render_chats_section(
    app: &mut ColibriAgentApp,
    ui: &mut egui::Ui,
    chats: &[ChatSession],
    current_model_id: &str,
    deferred: &mut SidebarDeferred,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("CHATS ({})", chats.len()))
                .size(11.5)
                .strong()
                .color(text_muted()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("+ Chat")
                .on_hover_text("Create a new independent chat session")
                .clicked()
            {
                let ws = app.workspace.clone();
                app.start_new_chat(ws, current_model_id.to_string());
            }
        });
    });
    ui.add_space(4.0);

    egui::ScrollArea::vertical()
        .id_salt("chats_list")
        .max_height(195.0)
        .show(ui, |ui| {
            for c in chats {
                let selected = c.id == app.selected_chat_id;
                let running = c.active_agent_count();
                let is_renaming = app.renaming_chat_id.as_deref() == Some(c.id.as_str());
                let tooltip = format!(
                    "{}\nWorkspace: {}\nModel: {}\nAgents: {} ({} running)\n(Click anywhere to open · Double-click or ✏ to rename)",
                    c.title,
                    c.workspace
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "None".into()),
                    if c.model_id.is_empty() { "default" } else { &c.model_id },
                    c.agents.len(),
                    running
                );

                let (clicked, double_clicked) = clickable_card(
                    ui,
                    ("chat_card", c.id.as_str()),
                    ClickableCardConfig {
                        selected,
                        selected_fill: Color32::from_rgba_unmultiplied(108, 114, 255, 42),
                        selected_stroke: accent_indigo(),
                        hover_stroke: Color32::from_rgba_unmultiplied(108, 114, 255, 160),
                        interactive: !is_renaming,
                        tooltip: Some(&tooltip),
                        margin: egui::Margin::symmetric(8, 6),
                        default_height: 46.0,
                    },
                    |ui, child_clicked| {
                        if is_renaming {
                            ui.horizontal(|ui| {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut app.rename_chat_draft)
                                        .desired_width((ui.available_width() - 56.0).max(90.0))
                                        .hint_text("Chat name..."),
                                );
                                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    deferred.commit_rename = Some((c.id.clone(), app.rename_chat_draft.clone()));
                                } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                    deferred.cancel_rename = true;
                                }
                                if ui.small_button("✓").clicked() {
                                    *child_clicked = true;
                                    deferred.commit_rename = Some((c.id.clone(), app.rename_chat_draft.clone()));
                                }
                                if ui.small_button("✕").clicked() {
                                    *child_clicked = true;
                                    deferred.cancel_rename = true;
                                }
                            });
                        } else {
                            ui.horizontal(|ui| {
                                theme::status_dot(
                                    ui,
                                    if running > 0 {
                                        accent_cyan()
                                    } else if selected {
                                        accent_emerald()
                                    } else {
                                        text_muted()
                                    },
                                    running > 0,
                                );
                                card_label(
                                    ui,
                                    RichText::new(ellipsis(&c.title, 20))
                                        .size(12.2)
                                        .strong()
                                        .color(text_primary()),
                                );
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui
                                        .small_button(RichText::new("×").color(accent_rose()))
                                        .on_hover_text("Delete chat, remove all its agents & stop processes")
                                        .clicked()
                                    {
                                        *child_clicked = true;
                                        deferred.delete_chat = Some(c.id.clone());
                                    }
                                    if ui.small_button("✏").on_hover_text("Rename chat").clicked() {
                                        *child_clicked = true;
                                        app.renaming_chat_id = Some(c.id.clone());
                                        app.rename_chat_draft = c.title.clone();
                                    }
                                    if running > 0 {
                                        card_label(ui, RichText::new(format!("{running}⚡")).size(10.0).color(accent_cyan()));
                                    }
                                });
                            });
                        }
                        let model_short = if c.model_id.is_empty() {
                            "auto".to_string()
                        } else {
                            ellipsis(&c.model_id, 16)
                        };
                        let ag_tag = if c.specialist_count() == 0 {
                            "direct".to_string()
                        } else {
                            format!("{} ag", c.specialist_count())
                        };
                        ui.horizontal_wrapped(|ui| {
                            card_label(
                                ui,
                                RichText::new(format!("📂 {} · {} · {ag_tag}", c.workspace_label(), model_short))
                                    .size(10.0)
                                    .color(text_muted()),
                            );
                            if c.workflow.plan_mode {
                                card_label(ui, RichText::new("PLAN").size(9.5).strong().color(accent_violet()));
                            }
                            if !c.skill_overrides.is_empty() {
                                card_label(ui, RichText::new(format!("✨{}", c.skill_overrides.len())).size(9.5).color(accent_amber()));
                            }
                        });
                    },
                );
                if double_clicked {
                    app.renaming_chat_id = Some(c.id.clone());
                    app.rename_chat_draft = c.title.clone();
                } else if clicked {
                    deferred.switch_chat = Some(c.id.clone());
                    app.active_tab = MainTab::Agents;
                }
                ui.add_space(4.0);
            }
        });
}

pub(super) fn render_agents_section(
    app: &mut ColibriAgentApp,
    ui: &mut egui::Ui,
    chat_sess: &ChatSession,
    deferred: &mut SidebarDeferred,
) {
    let chat_running = chat_sess.active_agent_count();
    let resumable_count = chat_sess.agents.iter().filter(|a| a.can_resume()).count();
    let specialist_count = chat_sess.specialist_count();
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("CHAT AGENTS ({specialist_count})"))
                .size(11.5)
                .strong()
                .color(text_muted()),
        );
        render_recruit_popup(app, ui, chat_sess);
        if resumable_count > 0
            && ui
                .add(
                    egui::Button::new(
                        RichText::new(format!("▶ Resume ({resumable_count})"))
                            .size(10.5)
                            .color(Color32::WHITE),
                    )
                    .fill(accent_emerald()),
                )
                .on_hover_text("Resume all stopped/errored agents in this chat")
                .clicked()
        {
            deferred.resume_all_chat = Some(chat_sess.id.clone());
        }
        if chat_running > 0
            && ui.small_button(RichText::new("Stop Chat").color(accent_rose())).clicked()
        {
            app.fleet.stop_chat(&chat_sess.id);
        }
    });
    ui.add_space(4.0);

    egui::ScrollArea::vertical()
        .id_salt("chat_agents_list")
        .max_height(195.0)
        .show(ui, |ui| {
            let is_general = chat_sess.is_general_view();
            let top_label = if specialist_count == 0 {
                "Direct Chat (No agents)".to_string()
            } else {
                format!("General Chat (All · {specialist_count})")
            };
            let (general_clicked, _) = clickable_card(
                ui,
                ("general_chat_card", chat_sess.id.as_str()),
                ClickableCardConfig {
                    selected: is_general,
                    selected_fill: Color32::from_rgba_unmultiplied(108, 114, 255, 42),
                    selected_stroke: accent_indigo(),
                    hover_stroke: Color32::from_rgba_unmultiplied(108, 114, 255, 160),
                    interactive: true,
                    tooltip: Some("Direct Q&A runs with 0 agents; work tasks activate specialists automatically"),
                    margin: egui::Margin::symmetric(8, 6),
                    default_height: 30.0,
                },
                |ui, _| {
                    card_label(
                        ui,
                        RichText::new(top_label)
                            .size(11.8)
                            .strong()
                            .color(if is_general {
                                if theme::is_dark() { Color32::WHITE } else { accent_indigo() }
                            } else {
                                text_primary()
                            }),
                    );
                },
            );
            if general_clicked {
                app.fleet.focus_general_chat(&chat_sess.id);
                app.active_tab = MainTab::Agents;
            }
            ui.add_space(4.0);

            if specialist_count == 0 {
                ui.label(
                    RichText::new("No agents active — Q&A answers directly; work tasks recruit specialists automatically.")
                        .size(10.5)
                        .color(text_muted()),
                );
            }

            for a in chat_sess.specialists() {
                let selected = chat_sess.focused_agent_id.as_deref() == Some(a.id.as_str());
                let mut agent_tip = format!(
                    "{}\nStatus: {} · step {} · Thinking: {}\nClick anywhere on card to focus this agent",
                    a.role,
                    a.status.label(),
                    a.step_count,
                    a.thinking_mode.label()
                );
                if !a.last_activity.is_empty() && a.last_activity != "Ready" {
                    agent_tip.push_str(&format!("\n{}", a.last_activity));
                }

                let (agent_clicked, _) = clickable_card(
                    ui,
                    ("agent_card", chat_sess.id.as_str(), a.id.as_str()),
                    ClickableCardConfig {
                        selected,
                        selected_fill: Color32::from_rgba_unmultiplied(56, 189, 248, 32),
                        selected_stroke: accent_cyan(),
                        hover_stroke: Color32::from_rgba_unmultiplied(56, 189, 248, 160),
                        interactive: true,
                        tooltip: Some(&agent_tip),
                        margin: egui::Margin::symmetric(8, 5),
                        default_height: 50.0,
                    },
                    |ui, child_clicked| {
                        ui.horizontal(|ui| {
                            theme::status_dot(ui, chat::status_color(a.status), a.status.is_active());
                            card_label(
                                ui,
                                RichText::new(ellipsis(&a.role, 20))
                                    .size(12.0)
                                    .strong()
                                    .color(text_primary()),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if chat_sess.agents.len() > 1
                                    && ui.small_button("×").on_hover_text("Remove agent from chat").clicked()
                                {
                                    *child_clicked = true;
                                    app.fleet.remove_agent(&chat_sess.id, &a.id);
                                }
                                if a.can_resume()
                                    && ui
                                        .add(egui::Button::new(RichText::new("▶").size(10.0).color(Color32::WHITE)).fill(accent_emerald()))
                                        .on_hover_text("Resume this agent from where it stopped")
                                        .clicked()
                                {
                                    *child_clicked = true;
                                    deferred.resume_agent_req = Some((chat_sess.id.clone(), a.id.clone()));
                                }
                                let think_badge = if a.thinking_mode == ThinkingMode::Off {
                                    "⚡ Fast".to_string()
                                } else {
                                    format!("🧠 {}", a.thinking_mode.label())
                                };
                                card_label(
                                    ui,
                                    RichText::new(think_badge)
                                        .size(10.0)
                                        .color(chat::thinking_color(a.thinking_mode)),
                                );
                                if a.status.is_executing()
                                    && let Some(t0) = a.run_started_at
                                {
                                    let secs = (chrono::Local::now() - t0).num_seconds().max(0);
                                    card_label(
                                        ui,
                                        RichText::new(crate::views::progress::format_elapsed_hms(secs))
                                            .monospace()
                                            .size(10.0)
                                            .color(accent_amber()),
                                    );
                                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                                }
                            });
                        });
                        ui.horizontal_wrapped(|ui| {
                            let dept = department_for_role(&a.role);
                            card_label(ui, RichText::new(dept.short_tag()).size(9.0).strong().color(dept_color(dept)));
                            card_label(
                                ui,
                                RichText::new(a.status.label())
                                    .size(10.0)
                                    .strong()
                                    .color(chat::status_color(a.status)),
                            );
                            if a.step_count > 0 {
                                card_label(ui, RichText::new(format!("· step {}", a.step_count)).size(10.0).color(text_muted()));
                            }
                        });
                        if !a.last_activity.is_empty() && a.last_activity != "Ready" {
                            let col = if a.last_error.is_some() { accent_rose() } else { text_muted() };
                            card_label(ui, RichText::new(ellipsis(&a.last_activity, 38)).size(9.5).color(col));
                        }
                    },
                );
                if agent_clicked {
                    app.fleet.select_agent_in_chat(&chat_sess.id, &a.id);
                    app.active_tab = MainTab::Agents;
                }
                ui.add_space(3.0);
            }
        });
}

fn render_recruit_popup(app: &mut ColibriAgentApp, ui: &mut egui::Ui, chat_sess: &ChatSession) {
    let popup_id = ui.make_persistent_id(("recruit_specialist_popup", chat_sess.id.as_str()));
    let add_btn = ui
        .small_button("+ Specialist ▼")
        .on_hover_text("Recruit a specialist on-demand from Product, Design, Engineering, QA/DevOps, or Marketing");
    if add_btn.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    egui::popup_above_or_below_widget(
        ui,
        popup_id,
        &add_btn,
        egui::AboveOrBelow::Below,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(275.0);
            ui.set_max_width(320.0);
            ui.label(RichText::new("Recruit Specialist (On Demand)").size(11.8).strong().color(text_primary()));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("recruit_scroll").max_height(340.0).show(ui, |ui| {
                for &dept in Department::all_recruitable() {
                    ui.label(RichText::new(dept.label()).size(10.8).strong().color(dept_color(dept)));
                    for sp in specialists_by_department(dept) {
                        let already_in = chat_sess.agents.iter().any(|a| a.role.eq_ignore_ascii_case(sp.role));
                        let lbl = if already_in {
                            format!("✓ {} (in chat)", sp.role)
                        } else {
                            format!("+ {}", sp.role)
                        };
                        if ui
                            .selectable_label(
                                already_in,
                                RichText::new(lbl)
                                    .size(11.5)
                                    .color(if already_in { text_muted() } else { text_primary() }),
                            )
                            .on_hover_text(sp.summary)
                            .clicked()
                        {
                            if let Some((aid, _, _)) = app.fleet.ensure_specialist_in_chat(
                                &chat_sess.id,
                                None,
                                sp.role,
                                sp.default_thinking,
                                sp.default_policy,
                            ) {
                                app.fleet.select_agent_in_chat(&chat_sess.id, &aid);
                                app.active_tab = MainTab::Agents;
                            }
                            ui.memory_mut(|m| m.close_popup());
                        }
                    }
                    ui.add_space(4.0);
                }
            });
            ui.separator();
            if ui.small_button("+ Custom Agent").clicked()
                && let Some(aid) = app.fleet.create_agent_in_chat(
                    &chat_sess.id,
                    format!("Specialist #{}", chat_sess.agents.len() + 1),
                    ThinkingMode::Medium,
                    ExecutionPolicy::Auto,
                )
            {
                app.fleet.select_agent_in_chat(&chat_sess.id, &aid);
                app.active_tab = MainTab::Agents;
                ui.memory_mut(|m| m.close_popup());
            }
        },
    );
}
