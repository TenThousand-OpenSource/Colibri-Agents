mod timeline;
mod tool_cards;

use crate::views::composer::render_composer;
use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    bg_canvas, border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_agent::{
    AgentFleet, AgentSession, AgentStatus, ExecutionPolicy, GraphStage, PromptAttachment,
    SpawnStrategy, TimelineItem,
};
use timeline::render_timeline_item;
use colibri_ide_core::{ColibriModel, LlmProvider, ThinkingMode};
use colibri_ide_runtime::skills::Skill;
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};
use std::path::{Path, PathBuf};

pub enum ChatAction {
    SendPrompt,
    EnqueuePrompt,
    PickAttachments,
    AnswerQuestion { question_id: String, answer: String },
    EditLastUserMessage(String),
    FocusGeneralChat,
    FocusAgent(String),
    ResumeAgent(String),
    RunQueuedTaskNow(String),
    RemoveQueuedTask(String),
    StopAgent(String),
    ClearAgent(String),
    SelectModel(ColibriModel),
    RefreshModels,
    SetThinking(ThinkingMode),
    SetPolicy(ExecutionPolicy),
    OpenFileInInspector(PathBuf),
    OpenUrlInBrowser(String),
    CaptureScreenNow,
    ToggleChatSkill(String),
    SetAllChatSkills(bool),
    ResetChatSkills,
    OpenSkillsTab,
    CompactContext(String),
    TogglePlanMode,
    ApprovePlan,
    StartRenameChat,
}

