//! Live Step Checklist card with animated 4-dot `in_progress` indicator,
//! live elapsed-time focus line (`Finishing ...  1m 36s ›`), and clickable
//! per-worker Prompt / Skills / Tools Context Inspector.

pub use crate::views::worker_inspector::{render_worker_context_inspector, worker_context_badge_text};

use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, bg_canvas,
    border_subtle, text_muted, text_primary, text_secondary,
};
use chrono::Local;
use colibri_ide_agent::{AgentSession, AgentStatus, ChatSession, DagNodeStatus, StepStatus, TaskDag};
use egui::{Color32, CornerRadius, Pos2, RichText, Stroke, Ui, Vec2};

struct ProgressRow {
    agent_id: Option<String>,
    title: String,
    status: StepStatus,
    summary_hint: Option<String>,
    is_last_for_agent: bool,
    started_at: Option<chrono::DateTime<Local>>,
    finished_at: Option<chrono::DateTime<Local>>,
}

/// Renders the live step checklist + pulsing 4-dot indicator + elapsed focus footer
/// either for the whole team (General Chat) or for a single focused agent.
/// Clicking any worker row toggles that worker's exact delegated instruction, scoped skills, and tools.
pub fn render_live_progress_widget(
    ui: &mut Ui,
    chat: &ChatSession,
    focused_agent: Option<&AgentSession>,
) {
    let (rows, focus_text, started_at, any_active) = match focused_agent {
        Some(agent) => collect_single_agent_progress(agent),
        None => collect_general_team_progress(chat),
    };

    let active_dag = chat
        .workflow
        .active_dag
        .as_ref()
        .filter(|d| d.nodes.len() > 1);

    if rows.is_empty() && focus_text.is_empty() && active_dag.is_none() {
        return;
    }

    if let Some(dag) = active_dag {
        render_dag_pipeline_strip(ui, dag);
        if !rows.is_empty() {
            ui.add_space(4.0);
        }
    }

    if !rows.is_empty() {
        egui::Frame::new()
            .fill(bg_canvas())
            .stroke(Stroke::new(1.0_f32, border_subtle()))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (idx, row) in rows.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(4.0);
                    }
                    let agent = row
                        .agent_id
                        .as_deref()
                        .and_then(|aid| chat.agents.iter().find(|a| a.id == aid));
                    let can_inspect = agent.is_some_and(|a| a.last_context.is_some());
                    // Key open state per worker (`agent_id`) so clicking any step of that worker
                    // toggles ONE clean inspector panel instead of duplicating per step!
                    let open_id = egui::Id::new(("worker_ctx_progress_open", &chat.id, row.agent_id.as_deref().unwrap_or("")));
                    let is_open = can_inspect && ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));

                    let row_fill = if is_open && row.summary_hint.is_some() {
                        Color32::from_rgba_unmultiplied(accent_indigo().r(), accent_indigo().g(), accent_indigo().b(), 20)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let row_resp = egui::Frame::new()
                        .fill(row_fill)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(4, 3))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                draw_step_icon(ui, row.status);
                                ui.add_space(6.0);
                                match row.status {
                                    StepStatus::InProgress => {
                                        ui.label(RichText::new(&row.title).size(12.8).strong().color(text_primary()));
                                    }
                                    StepStatus::Done => {
                                        ui.label(RichText::new(&row.title).size(12.3).color(text_secondary()));
                                    }
                                    StepStatus::Pending => {
                                        ui.label(RichText::new(&row.title).size(12.3).color(text_muted()));
                                    }
                                    StepStatus::Failed => {
                                        ui.label(RichText::new(&row.title).size(12.3).color(accent_rose()));
                                    }
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if can_inspect && let Some(ref hint) = row.summary_hint {
                                        let arrow = if is_open { "v" } else { ">" };
                                        ui.label(
                                            RichText::new(format!("{hint}  {arrow}"))
                                                .size(10.8)
                                                .color(if is_open { accent_cyan() } else { text_muted() }),
                                        );
                                    }
                                    if let Some(t0) = row.started_at {
                                        let is_live = row.status == StepStatus::InProgress && row.finished_at.is_none();
                                        let end = row.finished_at.unwrap_or_else(Local::now);
                                        let secs = (end - t0).num_seconds().max(0);
                                        let timer_col = if is_live {
                                            accent_amber()
                                        } else if row.status == StepStatus::Failed {
                                            accent_rose()
                                        } else {
                                            text_muted()
                                        };
                                        ui.label(
                                            RichText::new(format_elapsed_hms(secs))
                                                .monospace()
                                                .size(10.8)
                                                .color(timer_col),
                                        );
                                        if is_live {
                                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                                        }
                                    }
                                });
                            });
                        })
                        .response;

                    if can_inspect {
                        let click_resp = ui
                            .interact(row_resp.rect, open_id.with(("click", idx)), egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Click to inspect this worker's exact instruction, scoped skills, and tools");
                        if click_resp.hovered() && !is_open {
                            ui.painter().rect_stroke(
                                row_resp.rect,
                                CornerRadius::same(6),
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(108, 114, 255, 80)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if click_resp.clicked() {
                            ui.data_mut(|d| d.insert_temp(open_id, !is_open));
                        }
                    }

                    if is_open && row.is_last_for_agent && let Some(ag) = agent && let Some(ref ctx) = ag.last_context {
                        ui.add_space(4.0);
                        render_worker_context_inspector(ui, ag, ctx, open_id.with("panel"));
                        ui.add_space(4.0);
                    }
                }
            });
    }

    if !focus_text.is_empty() {
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(RichText::new(&focus_text).size(12.0).color(text_muted()));
            if any_active
                && let Some(t0) = started_at
            {
                let secs = (Local::now() - t0).num_seconds().max(0);
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("{}  >", format_elapsed_hms(secs)))
                        .monospace()
                        .size(11.5)
                        .color(text_muted()),
                );
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            }
        });
    }
}

