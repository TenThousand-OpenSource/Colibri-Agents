use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_violet, bg_card,
    bg_elevated, border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_runtime::skills::{Skill, SkillScope};
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};

pub enum SkillsAction {
    Reload,
    ToggleEnabled(String),
    TogglePinned(String),
    ToggleStrict(String),
    ResetChatOverrides,
    InvokeSlash(String),
    SaveNewSkill {
        name: String,
        description: String,
        allowed_tools: String,
        body: String,
        global: bool,
        pinned: bool,
        strict: bool,
    },
}

#[derive(Default)]
pub struct SkillEditorDraft {
    pub creating: bool,
    pub name: String,
    pub description: String,
    pub allowed_tools: String,
    pub body: String,
    pub global: bool,
    pub pinned: bool,
    pub strict: bool,
    pub status_msg: String,
}

#[allow(clippy::too_many_arguments)]
pub fn render_skills_view(
    ui: &mut Ui,
    skills: &[Skill],
    overridden_names: &std::collections::HashSet<String>,
    active_chat_title: &str,
    edit_per_chat: &mut bool,
    selected_name: &mut String,
    filter: &mut String,
    draft: &mut SkillEditorDraft,
) -> Option<SkillsAction> {
    let mut action = None;

    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("✨ CLAUDE-COMPATIBLE SKILLS (SKILL.md)").size(14.0).strong().color(accent_violet()));
            let en = skills.iter().filter(|s| s.enabled).count();
            let strict_cnt = skills.iter().filter(|s| s.enabled && s.strict).count();
            let pin = skills.iter().filter(|s| s.pinned && s.enabled).count();
            theme::pill_badge(ui, &format!("{en}/{} enabled · {pin} pinned", skills.len()), accent_cyan());
            if strict_cnt > 0 {
                theme::pill_badge(ui, &format!("🔒 {strict_cnt} Strict Guardrails"), accent_emerald());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new(if draft.creating { "Cancel" } else { "+ Create Skill" }).color(Color32::WHITE)).fill(accent_indigo())).clicked() {
                    draft.creating = !draft.creating;
                    if draft.creating && draft.body.is_empty() {
                        draft.body = "# Instructions\n\n1. Step one...\n2. Step two...\n".to_string();
                    }
                }
                if ui.button("↻ Reload").clicked() {
                    action = Some(SkillsAction::Reload);
                }
            });
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Edit Target:").size(11.5).strong().color(text_primary()));
            if ui.add(egui::Button::new(RichText::new(format!("💬 Active Chat ({active_chat_title})")).size(11.5).color(if *edit_per_chat { Color32::WHITE } else { text_secondary() })).fill(if *edit_per_chat { accent_emerald() } else { bg_elevated() })).clicked() {
                *edit_per_chat = true;
            }
            if ui.add(egui::Button::new(RichText::new("🌐 Global Defaults").size(11.5).color(if !*edit_per_chat { Color32::WHITE } else { text_secondary() })).fill(if !*edit_per_chat { accent_indigo() } else { bg_elevated() })).clicked() {
                *edit_per_chat = false;
            }
            if *edit_per_chat && !overridden_names.is_empty() {
                theme::pill_badge(ui, &format!("{} override(s) in this chat", overridden_names.len()), accent_amber());
                if ui.small_button("Reset Chat to Global").clicked() {
                    action = Some(SkillsAction::ResetChatOverrides);
                }
            }
        });
        ui.add_space(4.0);
        let hint = if *edit_per_chat {
            format!("Checkboxes below toggle skills ONLY for chat `{active_chat_title}` (you can also toggle them from `✨ Skills` in the chat header).")
        } else {
            "Checkboxes below update GLOBAL defaults for all chats without custom overrides.".to_string()
        };
        ui.label(RichText::new(hint).size(11.0).color(if *edit_per_chat { accent_emerald() } else { text_muted() }));
    });

    if !draft.status_msg.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(&draft.status_msg).size(11.5).color(accent_emerald()));
    }

    ui.add_space(8.0);
    if draft.creating {
        egui::Frame::new()
            .fill(bg_card())
            .stroke(Stroke::new(1.0_f32, accent_indigo()))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.label(RichText::new("Create New Claude SKILL.md").strong().size(13.5).color(accent_cyan()));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Name:");
                    ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(170.0).hint_text("rust-audit"));
                    ui.label("Description:");
                    ui.add(egui::TextEdit::singleline(&mut draft.description).desired_width(ui.available_width().max(180.0)));
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Allowed Tools:");
                    ui.add(egui::TextEdit::singleline(&mut draft.allowed_tools).desired_width(220.0).hint_text("read_file, edit_file, run_command"));
                    ui.checkbox(&mut draft.pinned, "Pinned");
                    ui.checkbox(&mut draft.strict, "🔒 Strict (Always Enforce)");
                    ui.checkbox(&mut draft.global, "Global (~/.claude/skills)");
                });
                ui.add_space(6.0);
                ui.add(egui::TextEdit::multiline(&mut draft.body).desired_rows(6).desired_width(f32::INFINITY).code_editor());
                ui.add_space(6.0);
                if ui.add(egui::Button::new(RichText::new("💾 Save SKILL.md").color(Color32::WHITE)).fill(accent_emerald())).clicked() {
                    action = Some(SkillsAction::SaveNewSkill {
                        name: draft.name.clone(),
                        description: draft.description.clone(),
                        allowed_tools: draft.allowed_tools.clone(),
                        body: draft.body.clone(),
                        global: draft.global,
                        pinned: draft.pinned,
                        strict: draft.strict,
                    });
                }
            });
        ui.add_space(8.0);
    }

    let avail_h = ui.available_height().max(260.0);
    ui.columns(2, |cols| {
        cols[0].group(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Installed Skills").strong().color(text_primary()));
                ui.add(egui::TextEdit::singleline(filter).desired_width(ui.available_width()).hint_text("Filter..."));
            });
            ui.separator();
            let q = filter.trim().to_lowercase();
            egui::ScrollArea::vertical()
                .id_salt("sk_list")
                .auto_shrink([false, false])
                .max_height(avail_h - 40.0)
                .show(ui, |ui| {
                for s in skills.iter().filter(|s| q.is_empty() || s.name.to_lowercase().contains(&q) || s.description.to_lowercase().contains(&q)) {
                    let sel = *selected_name == s.name;
                    egui::Frame::new()
                        .fill(if sel { Color32::from_rgba_unmultiplied(108, 114, 255, 36) } else { bg_card() })
                        .stroke(Stroke::new(1.0_f32, if sel { accent_indigo() } else { border_subtle() }))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            // Row 1: checkbox + skill command name + status badges (wraps cleanly, zero overlap)
                            ui.horizontal_wrapped(|ui| {
                                let mut enabled_box = s.enabled;
                                if ui.checkbox(&mut enabled_box, "").on_hover_text(if *edit_per_chat { "Enable/disable in this chat" } else { "Enable/disable globally" }).changed() {
                                    action = Some(SkillsAction::ToggleEnabled(s.name.clone()));
                                }
                                if ui.add(egui::Button::new(RichText::new(s.slash_command()).strong().monospace().size(13.0).color(if s.enabled { accent_cyan() } else { text_muted() })).frame(false)).clicked() {
                                    *selected_name = s.name.clone();
                                }
                                let sc = match s.scope { SkillScope::Workspace => accent_emerald(), SkillScope::Global => accent_violet(), SkillScope::Builtin => accent_amber() };
                                theme::pill_badge(ui, s.scope.label(), sc);
                                if overridden_names.contains(&s.name) {
                                    theme::pill_badge(ui, "💬 Chat", accent_amber());
                                }
                                if s.strict {
                                    theme::pill_badge(ui, "🔒 STRICT", accent_emerald());
                                } else if s.pinned {
                                    theme::pill_badge(ui, "📌 Pinned", accent_indigo());
                                }
                            });
                            // Row 2: description
                            ui.add_space(2.0);
                            ui.label(RichText::new(&s.description).size(11.5).color(text_secondary()));
                            // Row 3: dedicated compact action bar (never collides with long names)
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.add(egui::Button::new(RichText::new(if s.enabled { "● On" } else { "○ Off" }).size(10.5).color(if s.enabled { accent_emerald() } else { text_muted() })).fill(bg_elevated())).clicked() {
                                    action = Some(SkillsAction::ToggleEnabled(s.name.clone()));
                                }
                                if ui.add(egui::Button::new(RichText::new(if s.pinned { "Unpin" } else { "Pin" }).size(10.5)).fill(bg_elevated())).clicked() {
                                    action = Some(SkillsAction::TogglePinned(s.name.clone()));
                                }
                                if ui.add(egui::Button::new(RichText::new(if s.strict { "Unstrict" } else { "Strict" }).size(10.5)).fill(bg_elevated())).clicked() {
                                    action = Some(SkillsAction::ToggleStrict(s.name.clone()));
                                }
                                if ui.add(egui::Button::new(RichText::new("▶ Use").size(10.5).color(Color32::WHITE)).fill(accent_indigo())).clicked() {
                                    action = Some(SkillsAction::InvokeSlash(s.name.clone()));
                                }
                            });
                        });
                    ui.add_space(5.0);
                }
            });
        });

        cols[1].group(|ui| {
            let active = skills.iter().find(|s| s.name == *selected_name).or_else(|| skills.first());
            if let Some(sk) = active {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(sk.slash_command()).size(15.0).strong().monospace().color(accent_cyan()));
                    if ui.add(egui::Button::new(RichText::new("▶ Run in Agent").color(Color32::WHITE)).fill(accent_emerald())).clicked() {
                        action = Some(SkillsAction::InvokeSlash(sk.name.clone()));
                    }
                });
                if let Some(ref p) = sk.path {
                    ui.label(RichText::new(p.display().to_string()).size(10.5).monospace().color(text_muted()));
                }
                ui.separator();
                theme::code_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt("sk_body")
                        .auto_shrink([false, false])
                        .max_height(avail_h - 100.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            theme::render_markdown(ui, &sk.body);
                        });
                });
            }
        });
    });

    action
}
