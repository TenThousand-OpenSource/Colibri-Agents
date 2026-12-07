//! `@`-mention autocomplete picker (Company Specialists + Workspace Files) and attachment preview chips.

use crate::views::theme::{
    accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet, bg_elevated,
    border_subtle, text_primary,
};
use colibri_ide_agent::{Department, PromptAttachment, company_roster};
use colibri_ide_core::ellipsis;
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};
use std::path::{Path, PathBuf};

/// Extracts an active trailing `@query` token at the end of `draft`, returning `(at_byte_index, query)`.
pub fn extract_at_mention_query(draft: &str) -> Option<(usize, &str)> {
    let bytes = draft.as_bytes();
    let mut i = bytes.len();
    while i > 0 {
        let ch = draft[..i].chars().next_back()?;
        if ch == '@' {
            let at_pos = i - 1;
            let boundary_ok = at_pos == 0
                || draft[..at_pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | ','));
            return boundary_ok.then_some((at_pos, &draft[i..]));
        }
        if ch.is_whitespace() {
            return None;
        }
        i -= ch.len_utf8();
    }
    None
}

/// Renders an inline `@`-mention picker for both Company Specialists and Workspace Files.
pub fn render_at_mention_suggestions(
    ui: &mut Ui,
    prompt_draft: &mut String,
    workspace: Option<&Path>,
    workspace_files: &[PathBuf],
) {
    let Some((at_pos, raw_query)) = extract_at_mention_query(prompt_draft) else {
        return;
    };
    let q = raw_query.to_lowercase();

    let mut specialists: Vec<(&str, &str)> = company_roster()
        .iter()
        .filter(|sp| sp.department != Department::Coordination)
        .filter(|sp| {
            q.is_empty()
                || sp.role.to_lowercase().contains(&q)
                || sp.aliases.iter().any(|a| a.contains(&q))
                || sp.department.label().to_lowercase().contains(&q)
        })
        .take(5)
        .map(|sp| (sp.role, sp.department.short_tag()))
        .collect();

    let files: Vec<String> = workspace_files
        .iter()
        .map(|p| {
            workspace
                .and_then(|ws| p.strip_prefix(ws).ok())
                .unwrap_or(p)
                .display()
                .to_string()
        })
        .filter(|rel| q.is_empty() || rel.to_lowercase().contains(&q))
        .take(6)
        .collect();

    if specialists.is_empty() && files.is_empty() {
        return;
    }

    let mut chosen: Option<String> = None;
    egui::Frame::new()
        .fill(bg_elevated())
        .stroke(Stroke::new(1.0_f32, accent_indigo()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("@ Mention:").size(10.5).strong().color(accent_indigo()));
                for (role, tag) in specialists.drain(..) {
                    if ui
                        .small_button(RichText::new(format!("👤 {role} [{tag}]")).size(10.8).color(accent_violet()))
                        .clicked()
                    {
                        chosen = Some(format!("@{role} "));
                    }
                }
                for rel in &files {
                    if ui
                        .small_button(
                            RichText::new(format!("📄 {}", ellipsis(rel, 34)))
                                .monospace()
                                .size(10.5)
                                .color(accent_cyan()),
                        )
                        .on_hover_text(rel)
                        .clicked()
                    {
                        chosen = Some(format!("`{rel}` "));
                    }
                }
            });
        });

    if let Some(replacement) = chosen {
        prompt_draft.replace_range(at_pos.., &replacement);
    }
}

/// Renders removable attachment preview chips (`🖼 image.png ×`, `📄 file.txt ×`).
pub fn render_attachment_chips(ui: &mut Ui, attachments: &mut Vec<PromptAttachment>) {
    if attachments.is_empty() {
        return;
    }
    let mut remove_idx: Option<usize> = None;
    ui.horizontal_wrapped(|ui| {
        for (idx, att) in attachments.iter().enumerate() {
            let icon = if att.is_image { "🖼" } else { "📄" };
            let col = if att.is_image { accent_cyan() } else { accent_emerald() };
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 26))
                .stroke(Stroke::new(1.0_f32, border_subtle()))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(egui::Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{icon} {}", ellipsis(&att.name, 24)))
                                .size(10.8)
                                .color(text_primary()),
                        )
                        .on_hover_text(att.path.display().to_string());
                        if ui.small_button(RichText::new("×").color(accent_rose())).clicked() {
                            remove_idx = Some(idx);
                        }
                    });
                });
        }
    });
    if let Some(i) = remove_idx {
        attachments.remove(i);
    }
}