#[allow(clippy::too_many_arguments)]
pub fn render_chat_stage(
    ui: &mut Ui,
    chat_id: &str,
    chat_title: &str,
    session: &AgentSession,
    fleet: &AgentFleet,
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
    colibri_online: bool,
    server_context_tokens: Option<u64>,
    server_live_prompt_tokens: Option<u64>,
    model_switch_error: Option<&str>,
) -> Option<ChatAction> {
    let chat_snap = fleet.get_chat(chat_id);
    let (effective_ctx_used, total_in, total_out) = chat_snap
        .as_ref()
        .map(colibri_ide_agent::ChatSession::effective_context_usage)
        .unwrap_or_else(|| {
            (
                session.live_context_tokens(),
                session.total_prompt_tokens,
                session.total_completion_tokens,
            )
        });
    let live_ctx_used = effective_ctx_used.or(server_live_prompt_tokens).filter(|&u| u > 0);
    let mut action = render_agent_header(
        ui,
        chat_id,
        chat_title,
        session,
        fleet,
        skills,
        server_context_tokens,
        live_ctx_used,
        total_in,
        total_out,
    );
    ui.add_space(6.0);

    let is_general = chat_snap.as_ref().is_none_or(colibri_ide_agent::ChatSession::is_general_view);
    let focused_role = (!is_general).then_some(session.role.as_str());
    let chat_busy = chat_snap.as_ref().is_some_and(|c| c.active_agent_count() > 0);
    let task_queue = chat_snap.as_ref().map(|c| c.task_queue.clone()).unwrap_or_default();

    // Use exact last-frame measured height of `(task_queue + composer)` clamped to a sane ceiling
    // so Row 3, attachments, wrapped toolbars, and task queues NEVER clip under the bottom HUD bar
    // and can never starve the timeline!
    let avail_h = ui.available_height();
    let max_footer_h = (avail_h * 0.45).max(185.0);
    let footer_h_id = egui::Id::new(("chat_footer_h", chat_id));
    let est_fallback_h = 152.0
        + if task_queue.is_empty() { 0.0 } else { 42.0 + (task_queue.len().min(3) as f32) * 28.0 }
        + if prompt_attachments.is_empty() { 0.0 } else { 30.0 };
    let measured_footer_h = ui
        .data(|d| d.get_temp::<f32>(footer_h_id))
        .unwrap_or(est_fallback_h)
        .clamp(120.0, max_footer_h);

    let timeline_h = (avail_h - measured_footer_h - 6.0).max(110.0);
    egui::ScrollArea::vertical()
        .id_salt(("timeline", chat_id, if is_general { "general" } else { session.id.as_str() }))
        .max_height(timeline_h)
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if is_general && let Some(ref ch) = chat_snap && ch.agents.len() > 1 {
                // General Chat unified chronological stream across all agents in this chat
                // (hides internal delegated subtasks so they NEVER show up as fake `YOU` bubbles!)
                let mut entries: Vec<(&AgentSession, usize, &TimelineItem, chrono::DateTime<chrono::Local>)> = Vec::new();
                for ag in &ch.agents {
                    for (idx, it) in ag.timeline.iter().enumerate() {
                        if matches!(it, TimelineItem::User { delegated_by: Some(_), .. }) {
                            continue;
                        }
                        let ts = match it {
                            TimelineItem::User { timestamp, .. }
                            | TimelineItem::Assistant { timestamp, .. }
                            | TimelineItem::Notice { timestamp, .. } => *timestamp,
                            TimelineItem::Question(q) => q.timestamp,
                            TimelineItem::TeamMessage(tm) => tm.timestamp,
                        };
                        entries.push((ag, idx, it, ts));
                    }
                }
                entries.sort_by_key(|e| e.3);
                if entries.is_empty() {
                    render_welcome(ui, selected_model_id, colibri_online);
                } else {
                    let last_user_pos = entries
                        .iter()
                        .rposition(|(_, _, it, _)| matches!(it, TimelineItem::User { delegated_by: None, .. }));
                    for (pos, (ag, idx, it, _)) in entries.iter().enumerate() {
                        if let Some(a) = render_timeline_item(ui, chat_id, ag, fleet, *idx, last_user_pos == Some(pos), it) {
                            action = Some(a);
                        }
                    }
                }
            } else if session.timeline.is_empty() {
                render_welcome(ui, selected_model_id, colibri_online);
            } else {
                let last_user_idx = session
                    .timeline
                    .iter()
                    .rposition(|it| matches!(it, TimelineItem::User { delegated_by: None, .. }));
                for (idx, item) in session.timeline.iter().enumerate() {
                    let is_last_user = last_user_idx == Some(idx);
                    if let Some(a) = render_timeline_item(ui, chat_id, session, fleet, idx, is_last_user, item) {
                        action = Some(a);
                    }
                }
            }

            // Live Step Checklist card + pulsing 4-dot Focus Activity timer
            if let Some(ref ch) = chat_snap {
                ui.add_space(4.0);
                crate::views::progress::render_live_progress_widget(
                    ui,
                    ch,
                    if is_general { None } else { Some(session) },
                );
            }
        });

    let local_agent_cap = fleet.local_resource_cap(provider);
    if let Some((cap, _)) = &local_agent_cap {
        if *max_auto_agents > *cap {
            *max_auto_agents = *cap;
        }
        if *fixed_agent_count > *cap {
            *fixed_agent_count = *cap;
        }
    }
    let footer_resp = ui.vertical(|ui| {
        if !task_queue.is_empty() {
            ui.add_space(4.0);
            if let Some(qa) = render_task_queue_strip(ui, &task_queue) {
                action = Some(qa);
            }
        }

        ui.add_space(5.0);
        if let Some(comp_action) = render_composer(
            ui,
            chat_id,
            chat_title,
            session,
            provider,
            models,
            skills,
            selected_model_id,
            switching_model,
            prompt_draft,
            prompt_attachments,
            workspace,
            workspace_files,
            spawn_strategy,
            fixed_agent_count,
            max_auto_agents,
            attach_screen,
            web_research,
            last_reasoning_mode,
            has_screen_frame,
            chat_busy,
            focused_role,
            server_context_tokens,
            live_ctx_used,
            local_agent_cap.as_ref().map(|(c, r)| (*c, r.as_str())),
            model_switch_error,
        ) {
            action = Some(comp_action);
        }
    });
    let actual_footer_h = footer_resp.response.rect.height().clamp(120.0, max_footer_h);
    if (actual_footer_h - measured_footer_h).abs() > 1.5 {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(footer_h_id, actual_footer_h));

    action
}

