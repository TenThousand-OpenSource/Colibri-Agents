use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    text_muted, text_primary, text_secondary,
};
use colibri_ide_core::ColibriModel;
use colibri_ide_runtime::monitor::SystemSnapshot;
use egui::{Color32, RichText, Ui};

pub enum MonitorAction {
    RefreshNow,
    SwitchModel(ColibriModel),
    AddModelDir,
}

#[allow(clippy::too_many_arguments)]
pub fn render_monitor_view(
    ui: &mut Ui,
    sys: &SystemSnapshot,
    models: &[ColibriModel],
    backend_url: &mut String,
    api_key: &mut String,
    kv_slots: &mut usize,
    ctx_len: &mut u64,
    gpu_mode: &mut String,
    switching_model: Option<&str>,
    active_agents: usize,
) -> Option<MonitorAction> {
    let mut action = None;

    egui::ScrollArea::vertical().id_salt("monitor_scroll").show(ui, |ui| {
        ui.columns(4, |cols| {
            kpi(&mut cols[0], "COLIBRI GATEWAY", if sys.health.online { "ONLINE" } else { "OFFLINE" }, &sys.health.active_model.clone().unwrap_or_else(|| "No model loaded".into()), if sys.health.online { accent_emerald() } else { accent_rose() });
            kpi(&mut cols[1], "GENERATION SPEED", &format!("{:.1} tok/s", sys.active_tps), &format!("Active: {} · Queue: {} · Slots: {}", sys.health.active_requests, sys.health.queued_requests, sys.health.kv_slots), accent_cyan());
            kpi(&mut cols[2], "MEMORY USAGE", &format!("{:.1} / {:.1} GB", sys.ram_used_gb, sys.ram_total_gb), &format!("Swap: {:.1}/{:.1} GB", sys.swap_used_gb, sys.swap_total_gb), accent_violet());
            kpi(&mut cols[3], "CPU & SWARM", &format!("{:.1}% ({} cores)", sys.cpu_usage, sys.cpu_cores), &format!("Agents: {active_agents} · Colibri procs: {}", sys.colibri_processes.len()), accent_amber());
        });

        ui.add_space(10.0);
        ui.columns(3, |cols| {
            theme::sparkline_chart(&mut cols[0], "CPU LOAD (%)", &format!("{:.1}%", sys.cpu_usage), &sys.cpu_history, accent_amber(), Some(100.0), 92.0);
            let ram_pct = if sys.ram_total_gb > 0.0 { sys.ram_used_gb / sys.ram_total_gb * 100.0 } else { 0.0 };
            theme::sparkline_chart(&mut cols[1], "MEMORY (%)", &format!("{:.1}%", ram_pct), &sys.ram_history, accent_violet(), Some(100.0), 92.0);
            theme::sparkline_chart(&mut cols[2], "THROUGHPUT (TOK/S)", &format!("{:.1}", sys.active_tps), &sys.tps_history, accent_cyan(), None, 92.0);
        });

        ui.add_space(10.0);
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("⚡ COLIBRI SERVER & MODEL MANAGER").size(14.0).strong().color(accent_indigo()));
                if let Some(sw) = switching_model {
                    theme::pill_badge(ui, &format!("Switching to {sw}..."), accent_amber());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("↻ Refresh").clicked() { action = Some(MonitorAction::RefreshNow); }
                    if ui.button("+ Model Folder").clicked() { action = Some(MonitorAction::AddModelDir); }
                });
            });
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Gateway:").size(12.0).color(text_muted()));
                ui.add(egui::TextEdit::singleline(backend_url).desired_width(210.0));
                ui.label(RichText::new("API Key:").size(12.0).color(text_muted()));
                ui.add(egui::TextEdit::singleline(api_key).password(true).hint_text("optional").desired_width(110.0));
                ui.label(RichText::new("KV Slots:").size(12.0).color(text_muted()));
                ui.add(egui::DragValue::new(kv_slots).range(1..=8));
                ui.label(RichText::new("Context:").size(12.0).color(text_muted()));
                egui::ComboBox::from_id_salt("mon_ctx").selected_text(if *ctx_len == 0 { "Auto".into() } else { ctx_len.to_string() }).width(90.0).show_ui(ui, |ui| {
                    for &c in &[0u64, 16384, 32768, 65536, 131072] {
                        ui.selectable_value(ctx_len, c, if c == 0 { "Auto".into() } else { c.to_string() });
                    }
                });
                ui.label(RichText::new("GPU:").size(12.0).color(text_muted()));
                egui::ComboBox::from_id_salt("mon_gpu").selected_text(gpu_mode.as_str()).width(80.0).show_ui(ui, |ui| {
                    for g in ["auto", "none"] {
                        if ui.selectable_label(gpu_mode == g, g).clicked() { *gpu_mode = g.into(); }
                    }
                });
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            if models.is_empty() {
                ui.label(RichText::new("No models found. Check ~/colibri-models or start `coli serve`.").color(text_muted()));
            } else {
                egui::Grid::new("colibri_models_grid").num_columns(6).striped(true).spacing([14.0, 8.0]).show(ui, |ui| {
                    for h in ["Status", "Model", "Family", "Size", "Capabilities", "Action"] {
                        ui.label(RichText::new(h).strong().size(11.5).color(text_muted()));
                    }
                    ui.end_row();
                    for m in models {
                        theme::pill_badge(ui, if m.is_loaded { "● LIVE" } else { "DISK" }, if m.is_loaded { accent_emerald() } else { text_muted() });
                        ui.label(RichText::new(&m.display_name).strong().size(12.5).color(text_primary()));
                        ui.label(RichText::new(&m.family).monospace().size(11.5).color(accent_cyan()));
                        ui.label(RichText::new(m.size_gb_string()).monospace().size(11.5).color(text_secondary()));
                        ui.horizontal(|ui| {
                            if m.supports_tools { theme::pill_badge(ui, "Tools", accent_indigo()); }
                            if m.supports_vision { theme::pill_badge(ui, "Vision", accent_emerald()); }
                            if m.is_gguf { theme::pill_badge(ui, "GGUF", accent_amber()); }
                        });
                        let lbl = if m.is_loaded { "Active" } else if m.local_path.is_some() { "⚡ Load / Switch" } else { "Select" };
                        if ui.add_enabled(switching_model.is_none() && !m.is_loaded, egui::Button::new(RichText::new(lbl).size(11.5).color(Color32::WHITE)).fill(if m.is_loaded { accent_emerald() } else { accent_indigo() })).clicked() {
                            action = Some(MonitorAction::SwitchModel(m.clone()));
                        }
                        ui.end_row();
                    }
                });
            }
        });

        ui.add_space(10.0);
        ui.columns(2, |cols| {
            cols[0].group(|ui| {
                ui.label(RichText::new("Storage Volumes").size(13.0).strong().color(text_primary()));
                ui.separator();
                for d in &sys.disks {
                    let frac = if d.total_gb > 0.0 { ((d.total_gb - d.available_gb).max(0.0) / d.total_gb) as f32 } else { 0.0 };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&d.mount_point).size(12.0).color(text_primary()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(format!("{:.1} GB free / {:.0} GB", d.available_gb, d.total_gb)).size(11.0).monospace().color(text_muted()));
                        });
                    });
                    theme::progress_bar(ui, frac, accent_cyan(), 7.0);
                    ui.add_space(4.0);
                }
            });
            cols[1].group(|ui| {
                ui.label(RichText::new("Colibri Engine Processes").size(13.0).strong().color(text_primary()));
                ui.separator();
                if sys.colibri_processes.is_empty() {
                    ui.label(RichText::new("No local Colibri process running.").size(12.0).color(text_muted()));
                } else {
                    for p in &sys.colibri_processes {
                        ui.horizontal(|ui| {
                            theme::status_dot(ui, accent_emerald(), true);
                            ui.label(RichText::new(format!("{} (PID {})", p.name, p.pid)).strong().size(12.0).color(text_primary()));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(format!("CPU {:.1}% · RAM {:.2} GB", p.cpu_percent, p.memory_mb / 1024.0)).monospace().size(11.5).color(accent_emerald()));
                            });
                        });
                    }
                }
            });
        });
    });

    action
}

fn kpi(ui: &mut Ui, label: &str, value: &str, sub: &str, accent: Color32) {
    theme::card_frame().show(ui, |ui| {
        ui.label(RichText::new(label).size(10.5).strong().color(text_muted()));
        ui.add_space(3.0);
        ui.label(RichText::new(value).size(18.0).strong().color(accent));
        ui.add_space(2.0);
        ui.label(RichText::new(sub).size(11.0).color(text_secondary()));
    });
}
