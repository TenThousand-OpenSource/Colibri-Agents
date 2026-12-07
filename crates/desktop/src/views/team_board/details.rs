//! Clickable Team Board Kanban cards and expanded Task Detail Inspector showing who assigned
//! each task (User, Orchestrator, or specialist), full prompt text, DAG dependencies, and steps.

use super::{TeamBoardAction, dept_accent};
use crate::views::chat::{status_color, thinking_color};
use crate::views::theme::{
    self, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet, bg_canvas,
    bg_elevated, bg_hover, border_strong, border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_agent::{
    AgentSession, ChatSession, DagNode, Department, StepStatus, TimelineItem, company_roster,
    department_for_role,
};
use colibri_ide_core::ellipsis;
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};

pub(super) struct AssignedTaskInfo {
    pub assigned_by: String,
    pub is_delegated: bool,
    pub timestamp: Option<String>,
    pub prompt: String,
    pub all_tasks: Vec<(String, String, String)>, // (assigned_by, time, prompt)
}

/// Extracts who assigned the task and the exact prompt(s) given to `ag`.
pub(super) fn extract_agent_task_info(chat: &ChatSession, ag: &AgentSession) -> AssignedTaskInfo {
    let mut all_tasks: Vec<(String, String, String)> = Vec::new();
    for item in &ag.timeline {
        if let TimelineItem::User {
            text,
            delegated_by,
            timestamp,
            ..
        } = item
        {
            let sender = delegated_by
                .clone()
                .unwrap_or_else(|| "User".to_string());
            all_tasks.push((
                sender,
                timestamp.format("%H:%M:%S").to_string(),
                text.clone(),
            ));
        }
    }

    if let Some((by, ts, text)) = all_tasks.last() {
        return AssignedTaskInfo {
            assigned_by: by.clone(),
            is_delegated: by != "User",
            timestamp: Some(ts.clone()),
            prompt: text.clone(),
            all_tasks,
        };
    }

    // Fallback to DAG node prompt if queued before first timeline item
    if let Some(node) = find_dag_node_for_agent(chat, ag) {
        return AssignedTaskInfo {
            assigned_by: "Orchestrator (Task DAG)".to_string(),
            is_delegated: true,
            timestamp: None,
            prompt: if node.prompt.is_empty() {
                node.title.clone()
            } else {
                node.prompt.clone()
            },
            all_tasks,
        };
    }

    // Fallback to worker context snapshot
    if let Some(ctx) = &ag.last_context
        && !ctx.assigned_instruction.trim().is_empty()
    {
        return AssignedTaskInfo {
            assigned_by: "Orchestrator".to_string(),
            is_delegated: true,
            timestamp: None,
            prompt: ctx.assigned_instruction.clone(),
            all_tasks,
        };
    }

    AssignedTaskInfo {
        assigned_by: "Unassigned".to_string(),
        is_delegated: false,
        timestamp: None,
        prompt: String::new(),
        all_tasks,
    }
}

fn find_dag_node_for_agent<'a>(chat: &'a ChatSession, ag: &AgentSession) -> Option<&'a DagNode> {
    let dag = chat.workflow.active_dag.as_ref()?;
    dag.nodes
        .iter()
        .find(|n| n.agent_id.as_deref() == Some(ag.id.as_str()))
        .or_else(|| {
            dag.nodes
                .iter()
                .find(|n| n.role.eq_ignore_ascii_case(&ag.role))
        })
}