fn push_agent_progress_rows(rows: &mut Vec<ProgressRow>, agent: &AgentSession, prefix_role: bool) {
    let executing = agent.status.is_executing();
    let queued = agent.status == AgentStatus::Queued;
    let hint = agent.last_context.as_ref().map(worker_context_badge_text);

    if !agent.steps.is_empty() {
        let total = agent.steps.len();
        for (i, s) in agent.steps.iter().enumerate() {
            let title = if prefix_role {
                format!("[{}] {}", agent.role, s.title)
            } else {
                s.title.clone()
            };
            let row_status = if queued && s.status == StepStatus::InProgress {
                StepStatus::Pending
            } else {
                s.status
            };
            let started_at = if row_status == StepStatus::InProgress && !executing {
                None
            } else {
                s.started_at.or_else(|| {
                    (row_status != StepStatus::Pending)
                        .then_some(agent.run_started_at)
                        .flatten()
                })
            };
            rows.push(ProgressRow {
                agent_id: Some(agent.id.clone()),
                title,
                status: row_status,
                summary_hint: if i == 0 { hint.clone() } else { None },
                is_last_for_agent: i + 1 == total,
                started_at,
                finished_at: s.finished_at.or_else(|| {
                    matches!(row_status, StepStatus::Done | StepStatus::Failed)
                        .then_some(agent.run_finished_at)
                        .flatten()
                }),
            });
        }
    } else if executing || queued || agent.step_count > 0 || agent.status == AgentStatus::Error {
        let status = match agent.status {
            AgentStatus::Done => StepStatus::Done,
            AgentStatus::Error => StepStatus::Failed,
            s if s.is_executing() => StepStatus::InProgress,
            _ => StepStatus::Pending,
        };
        let detail = if !agent.last_activity.is_empty() && agent.last_activity != "Ready" {
            agent.last_activity.clone()
        } else {
            agent.status.label().to_string()
        };
        let title = if prefix_role {
            format!("[{}] {detail}", agent.role)
        } else {
            detail
        };
        rows.push(ProgressRow {
            agent_id: Some(agent.id.clone()),
            title,
            status,
            summary_hint: hint,
            is_last_for_agent: true,
            started_at: if queued { None } else { agent.run_started_at },
            finished_at: if executing || queued { None } else { agent.run_finished_at },
        });
    }
}

fn collect_single_agent_progress(
    agent: &AgentSession,
) -> (Vec<ProgressRow>, String, Option<chrono::DateTime<Local>>, bool) {
    let executing = agent.status.is_executing();
    let queued = agent.status == AgentStatus::Queued;
    let mut rows = Vec::new();
    push_agent_progress_rows(&mut rows, agent, false);
    let focus = if executing {
        if !agent.current_focus.is_empty() {
            agent.current_focus.clone()
        } else {
            agent.last_activity.clone()
        }
    } else if queued {
        agent.last_activity.clone()
    } else {
        String::new()
    };
    (rows, focus, if executing { agent.run_started_at } else { None }, executing)
}

fn collect_general_team_progress(
    chat: &ChatSession,
) -> (Vec<ProgressRow>, String, Option<chrono::DateTime<Local>>, bool) {
    let mut rows = Vec::new();
    let mut latest_focus = String::new();
    let mut earliest_start: Option<chrono::DateTime<Local>> = None;
    let mut any_executing = false;
    let multi = chat.agents.len() > 1;

    for a in &chat.agents {
        if a.status.is_executing() {
            any_executing = true;
            if let Some(st) = a.run_started_at {
                earliest_start = Some(match earliest_start {
                    Some(prev) => prev.min(st),
                    None => st,
                });
            }
            if !a.current_focus.is_empty() {
                latest_focus = format!("[{}] {}", a.role, a.current_focus);
            } else if !a.last_activity.is_empty() && a.last_activity != "Ready" {
                latest_focus = format!("[{}] {}", a.role, a.last_activity);
            }
        }
        push_agent_progress_rows(&mut rows, a, multi);
    }

    (rows, latest_focus, earliest_start, any_executing)
}

