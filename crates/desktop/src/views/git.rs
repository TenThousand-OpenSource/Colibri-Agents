//! Lightweight Git Source Control panel (`git status`, per-file diff, stage/unstage/discard,
//! commit, and `✨ AI Commit` message generation via Colibri).

use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    bg_elevated, text_muted, text_primary, text_secondary,
};
use egui::{Color32, CornerRadius, RichText};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFileEntry {
    pub index_status: char,
    pub worktree_status: char,
    pub path: String,
}

impl GitFileEntry {
    pub fn is_staged(&self) -> bool {
        !matches!(self.index_status, ' ' | '?')
    }

    pub fn is_untracked(&self) -> bool {
        self.index_status == '?' && self.worktree_status == '?'
    }

    pub fn badge(&self) -> String {
        if self.is_untracked() {
            "?".to_string()
        } else if self.worktree_status != ' ' {
            self.worktree_status.to_string()
        } else {
            self.index_status.to_string()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GitSnapshot {
    pub is_repo: bool,
    pub branch: String,
    pub entries: Vec<GitFileEntry>,
    pub selected_file: Option<String>,
    pub selected_diff: String,
    pub ai_generating: bool,
    pub status_msg: String,
}

pub enum GitAction {
    Refresh,
    SelectFile(String),
    StageFile(String),
    UnstageFile(String),
    StageAll,
    DiscardFile(String),
    GenerateAiCommitMsg,
    Commit(String),
}

/// Parses `git status --porcelain=v1` output into structured entries.
pub fn parse_git_status_porcelain(raw: &str) -> Vec<GitFileEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        if line.len() < 4 {
            continue;
        }
        let mut chars = line.chars();
        let idx = chars.next().unwrap_or(' ');
        let wt = chars.next().unwrap_or(' ');
        let rest = line[3..].trim();
        let path = rest
            .rsplit_once(" -> ")
            .map(|(_, new_p)| new_p)
            .unwrap_or(rest)
            .trim_matches('"')
            .to_string();
        if !path.is_empty() {
            out.push(GitFileEntry {
                index_status: idx,
                worktree_status: wt,
                path,
            });
        }
    }
    out
}

pub fn render_git_panel(
    ui: &mut egui::Ui,
    workspace: Option<&Path>,
    snap: &GitSnapshot,
    commit_draft: &mut String,
) -> Option<GitAction> {
    let mut action: Option<GitAction> = None;

    if workspace.is_none() {
        ui.label(RichText::new("Select a workspace folder to use Git Source Control.").size(11.8).color(text_muted()));
        return None;
    }

    ui.horizontal_wrapped(|ui| {
        if snap.is_repo {
            theme::pill_badge(
                ui,
                &format!("🌿 {}", if snap.branch.is_empty() { "HEAD" } else { &snap.branch }),
                accent_cyan(),
            );
            ui.label(
                RichText::new(format!("{} change(s)", snap.entries.len()))
                    .size(10.8)
                    .color(text_muted()),
            );
        } else {
            ui.label(RichText::new("Not a Git repository").size(11.5).color(text_muted()));
        }
        if ui.small_button("↻ Refresh").clicked() {
            action = Some(GitAction::Refresh);
        }
        if snap.is_repo && !snap.entries.is_empty() && ui.small_button("+ Stage All").clicked() {
            action = Some(GitAction::StageAll);
        }
    });

    if !snap.status_msg.is_empty() {
        ui.add_space(2.0);
        ui.label(RichText::new(&snap.status_msg).size(10.2).color(accent_emerald()));
    }

    if !snap.is_repo {
        return action;
    }

    ui.add_space(5.0);
    // Commit box + AI Commit generator
    ui.add(
        egui::TextEdit::multiline(commit_draft)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Commit message (or click ✨ AI Commit)..."),
    );
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        let can_commit = !commit_draft.trim().is_empty() && !snap.entries.is_empty();
        if ui
            .add_enabled(
                can_commit,
                egui::Button::new(RichText::new("✓ Commit").size(11.2).strong().color(Color32::WHITE))
                    .fill(accent_emerald())
                    .corner_radius(CornerRadius::same(6)),
            )
            .clicked()
        {
            action = Some(GitAction::Commit(commit_draft.trim().to_string()));
        }
        let ai_lbl = if snap.ai_generating { "⟳ Generating..." } else { "✨ AI Commit" };
        if ui
            .add_enabled(
                !snap.ai_generating && !snap.entries.is_empty(),
                egui::Button::new(RichText::new(ai_lbl).size(11.2).color(Color32::WHITE))
                    .fill(accent_violet())
                    .corner_radius(CornerRadius::same(6)),
            )
            .on_hover_text("Generate commit message from current diff using local Colibri model")
            .clicked()
        {
            action = Some(GitAction::GenerateAiCommitMsg);
        }
    });

    ui.separator();

    if snap.entries.is_empty() {
        ui.label(RichText::new("Working tree clean ✓").size(11.8).color(accent_emerald()));
        return action;
    }

    egui::ScrollArea::vertical()
        .id_salt("git_files_scroll")
        .auto_shrink([false, false])
        .max_height(180.0)
        .show(ui, |ui| {
            for e in &snap.entries {
                let selected = snap.selected_file.as_deref() == Some(e.path.as_str());
                let badge = e.badge();
                let col = match badge.as_str() {
                    "M" => accent_amber(),
                    "A" | "?" => accent_emerald(),
                    "D" => accent_rose(),
                    _ => accent_cyan(),
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&badge).monospace().strong().size(11.0).color(col));
                    if ui
                        .selectable_label(
                            selected,
                            RichText::new(&e.path)
                                .monospace()
                                .size(11.0)
                                .color(if selected { Color32::WHITE } else { text_primary() }),
                        )
                        .clicked()
                    {
                        action = Some(GitAction::SelectFile(e.path.clone()));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !e.is_untracked()
                            && ui
                                .small_button(RichText::new("↩").color(accent_rose()))
                                .on_hover_text("Discard changes in this file (git checkout --)")
                                .clicked()
                        {
                            action = Some(GitAction::DiscardFile(e.path.clone()));
                        }
                        if e.is_staged() {
                            if ui.small_button("−").on_hover_text("Unstage file").clicked() {
                                action = Some(GitAction::UnstageFile(e.path.clone()));
                            }
                        } else if ui.small_button("+").on_hover_text("Stage file").clicked() {
                            action = Some(GitAction::StageFile(e.path.clone()));
                        }
                    });
                });
            }
        });

    if !snap.selected_diff.is_empty() {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "Diff: {}",
                    snap.selected_file.as_deref().unwrap_or("")
                ))
                .size(10.8)
                .strong()
                .color(text_secondary()),
            );
            if ui
                .add(egui::Button::new(RichText::new("Copy").size(10.0)).fill(bg_elevated()))
                .clicked()
            {
                ui.ctx().copy_text(snap.selected_diff.clone());
            }
        });
        egui::ScrollArea::both()
            .id_salt("git_diff_scroll")
            .auto_shrink([false, false])
            .max_height((ui.available_height() - 10.0).max(120.0))
            .show(ui, |ui| {
                theme::render_diff_block(ui, &snap.selected_diff);
            });
    } else if snap.selected_file.is_some() {
        ui.add_space(4.0);
        ui.label(RichText::new("(No text diff or untracked file)").size(10.5).color(accent_indigo()));
    }

    action
}