/// Renders a single Kanban card. Returns `(optional_action, card_was_clicked_to_inspect)`.
pub(super) fn render_kanban_card(
    ui: &mut Ui,
    chat: &ChatSession,
    ag: &AgentSession,
    selected: bool,
) -> (Option<TeamBoardAction>, bool) {
    let mut action: Option<TeamBoardAction> = None;
    let mut inspect_clicked = false;
    let dept = department_for_role(&ag.role);
    let accent = dept_accent(dept);
    let info = extract_agent_task_info(chat, ag);

    let fill = if selected { bg_hover() } else { bg_elevated() };
    let stroke = if selected {
        Stroke::new(1.8_f32, accent)
    } else {
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 105),
        )
    };

    let card_resp = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 2.0).max(140.0));

            // Clickable header + task summary block
            let body_resp = ui
                .vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        theme::status_dot(ui, status_color(ag.status), ag.status.is_active());
                        ui.label(RichText::new(&ag.role).size(11.5).strong().color(text_primary()));
                        ui.label(RichText::new(dept.short_tag()).size(9.0).strong().color(accent));
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(ag.status.label()).size(10.0).color(status_color(ag.status)));
                        ui.label(
                            RichText::new(format!("· {}", ag.thinking_mode.label()))
                                .size(10.0)
                                .color(thinking_color(ag.thinking_mode)),
                        );
                        if ag.step_count > 0 {
                            ui.label(
                                RichText::new(format!("· step {}", ag.step_count))
                                    .size(10.0)
                                    .color(text_muted()),
                            );
                        }
                    });

                    // Origin badge ("From: Orchestrator" / "From: User")
                    if info.assigned_by != "Unassigned" {
                        ui.add_space(2.0);
                        let by_col = if info.is_delegated {
                            accent_violet()
                        } else {
                            accent_indigo()
                        };
                        ui.label(
                            RichText::new(format!("From: {}", info.assigned_by))
                                .size(9.8)
                                .strong()
                                .color(by_col),
                        );
                    }

                    // Show concise task preview or current focus
                    let preview = if !info.prompt.is_empty() {
                        info.prompt.lines().next().unwrap_or(&info.prompt)
                    } else if !ag.current_focus.is_empty() {
                        ag.current_focus.as_str()
                    } else {
                        ag.last_activity.as_str()
                    };
                    if !preview.is_empty() && preview != "Ready" {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(ellipsis(preview, 72))
                                .size(10.2)
                                .color(text_secondary()),
                        );
                    }
                    if !ag.owned_files.is_empty() {
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            for f in &ag.owned_files {
                                ui.label(RichText::new(f).monospace().size(9.5).color(accent_cyan()));
                            }
                        });
                    }
                    if let Some(ref ctx) = ag.last_context {
                        let sk_n = ctx.strict_skills.len()
                            + ctx.pinned_skills.len()
                            + ctx.on_demand_skills.len();
                        let tl_n = ctx.tool_names.len();
                        if sk_n > 0 || tl_n > 0 {
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(format!(
                                    "{sk_n} skill{} · {tl_n} tool{}",
                                    if sk_n == 1 { "" } else { "s" },
                                    if tl_n == 1 { "" } else { "s" }
                                ))
                                .size(9.6)
                                .monospace()
                                .color(if sk_n > 0 { accent_emerald() } else { text_muted() }),
                            );
                        }
                    }
                })
                .response
                .interact(egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Click to inspect full assigned task, sender, and progress");

            if body_resp.clicked() {
                inspect_clicked = true;
            }

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .small_button(if selected { "Hide" } else { "Details" })
                    .on_hover_text("Inspect full task & who assigned it")
                    .clicked()
                {
                    inspect_clicked = true;
                }
                if ui
                    .small_button("Open")
                    .on_hover_text("Focus this specialist in Chat")
                    .clicked()
                {
                    action = Some(TeamBoardAction::FocusAgent(ag.id.clone()));
                }
                egui::ComboBox::from_id_salt(("reassign_cb", ag.id.as_str()))
                    .selected_text(RichText::new("Reassign").size(10.0))
                    .width(88.0)
                    .show_ui(ui, |ui| {
                        for sp in company_roster().iter().filter(|p| {
                            p.department != Department::Coordination
                                && !p.role.eq_ignore_ascii_case(&ag.role)
                        }) {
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

    let _ = card_resp;
    (action, inspect_clicked)
}

/// Renders the expanded Task Detail Inspector below the Kanban board when a card is selected.
pub(super) fn render_task_detail_panel(
    ui: &mut Ui,
    chat: &ChatSession,
    ag: &AgentSession,
    inner_w: f32,
) -> (Option<TeamBoardAction>, bool) {
    let mut action: Option<TeamBoardAction> = None;
    let mut close_clicked = false;
    let dept = department_for_role(&ag.role);
    let accent = dept_accent(dept);
    let info = extract_agent_task_info(chat, ag);
    let dag_node = find_dag_node_for_agent(chat, ag);

    egui::Frame::new()
        .fill(theme::bg_card())
        .stroke(Stroke::new(1.5_f32, accent))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);

            // Header row
            ui.horizontal_wrapped(|ui| {
                theme::status_dot(ui, status_color(ag.status), ag.status.is_active());
                ui.label(
                    RichText::new(format!("TASK DETAILS — {}", ag.role))
                        .size(13.0)
                        .strong()
                        .color(text_primary()),
                );
                theme::pill_badge(ui, dept.label(), accent);
                theme::pill_badge(ui, ag.status.label(), status_color(ag.status));
                theme::pill_badge(ui, ag.thinking_mode.label(), thinking_color(ag.thinking_mode));
                if let Some(ref model) = ag.model_override {
                    theme::pill_badge(ui, model, accent_indigo());
                } else if !chat.model_id.is_empty() {
                    theme::pill_badge(ui, &chat.model_id, accent_indigo());
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("× Close").clicked() {
                        close_clicked = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Open in Chat >")
                                    .size(11.2)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(accent_indigo())
                            .corner_radius(CornerRadius::same(6)),
                        )
                        .clicked()
                    {
                        action = Some(TeamBoardAction::FocusAgent(ag.id.clone()));
                    }
                });
            });

            ui.add_space(6.0);

            // Metadata bar: Assigned By + Timestamp + DAG Node / Dependencies
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Assigned by:").size(11.2).color(text_muted()));
                let by_col = if info.is_delegated {
                    accent_violet()
                } else {
                    accent_indigo()
                };
                theme::pill_badge(ui, &info.assigned_by, by_col);

                if let Some(ref ts) = info.timestamp {
                    ui.label(RichText::new(format!("at {ts}")).size(10.8).monospace().color(text_muted()));
                }
                if let Some(node) = dag_node {
                    ui.separator();
                    ui.label(RichText::new("DAG Node:").size(11.0).color(text_muted()));
                    theme::pill_badge(ui, &format!("{} ({})", node.id, node.status.label()), accent_cyan());
                    if !node.depends_on.is_empty() {
                        ui.label(
                            RichText::new(format!("depends on: {}", node.depends_on.join(", ")))
                                .size(10.8)
                                .monospace()
                                .color(text_secondary()),
                        );
                    }
                }
            });

            // Owned Files
            if !ag.owned_files.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Owned files:").size(11.0).color(text_muted()));
                    for f in &ag.owned_files {
                        theme::pill_badge(ui, f, accent_cyan());
                    }
                });
            }

            // Skills & Exposed Tools for this specialist
            render_skills_and_tools_summary(ui, ag, dag_node);

            ui.add_space(8.0);

            // Full Assigned Task Prompt(s)
            ui.label(
                RichText::new(if info.all_tasks.len() > 1 {
                    format!("ASSIGNED TASKS ({})", info.all_tasks.len())
                } else {
                    "ASSIGNED TASK".to_string()
                })
                .size(11.0)
                .strong()
                .color(accent_indigo()),
            );
            ui.add_space(3.0);
            egui::Frame::new()
                .fill(bg_canvas())
                .stroke(Stroke::new(1.0_f32, border_strong()))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_min_width((inner_w - 22.0).max(200.0));
                    egui::ScrollArea::vertical()
                        .id_salt(("team_board_task_prompt_scroll", ag.id.as_str()))
                        .auto_shrink([false, true])
                        .max_height(200.0)
                        .show(ui, |ui| {
                            if info.all_tasks.len() > 1 {
                                for (idx, (sender, ts, prompt)) in info.all_tasks.iter().enumerate() {
                                    if idx > 0 {
                                        ui.separator();
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(format!("#{} · From: {}", idx + 1, sender))
                                                .size(10.5)
                                                .strong()
                                                .color(if sender == "User" { accent_indigo() } else { accent_violet() }),
                                        );
                                        ui.label(RichText::new(ts).size(10.0).monospace().color(text_muted()));
                                    });
                                    ui.add_space(2.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(prompt).size(11.5).color(text_primary()),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                }
                            } else if !info.prompt.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&info.prompt).size(11.5).color(text_primary()),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            } else {
                                ui.label(
                                    RichText::new("No task prompt has been assigned to this specialist yet.")
                                        .size(11.2)
                                        .color(text_muted()),
                                );
                            }
                        });
                });

            // Live Progress Steps (if agent published a step checklist)
            if !ag.steps.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("PROGRESS STEPS").size(11.0).strong().color(accent_cyan()));
                ui.add_space(2.0);
                for st in &ag.steps {
                    let (col, pulse) = match st.status {
                        StepStatus::Done => (accent_emerald(), false),
                        StepStatus::InProgress => (accent_cyan(), true),
                        StepStatus::Failed => (accent_rose(), false),
                        StepStatus::Pending => (text_muted(), false),
                    };
                    let tag = match st.status {
                        StepStatus::Done => "done",
                        StepStatus::InProgress => "active",
                        StepStatus::Failed => "failed",
                        StepStatus::Pending => "todo",
                    };
                    ui.horizontal_wrapped(|ui| {
                        theme::status_dot(ui, col, pulse);
                        ui.label(RichText::new(format!("[{tag}]")).size(9.8).monospace().color(col));
                        ui.label(RichText::new(&st.title).size(11.2).color(text_primary()));
                    });
                }
            }

            // Last Error or Current Activity / Final Summary
            if let Some(ref err) = ag.last_error {
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(
                        accent_rose().r(),
                        accent_rose().g(),
                        accent_rose().b(),
                        22,
                    ))
                    .stroke(Stroke::new(1.0_f32, accent_rose()))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("Last error: {err}"))
                                .size(11.0)
                                .color(accent_rose()),
                        );
                    });
            } else if let Some(last_summary) = ag.timeline.iter().rev().find_map(|it| {
                if let TimelineItem::Assistant { content, .. } = it
                    && !content.trim().is_empty()
                {
                    return Some(content.as_str());
                }
                None
            }) {
                ui.add_space(8.0);
                ui.label(
                    RichText::new("LATEST OUTPUT PREVIEW")
                        .size(10.8)
                        .strong()
                        .color(accent_emerald()),
                );
                ui.add_space(2.0);
                egui::Frame::new()
                    .fill(bg_elevated())
                    .stroke(Stroke::new(1.0_f32, border_subtle()))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(ellipsis(last_summary.trim(), 360))
                                .size(11.0)
                                .color(text_secondary()),
                        );
                    });
            } else if !ag.last_activity.is_empty() && ag.last_activity != "Ready" {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("Activity: {}", ag.last_activity))
                        .size(11.0)
                        .color(text_secondary()),
                );
            }
        });

    (action, close_clicked)
}

