use crate::app::{ColibriAgentApp, MainTab};
use crate::views::theme::{accent_cyan, accent_indigo, accent_rose, bg_card, text_muted, text_primary};
use colibri_ide_agent::ChatSession;
use egui::{Color32, CornerRadius, RichText, Stroke};

/// Renders the `Cmd+K` / `Ctrl+K` Command Palette overlay for fast keyboard navigation.
pub fn render_command_palette(
    app: &mut ColibriAgentApp,
    ctx: &egui::Context,
    chats: &[ChatSession],
    current_model_id: &str,
) {
    if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::K)) {
        app.cmd_palette_open = !app.cmd_palette_open;
        app.cmd_palette_query.clear();
    }
    if !app.cmd_palette_open {
        return;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.cmd_palette_open = false;
        return;
    }

    let mut close = false;
    let mut pick_ws = false;
    let mut switch_chat: Option<String> = None;

    egui::Window::new("⚡ Command Palette (Cmd+K)")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 72.0))
        .default_width(480.0)
        .min_width(440.0)
        .frame(
            egui::Frame::window(&ctx.style())
                .fill(bg_card())
                .stroke(Stroke::new(1.5_f32, accent_indigo()))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin::same(12)),
        )
        .show(ctx, |ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut app.cmd_palette_query)
                    .desired_width(f32::INFINITY)
                    .hint_text("Type a command, tab, or chat name..."),
            );
            resp.request_focus();
            ui.add_space(6.0);
            let q = app.cmd_palette_query.trim().to_lowercase();

            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                let cmds: &[(&str, &str)] = &[
                    ("new_chat", "💬 New Chat"),
                    ("select_ws", "📂 Select Workspace Folder..."),
                    ("focus_ide", "⤢ Toggle Fullscreen IDE Focus (Cmd+Shift+E)"),
                    ("ws_search", "🔎 Search & Replace in Workspace (Cmd+Shift+F)"),
                    ("save_file", "💾 Save Active File (Cmd+S)"),
                    ("reindex", "🧠 Reindex Hybrid Vector Memory & Repo Map"),
                    ("sound", "🔊 Toggle Sound Notifications"),
                    ("estop", "🛑 Toggle Emergency Computer-Use Kill-Switch"),
                    ("tab_agents", "🤖 Go to Chats"),
                    ("tab_team", "🏢 Go to Company Team Board (Kanban & Departments)"),
                    ("tab_git", "🌿 Open Git Source Control & AI Commit"),
                    ("tab_browser", "🌐 Go to Interactive CDP Browser"),
                    ("tab_terminal", "💻 Go to Terminal & Debugger"),
                    ("tab_skills", "✨ Go to Skills Manager"),
                    ("tab_memory", "🧠 Go to Memory & Checkpoints"),
                    ("tab_mobile", "📱 Go to Mobile Simulator & Emulator"),
                    ("tab_screen", "🖥 Go to Screen Share"),
                    ("tab_monitor", "📊 Go to System Monitor"),
                    ("tab_settings", "⚙ Open LLM Gateway & Provider Settings"),
                ];
                for &(id, label) in cmds {
                    if !q.is_empty() && !label.to_lowercase().contains(&q) && !id.contains(&q) {
                        continue;
                    }
                    if ui.selectable_label(false, RichText::new(label).size(12.5).color(text_primary())).clicked() {
                        match id {
                            "new_chat" => {
                                let ws = app.workspace.clone();
                                app.start_new_chat(ws, current_model_id.to_string());
                            }
                            "select_ws" => pick_ws = true,
                            "focus_ide" => app.editor.fullscreen = !app.editor.fullscreen,
                            "ws_search" => {
                                app.editor.fullscreen = true;
                                app.editor.ide_left_pane = crate::views::editor::IdeLeftPane::Search;
                                app.editor.focus_ws_search_next_frame = true;
                            }
                            "save_file" => app.save_active_editor_file(),
                            "reindex" => {
                                if let Some(ws) = app.workspace.clone() {
                                    let mem = app.fleet.memory().clone();
                                    app.rt.spawn_blocking(move || { mem.reindex_workspace(&ws); });
                                }
                            }
                            "sound" => {
                                let on = app.fleet.audio().is_enabled();
                                app.fleet.audio().set_enabled(!on);
                            }
                            "estop" => {
                                if app.fleet.input().is_emergency_stopped() {
                                    app.fleet.input().reset_emergency_stop();
                                } else {
                                    app.fleet.input().trigger_emergency_stop();
                                }
                            }
                            "tab_agents" => app.active_tab = MainTab::Agents,
                            "tab_team" => app.active_tab = MainTab::TeamBoard,
                            "tab_git" => {
                                app.show_inspector = true;
                                app.inspector_tab = crate::app::InspectorTab::Git;
                                app.refresh_git_status();
                            }
                            "tab_browser" => app.active_tab = MainTab::Browser,
                            "tab_terminal" => app.active_tab = MainTab::Terminal,
                            "tab_skills" => app.active_tab = MainTab::Skills,
                            "tab_memory" => app.active_tab = MainTab::Memory,
                            "tab_mobile" => app.active_tab = MainTab::Mobile,
                            "tab_screen" => app.active_tab = MainTab::ScreenShare,
                            "tab_monitor" => app.active_tab = MainTab::Monitor,
                            "tab_settings" => app.active_tab = MainTab::Settings,
                            _ => {}
                        }
                        close = true;
                    }
                }

                ui.separator();
                ui.label(RichText::new("Switch Chat").size(10.5).color(text_muted()));
                for c in chats {
                    if !q.is_empty() && !c.title.to_lowercase().contains(&q) {
                        continue;
                    }
                    if ui
                        .selectable_label(
                            c.id == app.selected_chat_id,
                            RichText::new(format!("💬 {}  ({})", c.title, c.workspace_label())).size(12.0).color(accent_cyan()),
                        )
                        .clicked()
                    {
                        switch_chat = Some(c.id.clone());
                        app.active_tab = MainTab::Agents;
                        close = true;
                    }
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Esc to close").size(10.5).color(text_muted()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new("Close").color(Color32::WHITE)).fill(accent_rose())).clicked() {
                        close = true;
                    }
                });
            });
        });

    if close {
        app.cmd_palette_open = false;
    }
    if pick_ws && let Some(picked) = rfd::FileDialog::new().pick_folder() {
        app.switch_workspace(picked);
    }
    if let Some(cid) = switch_chat {
        app.switch_to_chat(cid);
    }
}