/// Paints crisp vector icons for the live step checklist:
/// - `Done`: subtle circle with crisp checkmark
/// - `InProgress`: animated pulsing 2×2 four-dot grid (`::`)
/// - `Pending`: hollow dim circle
/// - `Failed`: rose circle with cross
fn draw_step_icon(ui: &mut Ui, status: StepStatus) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
    let p = ui.painter();
    let c = rect.center();

    match status {
        StepStatus::Done => {
            let stroke = Stroke::new(1.25_f32, text_secondary());
            p.circle_stroke(c, 6.2, stroke);
            p.line_segment([Pos2::new(c.x - 2.8, c.y + 0.2), Pos2::new(c.x - 0.6, c.y + 2.4)], stroke);
            p.line_segment([Pos2::new(c.x - 0.6, c.y + 2.4), Pos2::new(c.x + 3.2, c.y - 2.2)], stroke);
        }
        StepStatus::InProgress => {
            let t = ui.ctx().input(|i| i.time);
            let offsets = [(-2.6_f32, -2.6_f32), (2.6, -2.6), (2.6, 2.6), (-2.6, 2.6)];
            for (i, (dx, dy)) in offsets.iter().enumerate() {
                let phase = ((t * 4.2 - (i as f64) * 1.1).sin() * 0.5 + 0.5) as f32;
                let alpha = (95.0 + phase * 160.0) as u8;
                let r = 1.65 + phase * 0.55;
                let dot_base = if theme::is_dark() {
                    Color32::from_rgb(226, 232, 240)
                } else {
                    accent_indigo()
                };
                p.circle_filled(
                    Pos2::new(c.x + dx, c.y + dy),
                    r,
                    Color32::from_rgba_unmultiplied(dot_base.r(), dot_base.g(), dot_base.b(), alpha),
                );
            }
            ui.ctx().request_repaint();
        }
        StepStatus::Pending => {
            p.circle_stroke(c, 5.8, Stroke::new(1.1_f32, text_muted()));
        }
        StepStatus::Failed => {
            let stroke = Stroke::new(1.4_f32, accent_rose());
            p.circle_stroke(c, 6.2, stroke);
            p.line_segment([Pos2::new(c.x - 2.5, c.y - 2.5), Pos2::new(c.x + 2.5, c.y + 2.5)], stroke);
            p.line_segment([Pos2::new(c.x + 2.5, c.y - 2.5), Pos2::new(c.x - 2.5, c.y + 2.5)], stroke);
        }
    }
}

/// Renders a compact horizontal Task DAG pipeline strip (`✓ t1 Brand → ● t2 UI/UX → ○ t3 Copy`)
/// so the user can see exact dependency ordering and live GraphState progress at a glance.
fn render_dag_pipeline_strip(ui: &mut Ui, dag: &TaskDag) {
    egui::Frame::new()
        .fill(bg_canvas())
        .stroke(Stroke::new(1.0_f32, border_subtle()))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("TASK DAG")
                        .size(10.0)
                        .strong()
                        .color(accent_indigo()),
                );
                for (i, n) in dag.nodes.iter().enumerate() {
                    if i > 0 {
                        ui.label(RichText::new("→").size(11.0).color(text_muted()));
                    }
                    let (icon, col) = match n.status {
                        DagNodeStatus::Done => ("✓", accent_emerald()),
                        DagNodeStatus::Running => ("●", accent_cyan()),
                        DagNodeStatus::Failed => ("×", accent_rose()),
                        DagNodeStatus::Skipped => ("–", text_muted()),
                        DagNodeStatus::Pending => ("○", accent_amber()),
                        DagNodeStatus::Waiting => ("⏳", text_muted()),
                    };
                    let wait_hint = if matches!(n.status, DagNodeStatus::Waiting) && !n.depends_on.is_empty() {
                        format!(" (waits {})", n.depends_on.join("+"))
                    } else {
                        String::new()
                    };
                    let label = format!("{icon} {} {}{wait_hint}", n.id, n.role);
                    theme::pill_badge(ui, &label, col);
                }
            });
        });
}

/// Formats elapsed whole seconds cleanly across seconds, minutes, and hours
/// (`12s`, `3m 08s`, `1h 04m 12s`).
pub fn format_elapsed_hms(total_secs: i64) -> String {
    let s = total_secs.max(0);
    let hours = s / 3600;
    let mins = (s % 3600) / 60;
    let secs = s % 60;
    if hours > 0 {
        format!("{hours}h {mins:02}m {secs:02}s")
    } else if mins > 0 {
        format!("{mins}m {secs:02}s")
    } else {
        format!("{secs}s")
    }
}

/// Formats a completed task duration in seconds (`4.2s`, `2m 15s`, `1h 04m 12s`).
pub fn format_duration_secs(secs: f32) -> String {
    let clamped = secs.max(0.0);
    if clamped < 60.0 {
        format!("{clamped:.1}s")
    } else {
        format_elapsed_hms(clamped.round() as i64)
    }
}