fn render_skills_and_tools_summary(
    ui: &mut Ui,
    ag: &AgentSession,
    dag_node: Option<&DagNode>,
) {
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Skills:").size(11.0).strong().color(text_muted()));
        if let Some(ref ctx) = ag.last_context {
            let total = ctx.strict_skills.len() + ctx.pinned_skills.len() + ctx.on_demand_skills.len();
            if total == 0 {
                ui.label(
                    RichText::new("None (no matching skills for this task)")
                        .size(10.8)
                        .color(text_muted()),
                );
            } else {
                for s in &ctx.strict_skills {
                    theme::pill_badge(ui, &format!("STRICT: {s}"), accent_rose());
                }
                for s in &ctx.pinned_skills {
                    theme::pill_badge(ui, &format!("PIN: {s}"), accent_emerald());
                }
                for s in &ctx.on_demand_skills {
                    theme::pill_badge(ui, s, accent_cyan());
                }
            }
        } else if let Some(node) = dag_node
            && !node.skills.is_empty()
        {
            for s in &node.skills {
                theme::pill_badge(ui, s, accent_cyan());
            }
        } else {
            ui.label(
                RichText::new("Auto-matched when agent starts")
                    .size(10.8)
                    .color(text_muted()),
            );
        }
    });

    if let Some(ref ctx) = ag.last_context
        && !ctx.tool_names.is_empty()
    {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("Tools ({}):", ctx.tool_names.len()))
                    .size(11.0)
                    .strong()
                    .color(text_muted()),
            );
            for t in &ctx.tool_names {
                egui::Frame::new()
                    .fill(bg_elevated())
                    .stroke(Stroke::new(1.0_f32, border_subtle()))
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(egui::Margin::symmetric(5, 1))
                    .show(ui, |ui| {
                        ui.label(RichText::new(t).monospace().size(9.8).color(text_secondary()));
                    });
            }
        });
    }
}
