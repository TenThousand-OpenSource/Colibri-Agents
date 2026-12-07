//! Transparent per-worker Context Inspector panel showing exact delegated instruction,
//! active vs skipped skills, exposed tools, context scope, and collapsible raw system prompt.

use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_violet, bg_canvas,
    bg_code, bg_elevated, border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_agent::{AgentSession, WorkerContextSnapshot};
use egui::{Color32, CornerRadius, Pos2, RichText, Stroke, Ui, Vec2};

/// Formats a compact 1-line summary badge for a worker's active context (e.g. `2 skills · 18 tools`).
pub fn worker_context_badge_text(ctx: &WorkerContextSnapshot) -> String {
    if ctx.fast_casual_mode {
        return "Fast Direct · 0 tools".to_string();
    }
    let active_skills = ctx.strict_skills.len() + ctx.pinned_skills.len() + ctx.on_demand_skills.len();
    format!(
        "{active_skills} skill{} · {} tool{}",
        if active_skills == 1 { "" } else { "s" },
        ctx.tool_names.len(),
        if ctx.tool_names.len() == 1 { "" } else { "s" }
    )
}

/// Renders the full transparent Worker Prompt / Skills / Tools Inspector panel.
/// Used both from clickable Live Progress rows and clickable Timeline assistant cards.
pub fn render_worker_context_inspector(
    ui: &mut Ui,
    agent: &AgentSession,
    ctx: &WorkerContextSnapshot,
    panel_id: egui::Id,
) {
    egui::Frame::new()
        .fill(bg_code())
        .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(108, 114, 255, 95)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // 1. Scope & Context Isolation Summary
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("Worker Context: {}", agent.role))
                        .size(11.5)
                        .strong()
                        .color(accent_cyan()),
                );
                if ctx.isolated_history {
                    theme::pill_badge(ui, "Isolated Subtask", accent_emerald());
                } else {
                    theme::pill_badge(ui, "Direct Scope", accent_indigo());
                }
                if ctx.fast_casual_mode {
                    theme::pill_badge(ui, "Fast Casual Path", accent_amber());
                }
                ui.label(
                    RichText::new(format!(
                        "{} msg{} · ~{} tok",
                        ctx.api_message_count,
                        if ctx.api_message_count == 1 { "" } else { "s" },
                        ctx.est_prompt_tokens
                    ))
                    .size(10.5)
                    .monospace()
                    .color(text_muted()),
                );
            });

            if !ctx.owned_files.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Owned files:").size(10.8).strong().color(text_secondary()));
                    for f in &ctx.owned_files {
                        theme::pill_badge(ui, f, accent_violet());
                    }
                });
            }

            // 2. Exact Instruction / Delegated Subtask passed to this worker
            ui.add_space(6.0);
            ui.label(
                RichText::new("Worker Task Brief (shared across all steps of this agent):")
                    .size(10.8)
                    .strong()
                    .color(text_secondary()),
            );
            ui.add_space(2.0);
            egui::Frame::new()
                .fill(bg_elevated())
                .stroke(Stroke::new(1.0_f32, border_subtle()))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let instr = if ctx.assigned_instruction.trim().is_empty() {
                        "(resumed previous turn)"
                    } else {
                        ctx.assigned_instruction.trim()
                    };
                    egui::ScrollArea::vertical()
                        .id_salt(panel_id.with("instr_scroll"))
                        .max_height(110.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.label(RichText::new(instr).size(11.5).color(text_primary()));
                        });
                });

            // 3. Skills Selected vs Skipped for this Role
            ui.add_space(6.0);
            let total_active = ctx.strict_skills.len() + ctx.pinned_skills.len() + ctx.on_demand_skills.len();
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("Active Skills ({total_active}):"))
                        .size(10.8)
                        .strong()
                        .color(text_secondary()),
                );
                if total_active == 0 {
                    ui.label(RichText::new("None (0 skills injected)").size(10.8).color(text_muted()));
                } else {
                    for s in &ctx.strict_skills {
                        theme::pill_badge(ui, &format!("{s} [strict]"), accent_emerald());
                    }
                    for s in &ctx.pinned_skills {
                        theme::pill_badge(ui, &format!("{s} [pinned]"), accent_indigo());
                    }
                    for s in &ctx.on_demand_skills {
                        theme::pill_badge(ui, s, accent_cyan());
                    }
                }
            });

            if !ctx.excluded_skills.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("Skipped for this role ({}):", ctx.excluded_skills.len()))
                            .size(10.5)
                            .color(text_muted()),
                    );
                    for s in &ctx.excluded_skills {
                        paint_mono_chip(
                            ui,
                            s,
                            text_muted(),
                            Color32::from_rgba_unmultiplied(100, 116, 139, 18),
                            true,
                        );
                    }
                });
            }

            // 4. Exact Tools Exposed in JSON schema
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("Exposed Tools ({}):", ctx.tool_names.len()))
                        .size(10.8)
                        .strong()
                        .color(text_secondary()),
                );
                if ctx.tool_names.is_empty() {
                    ui.label(RichText::new("None (0 tools — direct response)").size(10.5).color(text_muted()));
                } else {
                    for t in &ctx.tool_names {
                        paint_mono_chip(ui, t, text_secondary(), bg_elevated(), false);
                    }
                }
            });

            // 5. Collapsible Exact Raw System Prompt
            if !ctx.system_prompt.is_empty() {
                ui.add_space(6.0);
                let sys_open_id = panel_id.with("raw_sys_open");
                let sys_open = ui.data(|d| d.get_temp::<bool>(sys_open_id).unwrap_or(false));
                let arrow = if sys_open { "v" } else { ">" };
                let sys_hdr = format!(
                    "{arrow} Raw System Prompt ({} chars)",
                    ctx.system_prompt.chars().count()
                );
                if ui
                    .small_button(RichText::new(sys_hdr).size(10.8).color(accent_indigo()))
                    .clicked()
                {
                    ui.data_mut(|d| d.insert_temp(sys_open_id, !sys_open));
                }
                if sys_open {
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(bg_canvas())
                        .stroke(Stroke::new(1.0_f32, border_subtle()))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::vertical()
                                .id_salt(panel_id.with("raw_sys_scroll"))
                                .max_height(180.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&ctx.system_prompt)
                                            .monospace()
                                            .size(10.5)
                                            .color(text_secondary()),
                                    );
                                });
                        });
                }
            }
        });
}

fn paint_mono_chip(ui: &mut Ui, text: &str, fg: Color32, bg: Color32, strikethrough: bool) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), egui::FontId::monospace(10.2), fg);
    let size = Vec2::new(galley.size().x + 10.0, (galley.size().y + 4.0).max(18.0));
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), bg);
    let text_pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    p.galley(text_pos, galley, fg);
    if strikethrough {
        p.line_segment(
            [Pos2::new(rect.min.x + 4.0, rect.center().y), Pos2::new(rect.max.x - 4.0, rect.center().y)],
            Stroke::new(1.0_f32, fg),
        );
    }
}
