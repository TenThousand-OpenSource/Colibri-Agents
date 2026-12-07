use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    bg_card, bg_elevated, border_subtle, text_muted, text_primary, text_secondary,
};
use colibri_ide_agent::FileCheckpoint;
use colibri_ide_core::truncate_str;
use colibri_ide_memory::{MemoryHub, MemoryKind, PgVectorConfig};
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};
use std::path::Path;

pub enum MemoryAction {
    ReindexWorkspace,
    ToggleAutoLearn,
    OpenOwnerMemoryFolder,
    AddMemory {
        kind: MemoryKind,
        title: String,
        content: String,
    },
    DeleteMemory(String),
    RewindCheckpoint(String),
    OpenFile(std::path::PathBuf),
}

#[allow(clippy::too_many_arguments)]
pub fn render_memory_view(
    ui: &mut Ui,
    memory: &MemoryHub,
    auto_learn_enabled: bool,
    workspace: Option<&Path>,
    checkpoints: &[FileCheckpoint],
    search_query: &mut String,
    new_kind: &mut MemoryKind,
    new_title: &mut String,
    new_content: &mut String,
) -> Option<MemoryAction> {
    let mut action = None;

    theme::card_frame().show(ui, |ui| {
        let (db_chats, db_mems, db_bytes) = memory.db_stats();
        let owner_count = memory.list_owner_memories().len();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("🧠 SQLITE VECTOR MEMORY, OWNER PROFILE & CHECKPOINTS").size(14.0).strong().color(accent_violet()));
            theme::pill_badge(
                ui,
                &format!("🗄 SQLite WAL+FTS5 · {db_chats} chats · {db_mems} mems · {:.1} KB", db_bytes as f64 / 1024.0),
                accent_emerald(),
            );
            theme::pill_badge(ui, &format!("👤 Owner Profile: {owner_count} files"), accent_amber());
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(if auto_learn_enabled { "✨ Auto-Learn: ON" } else { "✨ Auto-Learn: OFF" })
                            .size(11.0)
                            .color(if auto_learn_enabled { Color32::WHITE } else { text_secondary() }),
                    )
                    .fill(if auto_learn_enabled { accent_emerald() } else { bg_elevated() }),
                )
                .on_hover_text("Automatically learn your coding style, taste, and corrections from every prompt")
                .clicked()
            {
                action = Some(MemoryAction::ToggleAutoLearn);
            }
            if ui.small_button("📂 Open Memory Folder").on_hover_text(memory.owner_memory_dir().display().to_string()).clicked() {
                action = Some(MemoryAction::OpenOwnerMemoryFolder);
            }
            if let Some(ws) = workspace {
                let (files, chunks) = memory.index_stats(ws);
                theme::pill_badge(ui, &format!("{files} files · {chunks} chunks"), accent_cyan());
                if ui.add(egui::Button::new(RichText::new("↻ Reindex Codebase").color(Color32::WHITE)).fill(accent_indigo())).clicked() {
                    action = Some(MemoryAction::ReindexWorkspace);
                }
            } else {
                theme::pill_badge(ui, "No workspace selected", accent_amber());
            }
            if ui.small_button("📋 Copy pgvector SQL").on_hover_text("Copy optional PostgreSQL + pgvector DDL schema").clicked() {
                ui.ctx().copy_text(PgVectorConfig::default().bootstrap_sql());
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "SQLite 3 ({}) + Claude-style Markdown mirror ({}) — adapts automatically to your personal taste & coding style across all chats.",
                memory.db_path().display(),
                memory.owner_memory_dir().display()
            ))
            .size(11.0)
            .color(text_muted()),
        );
    });

    ui.add_space(8.0);
    let avail_h = ui.available_height().max(300.0);

    ui.columns(2, |cols| {
        // Left column: Hybrid Code Search + Repo Map
        cols[0].group(|ui| {
            ui.label(RichText::new("🔍 Hybrid BM25 + Vector Code Search").strong().color(accent_cyan()));
            ui.add(
                egui::TextEdit::singleline(search_query)
                    .desired_width(f32::INFINITY)
                    .hint_text("Search functions, architecture, bugs, concepts..."),
            );
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("mem_code_scroll")
                .auto_shrink([false, false])
                .max_height(avail_h - 90.0)
                .show(ui, |ui| {
                if let Some(ws) = workspace {
                    if !search_query.trim().is_empty() {
                        let hits = memory.search_code(ws, search_query, 10);
                        if hits.is_empty() {
                            ui.label(RichText::new("No indexed code matches. Click 'Reindex Codebase'.").color(text_muted()));
                        } else {
                            for h in hits {
                                egui::Frame::new()
                                    .fill(bg_card())
                                    .stroke(Stroke::new(1.0_f32, border_subtle()))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(egui::Margin::same(8))
                                    .show(ui, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            if ui.link(format!("{}:L{}-{}", h.rel_path, h.start_line, h.end_line)).clicked() {
                                                action = Some(MemoryAction::OpenFile(ws.join(&h.rel_path)));
                                            }
                                            theme::pill_badge(ui, &h.symbol, accent_indigo());
                                            ui.label(RichText::new(format!("{:.3}", h.score)).size(10.0).color(text_muted()));
                                        });
                                        ui.label(RichText::new(truncate_str(&h.snippet, 220)).monospace().size(10.5).color(text_secondary()));
                                    });
                                ui.add_space(4.0);
                            }
                        }
                    } else {
                        let map = memory.repo_map(ws, 8000);
                        ui.label(RichText::new(map).monospace().size(11.0).color(text_secondary()));
                    }
                } else {
                    ui.label(RichText::new("Select a workspace to index its structural Repo Map and semantic code chunks.").color(text_muted()));
                }
            });
        });

        // Right column: Owner Profile + Project Memory + File Checkpoints (Rewind)
        cols[1].group(|ui| {
            ui.label(RichText::new("👤 Owner Profile & Project Memory").strong().color(accent_emerald()));
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("mem_kind").selected_text(new_kind.label()).width(126.0).show_ui(ui, |ui| {
                    for k in [
                        MemoryKind::Preference,
                        MemoryKind::Feedback,
                        MemoryKind::Plan,
                        MemoryKind::Decision,
                        MemoryKind::Architecture,
                        MemoryKind::BugFix,
                        MemoryKind::Fact,
                    ] {
                        ui.selectable_value(new_kind, k, k.label());
                    }
                });
                ui.add(egui::TextEdit::singleline(new_title).desired_width(180.0).hint_text("Short rule / title..."));
                if ui.add(egui::Button::new(RichText::new("+ Save").color(Color32::WHITE)).fill(accent_emerald())).clicked()
                    && !new_title.trim().is_empty()
                    && !new_content.trim().is_empty()
                {
                    action = Some(MemoryAction::AddMemory {
                        kind: *new_kind,
                        title: std::mem::take(new_title),
                        content: std::mem::take(new_content),
                    });
                }
            });
            ui.add(egui::TextEdit::multiline(new_content).desired_rows(2).desired_width(f32::INFINITY).hint_text("Save personal taste/coding rule, decision, or roadmap plan..."));
            ui.add_space(6.0);

            let mut entries = memory.list_owner_memories();
            entries.extend(memory.list_memories(workspace));
            egui::ScrollArea::vertical()
                .id_salt("mem_entries")
                .auto_shrink([false, false])
                .max_height((avail_h * 0.44).max(120.0))
                .show(ui, |ui| {
                if entries.is_empty() {
                    ui.label(RichText::new("No memories saved yet. Auto-Learn captures your taste & preferences from prompts automatically.").size(11.0).color(text_muted()));
                } else {
                    for e in &entries {
                        let is_owner = e.workspace_key == colibri_ide_memory::OWNER_WORKSPACE_KEY;
                        let badge_col = if is_owner { accent_amber() } else { accent_violet() };
                        egui::Frame::new()
                            .fill(bg_elevated())
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(egui::Margin::same(7))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    theme::pill_badge(ui, e.kind.label(), badge_col);
                                    ui.label(RichText::new(&e.title).strong().size(11.5).color(text_primary()));
                                    if ui.small_button("×").on_hover_text("Delete memory").clicked() {
                                        action = Some(MemoryAction::DeleteMemory(e.id.clone()));
                                    }
                                });
                                ui.label(RichText::new(&e.content).size(11.0).color(text_secondary()));
                            });
                        ui.add_space(4.0);
                    }
                }
            });

            ui.separator();
            ui.label(RichText::new(format!("⏪ Chat File Checkpoints ({})", checkpoints.len())).strong().color(accent_amber()));
            egui::ScrollArea::vertical()
                .id_salt("mem_cps")
                .auto_shrink([false, false])
                .max_height((avail_h * 0.28).max(80.0))
                .show(ui, |ui| {
                if checkpoints.is_empty() {
                    ui.label(RichText::new("Checkpoints are recorded automatically before every agent file edit.").size(11.0).color(text_muted()));
                } else {
                    for cp in checkpoints.iter().rev() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(cp.created_at.format("%H:%M:%S").to_string()).monospace().size(10.5).color(text_muted()));
                            ui.label(RichText::new(&cp.label).size(11.0).color(text_primary()));
                            if ui.add(egui::Button::new(RichText::new("⏪ Rewind").size(10.5).color(Color32::WHITE)).fill(accent_rose())).clicked() {
                                action = Some(MemoryAction::RewindCheckpoint(cp.id.clone()));
                            }
                        });
                    }
                }
            });
        });
    });

    action
}