#[allow(clippy::too_many_arguments)]
fn render_agent_header(
    ui: &mut Ui,
    chat_id: &str,
    chat_title: &str,
    session: &AgentSession,
    fleet: &AgentFleet,
    skills: &[Skill],
    server_context_tokens: Option<u64>,
    live_ctx_used: Option<u64>,
    total_prompt_tokens: u64,
    total_completion_tokens: u64,
) -> Option<ChatAction> {
    let mut action = None;
    let chat_snap = fleet.get_chat(chat_id);
    let plan_mode = chat_snap.as_ref().is_some_and(|c| c.workflow.plan_mode);
    let awaiting_plan = chat_snap
        .as_ref()
        .is_some_and(|c| c.workflow.stage == GraphStage::AwaitingPlanApproval);

    theme::card_frame().show(ui, |ui| {
        // Row 1: Chat title (renameable) + Agent role + live status badges (wraps cleanly, zero overlap)
        ui.horizontal_wrapped(|ui| {
            let dc = status_color(session.status);
            theme::status_dot(ui, dc, session.status.is_active());
            ui.label(RichText::new(chat_title).size(13.0).strong().color(text_primary()));
            if ui.small_button("✏").on_hover_text("Rename this chat").clicked() {
                action = Some(ChatAction::StartRenameChat);
            }
            ui.label(RichText::new("/").size(13.0).color(text_muted()));
            let is_general = chat_snap.as_ref().is_none_or(colibri_ide_agent::ChatSession::is_general_view);
            if is_general {
                let sp_cnt = chat_snap.as_ref().map(|c| c.specialist_count()).unwrap_or(0);
                if sp_cnt == 0 {
                    theme::pill_badge(ui, "Direct Chat", accent_cyan());
                } else {
                    theme::pill_badge(ui, &format!("General Chat ({sp_cnt} agents)"), accent_indigo());
                }
            } else {
                ui.label(RichText::new(format!("🎯 {}", session.role)).size(14.0).strong().color(accent_cyan()));
                if ui.small_button("< All Agents").on_hover_text("Return to General Chat (team view)").clicked() {
                    action = Some(ChatAction::FocusGeneralChat);
                }
            }
            theme::pill_badge(ui, session.status.label(), dc);
            theme::pill_badge(ui, &format!("Thinking: {}", session.thinking_mode.label()), thinking_color(session.thinking_mode));
            if session.step_count > 0 {
                theme::pill_badge(ui, &format!("Step {}", session.step_count), accent_cyan());
            }
            if session.last_tps > 0.0 {
                theme::pill_badge(ui, &format!("{:.1} tok/s", session.last_tps), accent_emerald());
            }
        });

        // Row 2: Per-Chat Skills Popover + Plan Mode + Context Budget + Compact + Stop/Clear
        ui.add_space(5.0);
        ui.horizontal_wrapped(|ui| {
            // Instant searchable per-chat skill dropdown directly inside the chat header!
            if let Some(sk_act) = crate::views::composer::render_chat_skills_dropdown(
                ui,
                egui::Id::new(("hdr_chat_skills_dd", chat_id)),
                chat_title,
                skills,
                None,
                egui::AboveOrBelow::Below,
            ) {
                action = Some(sk_act);
            }

            // Plan Mode toggle + Approve Plan button
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(if plan_mode { "📋 Plan Mode: ON" } else { "📋 Plan Mode" })
                            .size(11.0)
                            .color(if plan_mode { Color32::WHITE } else { text_secondary() }),
                    )
                    .fill(if plan_mode { accent_violet() } else { crate::views::theme::bg_elevated() }),
                )
                .on_hover_text("Read-only research & implementation plan before editing files")
                .clicked()
            {
                action = Some(ChatAction::TogglePlanMode);
            }
            if awaiting_plan
                && ui
                    .add(egui::Button::new(RichText::new("✅ Approve & Execute Plan").size(11.0).color(Color32::WHITE)).fill(accent_emerald()))
                    .clicked()
            {
                action = Some(ChatAction::ApprovePlan);
            }

            // Live context usage updated on every user message, assistant reply, tool output & compaction
            if let (Some(used_tok), Some(limit_tok)) = (live_ctx_used, server_context_tokens.filter(|&c| c > 0)) {
                let pct = (used_tok as f32 / limit_tok as f32) * 100.0;
                let ctx_color = if pct > 80.0 { accent_rose() } else if pct > 55.0 { accent_amber() } else { text_muted() };
                ui.label(
                    RichText::new(format!(
                        "ctx {:.1}k/{:.1}k tok (in:{} out:{})",
                        used_tok as f32 / 1000.0,
                        limit_tok as f32 / 1000.0,
                        total_prompt_tokens,
                        total_completion_tokens
                    ))
                    .size(10.5)
                    .monospace()
                    .color(ctx_color),
                );
            } else if total_prompt_tokens > 0 || total_completion_tokens > 0 {
                ui.label(
                    RichText::new(format!("in:{total_prompt_tokens} out:{total_completion_tokens}"))
                        .size(10.5)
                        .monospace()
                        .color(text_muted()),
                );
            }
            if session.api_messages.len() > 6 && ui.small_button("Compact").on_hover_text("Summarize older turns to free context window").clicked() {
                action = Some(ChatAction::CompactContext(session.id.clone()));
            }

            if session.status.is_active() {
                if ui.add(egui::Button::new(RichText::new("⏹ Stop").size(11.0).color(Color32::WHITE)).fill(accent_rose())).clicked() {
                    action = Some(ChatAction::StopAgent(session.id.clone()));
                }
            } else {
                if session.can_resume()
                    && ui
                        .add(
                            egui::Button::new(RichText::new("▶ Resume").size(11.0).strong().color(Color32::WHITE))
                                .fill(accent_emerald()),
                        )
                        .on_hover_text("Continue from the exact step where this agent stopped")
                        .clicked()
                {
                    action = Some(ChatAction::ResumeAgent(session.id.clone()));
                }
                if ui.small_button("Clear").clicked() {
                    action = Some(ChatAction::ClearAgent(session.id.clone()));
                }
            }
        });
        if !session.last_activity.is_empty() && session.last_activity != "Ready" {
            ui.add_space(3.0);
            let col = if session.last_error.is_some() {
                accent_rose()
            } else if session.status == AgentStatus::Queued {
                accent_amber()
            } else {
                text_muted()
            };
            ui.label(RichText::new(&session.last_activity).size(10.5).color(col));
        }
    });
    action
}

