use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, bg_elevated,
    text_muted, text_primary, text_secondary,
};
use colibri_ide_core::{LogLevel, LogStore};
use egui::{Color32, RichText, Ui};

pub fn render_logs_view(
    ui: &mut Ui,
    logs: &LogStore,
    min_level: &mut LogLevel,
    source_filter: &mut String,
    search_query: &mut String,
    auto_scroll: &mut bool,
) {
    let entries = logs.snapshot();

    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("📜 SYSTEM & AGENT LOGS").size(14.0).strong().color(accent_cyan()));
            theme::pill_badge(ui, &format!("{} events", entries.len()), accent_indigo());
            ui.separator();
            for &lvl in LogLevel::all() {
                let sel = *min_level == lvl;
                let c = level_color(lvl);
                if ui.add(egui::Button::new(RichText::new(lvl.as_str()).size(11.0).color(if sel { Color32::WHITE } else { c })).fill(if sel { c } else { bg_elevated() })).clicked() {
                    *min_level = lvl;
                }
            }
            ui.separator();
            egui::ComboBox::from_id_salt("log_src")
                .selected_text(if source_filter.is_empty() { "All Sources" } else { source_filter.as_str() })
                .width(110.0)
                .show_ui(ui, |ui| {
                    for src in ["", "colibri", "coli-serve", "agent", "swarm", "tools", "terminal", "browser", "skills", "models", "screen", "system"] {
                        if ui.selectable_label(source_filter == src, if src.is_empty() { "All Sources" } else { src }).clicked() {
                            *source_filter = src.to_string();
                        }
                    }
                });
            ui.add(egui::TextEdit::singleline(search_query).desired_width(160.0).hint_text("Search..."));
            ui.checkbox(auto_scroll, "Auto-scroll");
            ui.separator();
            if ui.button("Copy All").clicked() { ui.ctx().copy_text(logs.export_text()); }
            if ui.button("Clear").clicked() { logs.clear(); }
        });
        ui.add_space(4.0);
        ui.label(RichText::new(format!("Log file: {}", logs.log_path().display())).size(10.5).monospace().color(text_muted()));
    });

    ui.add_space(8.0);
    let q = search_query.trim().to_lowercase();
    theme::code_frame().show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("logs_scroll")
            .max_height(ui.available_height().max(260.0))
            .stick_to_bottom(*auto_scroll)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for e in entries.iter().filter(|e| {
                    e.level >= *min_level
                        && (source_filter.is_empty() || e.source == *source_filter)
                        && (q.is_empty() || e.message.to_lowercase().contains(&q) || e.source.to_lowercase().contains(&q))
                }) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(e.timestamp.format("%H:%M:%S%.3f").to_string()).monospace().size(11.0).color(text_muted()));
                        ui.label(RichText::new(format!("{:<5}", e.level.as_str())).monospace().strong().size(11.0).color(level_color(e.level)));
                        ui.label(RichText::new(format!("[{}]", e.source)).monospace().size(11.0).color(accent_indigo()));
                        ui.label(RichText::new(&e.message).monospace().size(11.5).color(if e.level >= LogLevel::Error { accent_rose() } else { text_primary() }));
                    });
                }
                if entries.is_empty() {
                    ui.label(RichText::new("No log entries yet.").size(12.0).color(text_secondary()));
                }
            });
    });
}

fn level_color(level: LogLevel) -> Color32 {
    match level {
        LogLevel::Trace => text_muted(),
        LogLevel::Debug => accent_cyan(),
        LogLevel::Info => accent_emerald(),
        LogLevel::Warn => accent_amber(),
        LogLevel::Error => accent_rose(),
    }
}
