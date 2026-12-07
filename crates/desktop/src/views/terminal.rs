use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, bg_elevated,
    text_muted, text_primary, text_secondary,
};
use colibri_ide_core::truncate_str;
use colibri_ide_runtime::process::BackgroundProcessInfo;
use colibri_ide_runtime::terminal::{TermLineKind, TerminalManager};
use egui::{Color32, RichText, Ui};

pub enum TerminalAction {
    RunCommand { tab_id: String, command: String },
    NewTab,
    StopTab(String),
    ClearTab(String),
    RefreshDiagnostics,
    OpenPortInBrowser(u16),
    KillPid(u32),
    StopBgProcess(String),
    SendOutputToAgent(String),
}

pub fn render_terminal_view(
    ui: &mut Ui,
    term: &TerminalManager,
    bg_procs: &[BackgroundProcessInfo],
    selected_tab_id: &mut String,
    cmd_input: &mut String,
    history_cursor: &mut Option<usize>,
) -> Option<TerminalAction> {
    let mut action = None;
    let tabs = term.snapshot_tabs();
    let ports = term.snapshot_ports();
    let toolchains = term.snapshot_toolchains();

    if !tabs.iter().any(|t| t.id == *selected_tab_id)
        && let Some(first) = tabs.first()
    {
        *selected_tab_id = first.id.clone();
    }
    let current = tabs.iter().find(|t| t.id == *selected_tab_id).cloned();

    theme::card_frame().show(ui, |ui| {
        // Row 1: Shell tabs + toolbar actions (all cleanly wrapped — zero collisions)
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("💻 TERMINAL & DEBUGGER").size(13.5).strong().color(accent_cyan()));
            ui.separator();
            for t in &tabs {
                let active = t.id == *selected_tab_id;
                let lbl = if t.running { format!("● {}", t.title) } else { t.title.clone() };
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(lbl)
                                .size(11.5)
                                .color(if active { Color32::WHITE } else { text_secondary() }),
                        )
                        .fill(if active { accent_indigo() } else { bg_elevated() }),
                    )
                    .clicked()
                {
                    *selected_tab_id = t.id.clone();
                    *history_cursor = None;
                }
            }
            if ui.small_button("+ Shell").clicked() {
                action = Some(TerminalAction::NewTab);
            }
            ui.separator();
            if let Some(ref cur) = current {
                if cur.running
                    && ui
                        .add(egui::Button::new(RichText::new("⏹ Kill").color(Color32::WHITE)).fill(accent_rose()))
                        .clicked()
                {
                    action = Some(TerminalAction::StopTab(cur.id.clone()));
                }
                if ui.small_button("Clear").clicked() {
                    action = Some(TerminalAction::ClearTab(cur.id.clone()));
                }
                if !cur.lines.is_empty() && ui.small_button("🤖 Debug with Agent").clicked() {
                    let tail = cur
                        .lines
                        .iter()
                        .rev()
                        .take(60)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .map(|l| l.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    action = Some(TerminalAction::SendOutputToAgent(tail));
                }
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("↻ Scan Ports & Toolchains").size(11.0).color(Color32::WHITE))
                        .fill(accent_indigo()),
                )
                .clicked()
            {
                action = Some(TerminalAction::RefreshDiagnostics);
            }
        });

        // Row 2: Quick Debug commands
        if let Some(ref cur) = current {
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Quick Debug:").size(11.0).color(text_muted()));
                for (label, cmd) in [
                    ("git status", "git status -sb && git log --oneline -5"),
                    ("git diff", "git diff --stat"),
                    ("cargo check", "cargo check"),
                    ("cargo test", "cargo test"),
                    ("env", "env | sort"),
                    ("ls -la", "pwd && ls -la"),
                ] {
                    if ui.small_button(label).clicked() {
                        action = Some(TerminalAction::RunCommand {
                            tab_id: cur.id.clone(),
                            command: cmd.to_string(),
                        });
                    }
                }
            });
        }
    });

    ui.add_space(8.0);
    let total_w = ui.available_width().max(480.0);
    let diag_w = (total_w * 0.34).clamp(220.0, 380.0);
    let term_w = (total_w - diag_w - 12.0).max(260.0);
    let avail_h = ui.available_height().max(260.0);

    ui.horizontal_top(|ui| {
        // Left column: STRICTLY top-down layout so cwd -> terminal output -> `$ command input` stack cleanly!
        ui.allocate_ui_with_layout(
            egui::vec2(term_w, avail_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                if let Some(ref cur) = current {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("cwd: {}", cur.cwd.display()))
                                .size(11.0)
                                .monospace()
                                .color(text_muted()),
                        );
                        if let Some(code) = cur.last_exit_code {
                            theme::pill_badge(
                                ui,
                                &format!("exit {code} · {}ms", cur.last_duration_ms.unwrap_or(0)),
                                if code == 0 { accent_emerald() } else { accent_rose() },
                            );
                        }
                        if cur.running {
                            ui.spinner();
                        }
                    });
                    ui.add_space(4.0);

                    let out_h = (avail_h - 74.0).max(140.0);
                    theme::code_frame().show(ui, |ui| {
                        ui.set_width((term_w - 20.0).max(220.0));
                        egui::ScrollArea::vertical()
                            .id_salt(("term_out", &cur.id))
                            .max_height(out_h)
                            .stick_to_bottom(true)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if cur.lines.is_empty() {
                                    ui.label(
                                        RichText::new(
                                            "Non-blocking zsh (-f) shell ready. Type any command below and press Enter.",
                                        )
                                        .size(11.5)
                                        .color(text_muted()),
                                    );
                                } else {
                                    for line in &cur.lines {
                                        let color = match line.kind {
                                            TermLineKind::Command => accent_cyan(),
                                            TermLineKind::Stdout => text_primary(),
                                            TermLineKind::Stderr => accent_rose(),
                                            TermLineKind::Meta => accent_amber(),
                                        };
                                        ui.label(RichText::new(&line.text).monospace().size(11.5).color(color));
                                    }
                                }
                            });
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("$").strong().monospace().size(13.0).color(accent_emerald()));
                        let iw = (term_w - 108.0).max(140.0);
                        let resp = ui.add(
                            egui::TextEdit::singleline(cmd_input)
                                .desired_width(iw)
                                .font(egui::TextStyle::Monospace)
                                .hint_text("Type shell command (supports cd, pipes, git, cargo...)"),
                        );
                        if resp.has_focus() {
                            if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) && !cur.history.is_empty() {
                                let next = match *history_cursor {
                                    None => cur.history.len() - 1,
                                    Some(idx) => idx.saturating_sub(1),
                                };
                                *history_cursor = Some(next);
                                *cmd_input = cur.history[next].clone();
                            } else if ui.input(|i| i.key_pressed(egui::Key::ArrowDown))
                                && let Some(idx) = *history_cursor
                            {
                                if idx + 1 < cur.history.len() {
                                    *history_cursor = Some(idx + 1);
                                    *cmd_input = cur.history[idx + 1].clone();
                                } else {
                                    *history_cursor = None;
                                    cmd_input.clear();
                                }
                            }
                        }
                        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if (ui.add(egui::Button::new(RichText::new("▶ Run").color(Color32::WHITE)).fill(accent_indigo())).clicked()
                            || enter)
                            && !cmd_input.trim().is_empty()
                        {
                            let cmd = std::mem::take(cmd_input);
                            *history_cursor = None;
                            action = Some(TerminalAction::RunCommand {
                                tab_id: cur.id.clone(),
                                command: cmd,
                            });
                            resp.request_focus();
                        }
                    });
                }
            },
        );

        ui.add_space(8.0);

        // Right column: STRICTLY top-down Debugger Diagnostics (Ports + Toolchains + Background Processes)
        ui.allocate_ui_with_layout(
            egui::vec2(diag_w, avail_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                theme::card_frame().show(ui, |ui| {
                    ui.set_width((diag_w - 20.0).max(180.0));
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("🔌 Listening Ports ({})", ports.len()))
                                .strong()
                                .size(12.0)
                                .color(accent_emerald()),
                        );
                    });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("term_ports")
                        .auto_shrink([false, false])
                        .max_height((avail_h * 0.30).max(90.0))
                        .show(ui, |ui| {
                            if ports.is_empty() {
                                ui.label(
                                    RichText::new("No ports scanned yet — click 'Scan Ports & Toolchains'.")
                                        .size(11.0)
                                        .color(text_muted()),
                                );
                            } else {
                                for p in &ports {
                                    ui.horizontal_wrapped(|ui| {
                                        theme::pill_badge(ui, &format!(":{}", p.port), accent_cyan());
                                        ui.label(
                                            RichText::new(format!("{} ({})", truncate_str(&p.command, 14), p.pid))
                                                .size(11.0)
                                                .monospace(),
                                        );
                                        if ui.small_button("🌐").on_hover_text("Open in Browser").clicked() {
                                            action = Some(TerminalAction::OpenPortInBrowser(p.port));
                                        }
                                        if ui.small_button("×").on_hover_text("Kill PID").clicked() {
                                            action = Some(TerminalAction::KillPid(p.pid));
                                        }
                                    });
                                }
                            }
                        });

                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("🛠 Toolchains ({})", toolchains.len()))
                            .strong()
                            .size(12.0)
                            .color(accent_amber()),
                    );
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("term_tcs")
                        .auto_shrink([false, false])
                        .max_height((avail_h * 0.28).max(80.0))
                        .show(ui, |ui| {
                            if toolchains.is_empty() {
                                ui.label(RichText::new("Scanning toolchains...").size(11.0).color(text_muted()));
                            } else {
                                for tc in &toolchains {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(if tc.available { "●" } else { "○" })
                                                .color(if tc.available { accent_emerald() } else { text_muted() }),
                                        );
                                        ui.label(RichText::new(&tc.name).strong().monospace().size(11.0));
                                        ui.label(
                                            RichText::new(truncate_str(&tc.version, 26))
                                                .size(10.0)
                                                .color(text_secondary()),
                                        );
                                    });
                                }
                            }
                        });

                    ui.add_space(6.0);
                    let active_bg = bg_procs.iter().filter(|p| p.running).count();
                    ui.label(
                        RichText::new(format!("⚙ Background Daemons ({active_bg} live / {})", bg_procs.len()))
                            .strong()
                            .size(12.0)
                            .color(accent_indigo()),
                    );
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("term_bg")
                        .auto_shrink([false, false])
                        .max_height((avail_h * 0.24).max(70.0))
                        .show(ui, |ui| {
                            if bg_procs.is_empty() {
                                ui.label(
                                    RichText::new("No background servers started via `start_process`.")
                                        .size(10.5)
                                        .color(text_muted()),
                                );
                            } else {
                                for bp in bg_procs {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(if bp.running { "●" } else { "○" })
                                                .color(if bp.running { accent_emerald() } else { text_muted() }),
                                        );
                                        ui.label(
                                            RichText::new(truncate_str(&bp.command, 26))
                                                .monospace()
                                                .size(10.5),
                                        );
                                        if bp.running && ui.small_button("⏹").clicked() {
                                            action = Some(TerminalAction::StopBgProcess(bp.id.clone()));
                                        }
                                    });
                                }
                            }
                        });
                });
            },
        );
    });

    action
}
