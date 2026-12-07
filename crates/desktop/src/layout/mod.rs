mod actions;
mod chrome;

pub(crate) use actions::make_run_settings;

use crate::app::{AsyncSharedState, ColibriAgentApp, MainTab};
use crate::inspector::render_right_inspector;
use crate::palette::render_command_palette;
use crate::sidebar::render_left_sidebar;
use crate::views::apps::{self, AppsAction};
use crate::views::browser;
use crate::views::chat;
use crate::views::editor::{self, IdeLeftPane};
use crate::views::logs;
use crate::views::memory;
use crate::views::mobile;
use crate::views::monitor::{self, MonitorAction};
use crate::views::screen::{self, ScreenViewAction};
use crate::views::settings::{self, SettingsAction};
use crate::views::skills;
use crate::views::team_board;
use crate::views::terminal;
use crate::views::theme::accent_indigo;
use actions::{
    handle_browser_action, handle_chat_action, handle_memory_action, handle_mobile_action,
    handle_skills_action, handle_team_board_action, handle_terminal_action,
};
use chrome::{render_bottom_hud, render_top_bar};
use colibri_ide_agent::{ChatSession, discover_installed_apps, launch_application};
use colibri_ide_runtime::monitor::SystemSnapshot;
use colibri_ide_runtime::skills::Skill;
use egui::Color32;
use std::collections::HashSet;
use std::time::Duration;

impl eframe::App for ColibriAgentApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::views::theme::sync_active_theme(ctx, self.gateway.theme_mode);
        self.browser_native_rect = None;
        if self.active_tab == MainTab::Browser {
            self.native_webview.ensure_attached(frame);
            self.native_webview.poll_state();
            if let Some((kind, tag)) = self.native_webview.take_menu_selection() {
                self.browser_cache.device.apply_menu_selection(kind, tag);
            }
            if let Some(p) = self.browser.current_page()
                && !p.final_url.is_empty()
                && p.final_url != self.native_webview.last_agent_synced_url
            {
                self.native_webview.last_agent_synced_url = p.final_url.clone();
                self.native_webview.navigate(&p.final_url);
            }
        }
        let sys = self.monitor.snapshot();
        let chats = self.fleet.snapshot_chats();
        let total_active: usize = chats.iter().map(ChatSession::active_agent_count).sum();
        let term_running = self.terminal.snapshot_tabs().iter().any(|t| t.running);

        let (switching_model, gateway_busy, pending_token) = {
            let mut st = self.shared.lock().unwrap();
            (
                st.switching_model.is_some(),
                st.gateway_busy,
                st.pending_gateway_token.take(),
            )
        };
        if let Some((prov, tok)) = pending_token {
            self.gateway.profile_mut(prov).api_key = tok;
            self.sync_gateway_fields();
        }

        if total_active > 0
            || term_running
            || self.browser.is_loading()
            || self.fleet.mobile().is_loading()
            || self.screen.config().live_sharing
            || self.active_tab == MainTab::Monitor
            || self.active_tab == MainTab::Browser
            || self.editor.has_pending_autosave()
            || switching_model
            || gateway_busy
        {
            ctx.request_repaint_after(Duration::from_millis(80));
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        self.tick_editor_background();
        handle_editor_shortcuts(self, ctx);
        handle_workspace_drag_and_drop(self, ctx);

        if !chats.iter().any(|c| c.id == self.selected_chat_id)
            && let Some(first) = chats.first()
        {
            self.selected_chat_id = first.id.clone();
        }

        let shared_snap = self.shared.lock().unwrap().clone();
        let active_chat = chats.iter().find(|c| c.id == self.selected_chat_id).cloned();
        let effective_skills = self.fleet.effective_skills_for_chat(&self.selected_chat_id);

        if self.editor.fullscreen {
            self.native_webview
                .sync_bounds(None, crate::views::theme::is_dark());
            let ws = self.workspace.clone();
            let (ed_act, exp_act) = editor::render_fullscreen_ide_view(
                ctx,
                &mut self.editor,
                &mut self.explorer,
                ws.as_deref(),
                total_active,
            );
            if let Some(act) = ed_act {
                self.handle_editor_action(act);
            }
            if let Some(act) = exp_act {
                self.handle_explorer_action(act);
            }
            render_command_palette(self, ctx, &chats, &shared_snap.selected_model_id);
            return;
        }

        render_top_bar(self, ctx, &sys, &shared_snap, total_active);
        render_bottom_hud(self, ctx, &sys, &effective_skills, total_active, chats.len());
        render_left_sidebar(self, ctx, &chats, &shared_snap.selected_model_id);
        render_right_inspector(self, ctx, &sys);
        render_central_stage(self, ctx, &sys, active_chat.as_ref(), &shared_snap, &effective_skills, total_active);
        render_command_palette(self, ctx, &chats, &shared_snap.selected_model_id);
        let overlay_open = self.cmd_palette_open || ctx.memory(|m| m.any_popup_open());
        let visible_rect = if overlay_open {
            None
        } else {
            self.browser_native_rect
        };
        self.native_webview
            .sync_bounds(visible_rect, crate::views::theme::is_dark());
    }
}

