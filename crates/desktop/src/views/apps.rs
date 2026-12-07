use crate::views::theme::{
    self, accent_cyan, accent_emerald, accent_indigo, accent_violet, bg_elevated, text_muted,
    text_primary, text_secondary,
};
use colibri_ide_agent::InstalledApp;
use colibri_ide_runtime::monitor::SystemSnapshot;
use egui::{Color32, RichText, Ui};
use std::path::Path;

pub enum AppsAction {
    RefreshApps,
    LaunchApp { app: String, target: Option<String> },
    RunQuickCommand(String),
    AskAgentWithApp(String),
}

pub fn render_apps_view(
    ui: &mut Ui,
    apps: &[InstalledApp],
    app_filter: &mut String,
    quick_cmd: &mut String,
    quick_cmd_output: &str,
    workspace: &Path,
    sys: &SystemSnapshot,
) -> Option<AppsAction> {
    let mut action = None;

    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("🧩 PROGRAMS & OS ACCESS").size(14.5).strong().color(accent_indigo()));
            theme::pill_badge(ui, &format!("{} installed apps", apps.len()), accent_cyan());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("↻ Rescan").clicked() { action = Some(AppsAction::RefreshApps); }
                if ui.button("📂 Finder").clicked() {
                    action = Some(AppsAction::LaunchApp { app: "Finder".into(), target: Some(workspace.display().to_string()) });
                }
                if ui.button("💻 Terminal").clicked() {
                    action = Some(AppsAction::LaunchApp { app: "Terminal".into(), target: Some(workspace.display().to_string()) });
                }
            });
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Quick Shell:").size(12.0).color(text_muted()));
            let resp = ui.add(egui::TextEdit::singleline(quick_cmd).desired_width(ui.available_width() - 100.0).hint_text("Run any local program or CLI command..."));
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.add(egui::Button::new(RichText::new("▶ Run").color(Color32::WHITE)).fill(accent_emerald())).clicked() || enter)
                && !quick_cmd.trim().is_empty()
            {
                action = Some(AppsAction::RunQuickCommand(quick_cmd.clone()));
            }
        });

        if !quick_cmd_output.is_empty() {
            ui.add_space(6.0);
            theme::code_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .id_salt("quick_cmd_out")
                    .auto_shrink([false, false])
                    .max_height(120.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(quick_cmd_output).monospace().size(11.5).color(text_secondary()));
                    });
            });
        }
    });

    ui.add_space(8.0);
    ui.columns(2, |cols| {
        cols[0].group(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Installed Programs").size(13.5).strong().color(text_primary()));
                ui.add(egui::TextEdit::singleline(app_filter).desired_width(ui.available_width()).hint_text("Filter apps..."));
            });
            ui.separator();
            let q = app_filter.trim().to_lowercase();
            egui::ScrollArea::vertical()
                .id_salt("apps_list")
                .auto_shrink([false, false])
                .max_height(ui.available_height().max(260.0))
                .show(ui, |ui| {
                for app in apps.iter().filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q)) {
                    theme::card_frame().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&app.name).size(13.0).strong().color(text_primary()));
                                ui.label(RichText::new(&app.category).size(10.5).color(text_muted()));
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add(egui::Button::new(RichText::new("Launch").size(11.0).color(Color32::WHITE)).fill(accent_indigo())).clicked() {
                                    action = Some(AppsAction::LaunchApp { app: app.name.clone(), target: None });
                                }
                                if ui.add(egui::Button::new(RichText::new("+ Workspace").size(11.0)).fill(bg_elevated())).clicked() {
                                    action = Some(AppsAction::LaunchApp { app: app.name.clone(), target: Some(workspace.display().to_string()) });
                                }
                                if ui.small_button("🤖").clicked() {
                                    action = Some(AppsAction::AskAgentWithApp(app.name.clone()));
                                }
                            });
                        });
                    });
                    ui.add_space(4.0);
                }
            });
        });

        cols[1].group(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Active System Processes").size(13.5).strong().color(text_primary()));
                if !sys.colibri_processes.is_empty() {
                    theme::pill_badge(ui, &format!("{} Colibri", sys.colibri_processes.len()), accent_emerald());
                }
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("procs_list")
                .auto_shrink([false, false])
                .max_height(ui.available_height().max(260.0))
                .show(ui, |ui| {
                egui::Grid::new("procs_grid").num_columns(4).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
                    for h in ["PID", "Process", "CPU %", "RAM MB"] {
                        ui.label(RichText::new(h).strong().size(11.5).color(text_muted()));
                    }
                    ui.end_row();
                    for p in &sys.top_processes {
                        ui.label(RichText::new(p.pid.to_string()).monospace().size(11.5).color(text_muted()));
                        ui.label(RichText::new(if p.is_colibri { format!("⚡ {}", p.name) } else { p.name.clone() }).size(12.0).color(if p.is_colibri { accent_emerald() } else { text_primary() }));
                        ui.label(RichText::new(format!("{:.1}%", p.cpu_percent)).monospace().size(11.5).color(if p.cpu_percent > 50.0 { accent_violet() } else { text_secondary() }));
                        ui.label(RichText::new(format!("{:.0}", p.memory_mb)).monospace().size(11.5).color(text_secondary()));
                        ui.end_row();
                    }
                });
            });
        });
    });

    action
}
