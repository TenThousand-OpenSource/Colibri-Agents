//! Reusable per-chat searchable Skills selector panel and header dropdown (single source of truth
//! shared by the chat header `Skills` dropdown and the composer `+` menu).

use crate::views::chat::ChatAction;
use crate::views::theme::{accent_cyan, accent_violet, bg_elevated, text_muted, text_primary, text_secondary};
use colibri_ide_core::ellipsis;
use colibri_ide_runtime::skills::Skill;
use egui::{CornerRadius, RichText, Ui};

/// Renders the shared searchable per-chat skill list (bulk All/None/Reset, live filter, checkboxes,
/// optional `/skill` insertion into `prompt_draft`, and `Manage Skills...` link).
#[allow(clippy::too_many_arguments)]
pub fn render_skills_filter_panel(
    ui: &mut Ui,
    base_id: egui::Id,
    chat_title: &str,
    skills: &[Skill],
    mut prompt_draft: Option<&mut String>,
    show_descriptions: bool,
    max_scroll_h: f32,
) -> Option<ChatAction> {
    let mut action = None;
    let query_id = base_id.with("search_query");
    let enabled_count = skills.iter().filter(|s| s.enabled).count();
    let total_count = skills.len();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("Skills in `{}`", ellipsis(chat_title, 20)))
                .strong()
                .size(11.5)
                .color(text_primary()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Reset").on_hover_text("Reset to Global Defaults").clicked() {
                action = Some(ChatAction::ResetChatSkills);
            }
            if ui.small_button("None").on_hover_text("Disable all skills in this chat").clicked() {
                action = Some(ChatAction::SetAllChatSkills(false));
            }
            if ui.small_button("All").on_hover_text("Enable all skills in this chat").clicked() {
                action = Some(ChatAction::SetAllChatSkills(true));
            }
        });
    });

    ui.add_space(3.0);
    let mut query = ui.data_mut(|d| d.get_temp::<String>(query_id).unwrap_or_default());
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut query)
                .desired_width((ui.available_width() - 26.0).max(160.0))
                .hint_text("Filter skills..."),
        );
        if !query.is_empty() && ui.small_button("×").clicked() {
            query.clear();
        }
    });
    ui.data_mut(|d| d.insert_temp(query_id, query.clone()));

    ui.add_space(3.0);
    let q = query.trim().to_lowercase();
    let filtered: Vec<&Skill> = skills
        .iter()
        .filter(|s| {
            q.is_empty()
                || s.name.to_lowercase().contains(&q)
                || s.description.to_lowercase().contains(&q)
        })
        .collect();

    egui::ScrollArea::vertical()
        .id_salt(base_id.with("scroll"))
        .auto_shrink([false, false])
        .max_height(max_scroll_h)
        .show(ui, |ui| {
            if filtered.is_empty() {
                ui.label(RichText::new("No matching skills.").size(11.2).color(text_muted()));
            } else {
                for sk in filtered {
                    ui.horizontal(|ui| {
                        let mut on = sk.enabled;
                        let prefix = if sk.strict {
                            "[Strict] "
                        } else if sk.pinned {
                            "[Pin] "
                        } else {
                            ""
                        };
                        let label = RichText::new(format!("{prefix}{}", sk.slash_command()))
                            .monospace()
                            .size(11.5)
                            .color(if sk.enabled { accent_cyan() } else { text_muted() });
                        if ui.checkbox(&mut on, label).changed() {
                            action = Some(ChatAction::ToggleChatSkill(sk.name.clone()));
                        }
                        if let Some(ref mut draft) = prompt_draft {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .small_button("▶")
                                    .on_hover_text(format!("Insert {} into prompt", sk.slash_command()))
                                    .clicked()
                                {
                                    **draft = format!("{} {}", sk.slash_command(), draft.trim_start());
                                    ui.memory_mut(|m| m.close_popup());
                                }
                            });
                        }
                    });
                    if show_descriptions {
                        ui.label(
                            RichText::new(format!("   {}", ellipsis(&sk.description, 68)))
                                .size(10.5)
                                .color(text_secondary()),
                        );
                        ui.add_space(3.0);
                    }
                }
            }
        });

    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{enabled_count}/{total_count} enabled"))
                .size(10.5)
                .color(text_muted()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Manage Skills...").clicked() {
                action = Some(ChatAction::OpenSkillsTab);
                ui.memory_mut(|m| m.close_popup());
            }
        });
    });

    action
}

/// Standalone searchable dropdown button for toggling skills ON/OFF in the active chat header.
pub fn render_chat_skills_dropdown(
    ui: &mut Ui,
    base_id: egui::Id,
    chat_title: &str,
    skills: &[Skill],
    prompt_draft: Option<&mut String>,
    placement: egui::AboveOrBelow,
) -> Option<ChatAction> {
    let mut action = None;
    let enabled_count = skills.iter().filter(|s| s.enabled).count();
    let total_count = skills.len();
    let popup_id = base_id.with("popup");

    let arrow = match placement {
        egui::AboveOrBelow::Above => "^",
        egui::AboveOrBelow::Below => "v",
    };
    let btn_resp = ui
        .add(
            egui::Button::new(
                RichText::new(format!("Skills ({enabled_count}/{total_count}) {arrow}"))
                    .size(11.5)
                    .color(accent_violet()),
            )
            .fill(bg_elevated())
            .corner_radius(CornerRadius::same(7)),
        )
        .on_hover_text(format!("Enable, disable, or search skills for chat `{chat_title}`"));

    if btn_resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_above_or_below_widget(
        ui,
        popup_id,
        &btn_resp,
        placement,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(370.0);
            ui.set_max_width(420.0);
            if let Some(a) = render_skills_filter_panel(
                ui,
                base_id,
                chat_title,
                skills,
                prompt_draft,
                true,
                260.0,
            ) {
                action = Some(a);
            }
        },
    );

    action
}