fn handle_workspace_drag_and_drop(app: &mut ColibriAgentApp, ctx: &egui::Context) {
    let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
    let attach_drop_mode = !app.editor.fullscreen && app.active_tab == MainTab::Agents;
    if hovering {
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("ws_drop_overlay"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let painter = ui.painter();
                painter.rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(15, 20, 36, 175));
                painter.rect_stroke(
                    screen.shrink(16.0),
                    12.0,
                    egui::Stroke::new(2.0_f32, accent_indigo()),
                    egui::StrokeKind::Inside,
                );
                let msg = if attach_drop_mode {
                    "📎 Drop images to attach to Chat  |  Drop code/folders to copy into Workspace".to_string()
                } else {
                    match &app.workspace {
                        Some(ws) => format!(
                            "📥 Drop files or folders to copy into `{}`",
                            ws.file_name().and_then(|n| n.to_str()).unwrap_or("workspace")
                        ),
                        None => "📂 Drop a folder to open as Workspace".to_string(),
                    }
                };
                painter.text(
                    screen.center(),
                    egui::Align2::CENTER_CENTER,
                    msg,
                    egui::FontId::proportional(19.0),
                    Color32::WHITE,
                );
            });
    }

    let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .filter_map(|f| f.path.clone())
            .collect()
    });
    if dropped.is_empty() {
        return;
    }
    let pointer_x = ctx.input(|i| i.pointer.hover_pos().map(|p| p.x)).unwrap_or(500.0);
    let over_chat_stage = attach_drop_mode && pointer_x > 280.0;
    if over_chat_stage {
        let is_img = |p: &std::path::Path| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"))
        };
        let (imgs, others): (Vec<_>, Vec<_>) = dropped.into_iter().partition(|p| p.is_file() && is_img(p));
        if !imgs.is_empty() {
            app.attach_files_to_prompt(&imgs);
        }
        if !others.is_empty() {
            if let Some(ws) = app.workspace.clone() {
                app.import_external_paths(&others, &ws);
            } else if let Some(first_dir) = others.iter().find(|p| p.is_dir()) {
                app.switch_workspace(first_dir.clone());
            } else {
                app.attach_files_to_prompt(&others);
            }
        }
    } else if let Some(ws) = app.workspace.clone() {
        app.import_external_paths(&dropped, &ws);
    } else if let Some(first_dir) = dropped.iter().find(|p| p.is_dir()) {
        app.switch_workspace(first_dir.clone());
    }
}