fn render_task_queue_strip(ui: &mut Ui, queue: &[colibri_ide_agent::QueuedTask]) -> Option<ChatAction> {
    let mut action = None;
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 18))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(245, 158, 11, 90)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Task Queue ({}) — auto-runs when active agents finish (click ↑ Send Now to launch immediately)",
                        queue.len()
                    ))
                    .size(11.0)
                    .strong()
                    .color(accent_amber()),
                );
            });
            ui.add_space(3.0);
            for (idx, task) in queue.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("#{}", idx + 1)).monospace().size(11.0).color(accent_amber()));
                    ui.label(
                        RichText::new(colibri_ide_core::truncate_str(&task.prompt, 72))
                            .size(11.5)
                            .color(text_primary()),
                    );
                    if !task.attachments.is_empty() {
                        theme::pill_badge(
                            ui,
                            &format!("{} file(s)", task.attachments.len()),
                            accent_cyan(),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(RichText::new("×").color(accent_rose())).on_hover_text("Remove from queue").clicked() {
                            action = Some(ChatAction::RemoveQueuedTask(task.id.clone()));
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("↑ Send Now").size(10.5).strong().color(Color32::WHITE))
                                    .fill(accent_indigo())
                                    .corner_radius(CornerRadius::same(6)),
                            )
                            .on_hover_text("Launch this queued task immediately")
                            .clicked()
                        {
                            action = Some(ChatAction::RunQueuedTaskNow(task.id.clone()));
                        }
                    });
                });
            }
        });
    action
}


fn render_welcome(ui: &mut Ui, model_id: &str, online: bool) {
    ui.add_space(28.0);
    ui.vertical_centered(|ui| {
        egui::Frame::new()
            .fill(bg_canvas())
            .stroke(Stroke::new(1.0_f32, border_subtle()))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(egui::Margin::same(22))
            .show(ui, |ui| {
                ui.label(RichText::new("COLIBRI AGENTS").size(20.0).strong().color(accent_indigo()));
                ui.add_space(4.0);
                ui.label(RichText::new("On-Demand Cross-Functional AI Company (Product · Design · Engineering · QA/DevOps · Marketing)").size(13.0).color(text_secondary()));
                ui.add_space(12.0);
                let msg = if online {
                    format!("Connected to Colibri · Active Model: {model_id}")
                } else {
                    "Colibri offline — pick any local model below to launch it automatically".to_string()
                };
                theme::pill_badge(ui, &msg, if online { accent_emerald() } else { accent_amber() });
                ui.add_space(14.0);
                ui.label(
                    RichText::new(
                        "• Live SSE streaming with Thinking levels (Off / Low / Medium / High / XHigh)\n\
                         • Integrated non-blocking Terminal & Debugger + Built-in Testing Browser\n\
                         • Claude-compatible Skills (`/skill-name` & `SKILL.md`) + Auto-Scale Agent Swarm",
                    )
                    .size(12.2)
                    .color(text_muted()),
                );
            });
    });
}

pub fn status_color(status: AgentStatus) -> Color32 {
    match status {
        AgentStatus::Idle | AgentStatus::Stopped => text_muted(),
        AgentStatus::Queued => accent_amber(),
        AgentStatus::Planning => accent_violet(),
        AgentStatus::Thinking | AgentStatus::AwaitingApproval => accent_amber(),
        AgentStatus::Streaming => accent_cyan(),
        AgentStatus::RunningTool => accent_indigo(),
        AgentStatus::Done => accent_emerald(),
        AgentStatus::Error => accent_rose(),
    }
}

pub fn thinking_color(mode: ThinkingMode) -> Color32 {
    match mode {
        ThinkingMode::Off => text_muted(),
        ThinkingMode::Low => accent_emerald(),
        ThinkingMode::Medium => accent_cyan(),
        ThinkingMode::High => accent_indigo(),
        ThinkingMode::XHigh => accent_amber(),
    }
}