fn handle_editor_shortcuts(app: &mut ColibriAgentApp, ctx: &egui::Context) {
    if app.cmd_palette_open {
        return;
    }
    let (cmd_s, cmd_shift_e, cmd_shift_f, cmd_f, cmd_h, esc) = ctx.input(|i| {
        let m = i.modifiers;
        (
            m.command && i.key_pressed(egui::Key::S),
            m.command && m.shift && i.key_pressed(egui::Key::E),
            m.command && m.shift && i.key_pressed(egui::Key::F),
            m.command && !m.shift && !m.alt && i.key_pressed(egui::Key::F),
            (m.command && i.key_pressed(egui::Key::H))
                || (m.command && m.alt && i.key_pressed(egui::Key::F)),
            i.key_pressed(egui::Key::Escape),
        )
    });

    if cmd_s && app.editor.active_tab().is_some() {
        app.save_active_editor_file();
    }
    if cmd_shift_e {
        app.editor.fullscreen = !app.editor.fullscreen;
    }
    if cmd_shift_f {
        if app.editor.fullscreen {
            app.editor.ide_left_pane = IdeLeftPane::Search;
        } else {
            app.show_inspector = true;
            app.inspector_tab = crate::app::InspectorTab::FileViewer;
            app.editor.ws_search_open = true;
        }
        app.editor.focus_ws_search_next_frame = true;
    }
    let editor_visible = app.editor.fullscreen
        || (app.show_inspector
            && app.inspector_tab == crate::app::InspectorTab::FileViewer
            && app.editor.active_tab().is_some());
    if cmd_f && editor_visible {
        app.editor.find_open = true;
        app.editor.focus_find_next_frame = true;
    }
    if cmd_h && editor_visible {
        app.editor.find_open = true;
        app.editor.replace_open = true;
        app.editor.focus_find_next_frame = true;
    }
    if esc {
        if app.editor.find_open && app.editor.fullscreen {
            app.editor.find_open = false;
        } else if app.editor.fullscreen {
            app.editor.fullscreen = false;
        }
    }
}

fn render_central_stage(
    app: &mut ColibriAgentApp,
    ctx: &egui::Context,
    sys: &SystemSnapshot,
    active_chat: Option<&ChatSession>,
    shared: &AsyncSharedState,
    effective_skills: &[Skill],
    total_active: usize,
) {
    egui::CentralPanel::default().show(ctx, |ui| match app.active_tab {
        MainTab::Agents => {
            if let Some(chat_sess) = active_chat
                && let Some(cur) = chat_sess.selected_agent()
            {
                let chat_model_valid = !chat_sess.model_id.is_empty()
                    && (shared.models.is_empty()
                        || shared.models.iter().any(|m| m.id == chat_sess.model_id));
                let chat_model = if chat_model_valid {
                    chat_sess.model_id.as_str()
                } else {
                    shared.selected_model_id.as_str()
                };
                let ws = app.workspace.clone();
                let ws_files = app.workspace_files.clone();
                if let Some(act) = chat::render_chat_stage(
                    ui,
                    &chat_sess.id,
                    &chat_sess.title,
                    cur,
                    &app.fleet,
                    app.gateway.active_provider,
                    &shared.models,
                    effective_skills,
                    chat_model,
                    shared.switching_model.as_deref(),
                    &mut app.prompt_draft,
                    &mut app.prompt_attachments,
                    ws.as_deref(),
                    &ws_files,
                    &mut app.spawn_strategy,
                    &mut app.fixed_agent_count,
                    &mut app.max_auto_agents,
                    &mut app.attach_screen,
                    &mut app.web_research,
                    app.last_reasoning_mode,
                    app.screen.latest().is_some(),
                    sys.health.online,
                    sys.health.context_tokens,
                    sys.health.live_prompt_tokens,
                    shared.model_switch_error.as_deref(),
                ) {
                    handle_chat_action(app, chat_sess, cur, shared, effective_skills, act);
                }
            }
        }
        MainTab::TeamBoard => {
            if let Some(act) = team_board::render_team_board_view(ui, active_chat)
                && let Some(chat_sess) = active_chat
            {
                handle_team_board_action(app, chat_sess, shared, act);
            }
        }
        MainTab::Browser => {
            let ws = app.workspace.clone();
            let res = browser::render_browser_view(
                ui,
                &app.browser,
                &app.native_webview,
                &mut app.browser_cache,
                &mut app.browser_url,
                &mut app.browser_type_input,
                &mut app.browser_sub_tab,
                &mut app.browser_render_visual,
                &mut app.browser_api_method,
                &mut app.browser_api_body,
                ws.as_deref(),
            );
            app.browser_native_rect = res.native_rect;
            app.native_webview.set_zoom(res.page_zoom);
            app.native_webview.set_mobile_ua(res.mobile_ua);
            app.native_webview.set_throttling(res.throttle);
            if let Some(act) = res.action {
                handle_browser_action(app, act);
            }
        }
        MainTab::Terminal => {
            let bg_procs = app.fleet.processes().snapshot();
            if let Some(act) = terminal::render_terminal_view(
                ui,
                &app.terminal,
                &bg_procs,
                &mut app.selected_term_tab,
                &mut app.term_cmd_input,
                &mut app.term_history_cursor,
            ) {
                handle_terminal_action(app, act);
            }
        }
        MainTab::Skills => {
            let chat_title = active_chat.map(|c| c.title.as_str()).unwrap_or("Chat");
            let overridden: HashSet<String> = active_chat
                .map(|c| c.skill_overrides.keys().cloned().collect())
                .unwrap_or_default();
            let display_skills = if app.skill_edit_per_chat {
                effective_skills.to_vec()
            } else {
                app.skills.lock().unwrap().clone()
            };
            if let Some(act) = skills::render_skills_view(
                ui,
                &display_skills,
                &overridden,
                chat_title,
                &mut app.skill_edit_per_chat,
                &mut app.selected_skill_name,
                &mut app.skill_filter,
                &mut app.skill_draft,
            ) {
                handle_skills_action(app, &display_skills, act);
            }
        }
        MainTab::Memory => {
            let cps = app.fleet.list_chat_checkpoints(&app.selected_chat_id);
            if let Some(act) = memory::render_memory_view(
                ui,
                app.fleet.memory(),
                app.fleet.is_auto_learn_enabled(),
                app.workspace.as_deref(),
                &cps,
                &mut app.memory_query,
                &mut app.memory_new_kind,
                &mut app.memory_new_title,
                &mut app.memory_new_content,
            ) {
                handle_memory_action(app, act);
            }
        }
        MainTab::Mobile => {
            if let Some(act) = mobile::render_mobile_view(
                ui,
                app.fleet.mobile(),
                &mut app.mobile_cache,
                &mut app.mobile_type_input,
                &mut app.mobile_deeplink_input,
                &mut app.mobile_log_filter,
                &mut app.mobile_right_tab,
            ) {
                handle_mobile_action(app, act);
            }
        }
        MainTab::ScreenShare => {
            if let Some(ScreenViewAction::CaptureOnce) = screen::render_screen_share_view(
                ui,
                &app.screen,
                &mut app.screen_cache,
                &mut app.attach_screen,
            ) {
                let scr = app.screen.clone();
                app.rt.spawn(async move { let _ = scr.capture_once(None).await; });
            }
        }
        MainTab::Apps => {
            let ws_disp = app.workspace_or_fallback();
            if let Some(act) = apps::render_apps_view(
                ui,
                &shared.installed_apps,
                &mut app.app_filter,
                &mut app.quick_cmd,
                &shared.quick_cmd_output,
                &ws_disp,
                sys,
            ) {
                match act {
                    AppsAction::RefreshApps => app.shared.lock().unwrap().installed_apps = discover_installed_apps(),
                    AppsAction::LaunchApp { app: name, target } => {
                        let logs = app.logs.clone();
                        app.rt.spawn(async move {
                            match launch_application(&name, target.as_deref()).await {
                                Ok(m) => logs.info("apps", m),
                                Err(e) => logs.error("apps", e),
                            }
                        });
                    }
                    AppsAction::RunQuickCommand(cmd) => app.run_quick_command(cmd),
                    AppsAction::AskAgentWithApp(name) => {
                        app.prompt_draft = format!("Using `{name}` (`open_app` / `ui_tree` / `mouse_click` / `keyboard_type`), help me with: ");
                        app.active_tab = MainTab::Agents;
                    }
                }
            }
        }
        MainTab::Monitor => {
            if let Some(act) = monitor::render_monitor_view(
                ui,
                sys,
                &shared.models,
                &mut app.backend_url,
                &mut app.api_key,
                &mut app.kv_slots,
                &mut app.ctx_len,
                &mut app.gpu_mode,
                shared.switching_model.as_deref(),
                total_active,
            ) {
                match act {
                    MonitorAction::RefreshNow => {
                        app.sync_monitor_edits_to_gateway();
                        app.apply_gateway_and_probe(false, true);
                    }
                    MonitorAction::SwitchModel(m) => app.trigger_select_or_switch_model(m),
                    MonitorAction::AddModelDir => {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            if !app.extra_model_dirs.contains(&dir) {
                                app.extra_model_dirs.push(dir);
                            }
                            app.sync_monitor_edits_to_gateway();
                            app.trigger_refresh_models();
                        }
                    }
                }
            }
        }
        MainTab::Settings => {
            let settings_path = app.settings_path.clone();
            if let Some(act) = settings::render_settings_view(
                ui,
                &mut app.gateway,
                sys,
                &shared.models,
                &shared.selected_model_id,
                &mut app.settings_show_token,
                shared.gateway_status_note.as_deref(),
                shared.gateway_busy,
                &shared.claude_cli_auth,
                &settings_path,
            ) {
                match act {
                    SettingsAction::SelectProvider(p) => app.select_gateway_provider(p),
                    SettingsAction::SetClaudeAuthMode(mode) => app.set_claude_auth_mode(mode),
                    SettingsAction::ClaudeCodeLogin => app.start_claude_code_login(),
                    SettingsAction::ClaudeCodeLogout => app.logout_claude_code(),
                    SettingsAction::ClaudeCodeCheckStatus => app.apply_gateway_and_probe(true, false),
                    SettingsAction::SetTheme(mode) => {
                        app.gateway.theme_mode = mode;
                        let _ = app.gateway.save_to_disk(&app.settings_path);
                        crate::views::theme::sync_active_theme(ctx, mode);
                    }
                    SettingsAction::SaveAndTest | SettingsAction::RefreshModels => {
                        app.apply_gateway_and_probe(true, true);
                    }
                    SettingsAction::LoadEnv => app.load_env_token_and_probe(),
                    SettingsAction::SelectModel(m) => app.trigger_select_or_switch_model(m),
                    SettingsAction::ApplyCustomModel(custom_id) => {
                        app.gateway.active_profile_mut().preferred_model = custom_id.clone();
                        app.sync_gateway_fields();
                        let _ = app.gateway.save_to_disk(&app.settings_path);
                        app.fleet.set_chat_model_id(&app.selected_chat_id, &custom_id);
                        app.shared.lock().unwrap().selected_model_id = custom_id;
                    }
                    SettingsAction::AddModelDir => {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            if !app.gateway.extra_model_dirs.contains(&dir) {
                                app.gateway.extra_model_dirs.push(dir);
                            }
                            app.apply_gateway_and_probe(false, false);
                        }
                    }
                    SettingsAction::RemoveModelDir(idx) => {
                        if idx < app.gateway.extra_model_dirs.len() {
                            app.gateway.extra_model_dirs.remove(idx);
                            app.apply_gateway_and_probe(false, false);
                        }
                    }
                }
            }
        }
        MainTab::Logs => {
            logs::render_logs_view(
                ui,
                &app.logs,
                &mut app.log_min_level,
                &mut app.log_source_filter,
                &mut app.log_search,
                &mut app.log_auto_scroll,
            );
        }
    });
}

