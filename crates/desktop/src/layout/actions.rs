//! UI action handlers dispatching user interactions from Chat, Browser, Terminal, Skills, Memory, and Mobile views.

use crate::app::{AsyncSharedState, ColibriAgentApp, MainTab};
use crate::views::browser::BrowserAction;
use crate::views::chat::ChatAction;
use crate::views::memory::MemoryAction;
use crate::views::mobile::MobileAction;
use crate::views::skills::SkillsAction;
use crate::views::team_board::TeamBoardAction;
use crate::views::terminal::TerminalAction;
use colibri_ide_agent::{AgentSession, ChatSession, ExecutionPolicy, RunSettings};
use colibri_ide_core::ThinkingMode;
use colibri_ide_runtime::skills::{ChatSkillOverride, Skill, sanitize_skill_name, save_skill_to_disk};
use std::time::Duration;

pub(super) fn handle_chat_action(
    app: &mut ColibriAgentApp,
    chat_sess: &ChatSession,
    cur: &AgentSession,
    shared: &AsyncSharedState,
    effective_skills: &[Skill],
    act: ChatAction,
) {
    match act {
        ChatAction::SendPrompt => {
            let eff_key = app.gateway.effective_api_key();
            if app.gateway.active_provider == colibri_ide_core::LlmProvider::AnthropicClaude
                && app.gateway.claude_auth_mode == colibri_ide_core::ClaudeAuthMode::ClaudeCodeSubscription
                && !shared.claude_cli_auth.logged_in
            {
                app.fleet.push_chat_notice(
                    &chat_sess.id,
                    "Claude Code subscription is not signed in. Open Settings and click 'Login with Claude Code' (or switch to Anthropic API Key).".to_string(),
                    true,
                );
                return;
            }
            if app.gateway.active_provider.requires_api_key() && eff_key.trim().is_empty() {
                app.fleet.push_chat_notice(
                    &chat_sess.id,
                    format!(
                        "{} token is missing. Open Settings, enter a valid token, and click Save & Test Connection.",
                        app.gateway.active_provider.label()
                    ),
                    true,
                );
                return;
            }
            let mut prompt = std::mem::take(&mut app.prompt_draft);
            let attachments = std::mem::take(&mut app.prompt_attachments);
            if prompt.trim().is_empty() && !attachments.is_empty() {
                prompt = "Analyze the attached file(s)/image(s) and help me with them.".to_string();
            }
            let mut settings = make_run_settings(app, chat_sess, shared);
            settings.attachments = attachments;
            if let Some(ref focused_id) = chat_sess.focused_agent_id {
                // Focused on a specific agent: instruct that agent directly (it will auto-delegate if task doesn't match its role!)
                app.fleet.send_user_message(
                    app.rt.handle(),
                    chat_sess.id.clone(),
                    focused_id.clone(),
                    prompt,
                    settings,
                );
            } else {
                // General Chat: system orchestrates & distributes tasks across relevant agents
                app.fleet.dispatch_goal(
                    app.rt.handle(),
                    chat_sess.id.clone(),
                    cur.id.clone(),
                    prompt,
                    app.spawn_strategy,
                    app.fixed_agent_count,
                    cur.thinking_mode,
                    cur.policy,
                    settings,
                );
            }
        }
        ChatAction::PickAttachments => {
            if let Some(files) = rfd::FileDialog::new().pick_files() {
                app.attach_files_to_prompt(&files);
            }
        }
        ChatAction::FocusGeneralChat => app.fleet.focus_general_chat(&chat_sess.id),
        ChatAction::FocusAgent(aid) => app.fleet.select_agent_in_chat(&chat_sess.id, &aid),
        ChatAction::EnqueuePrompt => {
            let mut prompt = std::mem::take(&mut app.prompt_draft);
            let attachments = std::mem::take(&mut app.prompt_attachments);
            if prompt.trim().is_empty() && !attachments.is_empty() {
                prompt = "Analyze the attached file(s)/image(s) and help me with them.".to_string();
            }
            app.fleet.enqueue_task_with_attachments(
                &chat_sess.id,
                cur.id.clone(),
                prompt,
                app.spawn_strategy,
                app.fixed_agent_count,
                cur.thinking_mode,
                cur.policy,
                attachments,
            );
        }
        ChatAction::AnswerQuestion { question_id, answer } => {
            let settings = make_run_settings(app, chat_sess, shared);
            let _ = app
                .fleet
                .answer_question(app.rt.handle(), &chat_sess.id, &question_id, answer, settings);
        }
        ChatAction::EditLastUserMessage(new_text) => {
            let settings = make_run_settings(app, chat_sess, shared);
            app.fleet
                .edit_last_user_message(app.rt.handle(), &chat_sess.id, new_text, settings);
        }
        ChatAction::ResumeAgent(id) => {
            let settings = make_run_settings(app, chat_sess, shared);
            app.fleet.resume_agent(app.rt.handle(), chat_sess.id.clone(), id, settings);
        }
        ChatAction::RunQueuedTaskNow(tid) => {
            let settings = make_run_settings(app, chat_sess, shared);
            app.fleet.run_queued_task_now(app.rt.handle(), &chat_sess.id, &tid, settings);
        }
        ChatAction::RemoveQueuedTask(tid) => {
            app.fleet.remove_queued_task(&chat_sess.id, &tid);
        }
        ChatAction::StopAgent(id) => app.fleet.stop_agent(&chat_sess.id, &id),
        ChatAction::ClearAgent(id) => app.fleet.clear_agent(&chat_sess.id, &id),
        ChatAction::SelectModel(m) => app.trigger_select_or_switch_model(m),
        ChatAction::RefreshModels => app.trigger_refresh_models(),
        ChatAction::SetThinking(mode) => {
            if mode != ThinkingMode::Off {
                app.last_reasoning_mode = mode;
            }
            if chat_sess.is_general_view() {
                app.fleet.set_chat_thinking_all(&chat_sess.id, mode);
            } else {
                app.fleet.set_agent_thinking(&chat_sess.id, &cur.id, mode);
            }
        }
        ChatAction::SetPolicy(p) => {
            if chat_sess.is_general_view() {
                app.fleet.set_chat_policy_all(&chat_sess.id, p);
            } else {
                app.fleet.set_agent_policy(&chat_sess.id, &cur.id, p);
            }
        }
        ChatAction::OpenFileInInspector(p) => app.open_file_in_inspector(p),
        ChatAction::OpenUrlInBrowser(url) => {
            app.browser_url = url.clone();
            app.browser_sub_tab = crate::views::browser::BrowserSubTab::Visual;
            app.active_tab = MainTab::Browser;
            if app.native_webview.is_attached() || crate::views::browser::NativeWebView::is_supported() {
                app.native_webview.last_agent_synced_url = url.clone();
                app.native_webview.navigate(&url);
                if url.starts_with("http://") || url.starts_with("https://") {
                    let b = app.browser.clone();
                    app.rt.spawn(async move {
                        let _ = b.navigate(&url, false, true).await;
                    });
                }
            } else {
                let already_loaded = app
                    .browser
                    .current_page()
                    .is_some_and(|p| p.url == url && p.screenshot.is_some());
                if !already_loaded {
                    let (b, vis) = (app.browser.clone(), app.browser_render_visual);
                    app.rt.spawn(async move {
                        let _ = b.navigate(&url, vis, true).await;
                    });
                }
            }
        }
        ChatAction::CaptureScreenNow => {
            let scr = app.screen.clone();
            app.rt.spawn(async move { let _ = scr.capture_once(None).await; });
        }
        ChatAction::ToggleChatSkill(name) => {
            if let Some(sk) = effective_skills.iter().find(|s| s.name == name) {
                app.fleet.set_chat_skill_override(
                    &chat_sess.id,
                    name,
                    ChatSkillOverride {
                        enabled: !sk.enabled,
                        pinned: sk.pinned,
                        strict: sk.strict,
                    },
                );
            }
        }
        ChatAction::SetAllChatSkills(enabled) => {
            for sk in effective_skills {
                app.fleet.set_chat_skill_override(
                    &chat_sess.id,
                    sk.name.clone(),
                    ChatSkillOverride {
                        enabled,
                        pinned: sk.pinned,
                        strict: sk.strict,
                    },
                );
            }
        }
        ChatAction::ResetChatSkills => app.fleet.clear_chat_skill_overrides(&chat_sess.id),
        ChatAction::OpenSkillsTab => {
            app.skill_edit_per_chat = true;
            app.active_tab = MainTab::Skills;
        }
        ChatAction::CompactContext(aid) => {
            let _ = app.fleet.compact_agent_context(&chat_sess.id, &aid, 14_000);
        }
        ChatAction::TogglePlanMode => {
            app.fleet.set_chat_plan_mode(&chat_sess.id, !chat_sess.workflow.plan_mode);
        }
        ChatAction::ApprovePlan => {
            app.fleet.approve_chat_plan(&chat_sess.id);
            let settings = make_run_settings(app, chat_sess, shared);
            app.fleet.send_user_message(
                app.rt.handle(),
                chat_sess.id.clone(),
                cur.id.clone(),
                "Plan approved. Proceed with implementation step by step and verify with tests.".to_string(),
                settings,
            );
        }
        ChatAction::StartRenameChat => {
            app.renaming_chat_id = Some(chat_sess.id.clone());
            app.rename_chat_draft = chat_sess.title.clone();
        }
    }
}

pub(crate) fn make_run_settings(app: &ColibriAgentApp, chat_sess: &ChatSession, shared: &AsyncSharedState) -> RunSettings {
    let provider = app.gateway.active_provider;
    let prof = app.gateway.active_profile();
    let chat_model_valid = !chat_sess.model_id.is_empty()
        && (shared.models.is_empty() || shared.models.iter().any(|m| m.id == chat_sess.model_id));
    let model_id = if chat_model_valid {
        chat_sess.model_id.clone()
    } else if !shared.selected_model_id.is_empty() {
        shared.selected_model_id.clone()
    } else if !prof.preferred_model.is_empty() {
        prof.preferred_model.clone()
    } else {
        "default".to_string()
    };
    let vision = shared.models.iter().find(|m| m.id == model_id).is_some_and(|m| m.supports_vision);
    RunSettings {
        provider,
        base_url: prof.base_url,
        api_key: app.gateway.effective_api_key(),
        model_id,
        model_supports_vision: vision,
        workspace: chat_sess.workspace_or_fallback(),
        temperature: app.gateway.temperature,
        max_tokens: None,
        attach_screen: app.attach_screen,
        web_research: app.web_research,
        max_auto_agents: app.max_auto_agents,
        attachments: Vec::new(),
    }
}

pub(super) fn handle_team_board_action(
    app: &mut ColibriAgentApp,
    chat_sess: &ChatSession,
    shared: &AsyncSharedState,
    act: TeamBoardAction,
) {
    match act {
        TeamBoardAction::FocusAgent(aid) => {
            app.fleet.select_agent_in_chat(&chat_sess.id, &aid);
            app.active_tab = MainTab::Agents;
        }
        TeamBoardAction::FocusGeneralChat => {
            app.fleet.focus_general_chat(&chat_sess.id);
            app.active_tab = MainTab::Agents;
        }
        TeamBoardAction::RecruitSpecialist(role) => {
            if let Some((aid, _, _)) = app.fleet.ensure_specialist_in_chat(
                &chat_sess.id,
                None,
                &role,
                ThinkingMode::Medium,
                ExecutionPolicy::Auto,
            ) {
                app.fleet.select_agent_in_chat(&chat_sess.id, &aid);
            }
        }
        TeamBoardAction::ReassignAgent { agent_id, target_role } => {
            let settings = make_run_settings(app, chat_sess, shared);
            let _ = app.fleet.reassign_agent_task(
                app.rt.handle(),
                &chat_sess.id,
                &agent_id,
                &target_role,
                settings,
            );
        }
        TeamBoardAction::SetDepartmentThinking { department, mode } => {
            app.fleet
                .set_department_thinking(&chat_sess.id, department, mode);
        }
    }
}

pub(super) fn handle_browser_action(app: &mut ColibriAgentApp, act: BrowserAction) {
    match act {
        BrowserAction::Navigate { url, visual, push_history } => {
            let norm = crate::views::browser::normalize_browser_url(&url);
            if app.native_webview.is_attached() {
                app.native_webview.last_agent_synced_url = norm.clone();
                app.native_webview.navigate(&norm);
                // Keep DOM/Source/Network tabs populated via lightweight non-CDP HTTP fetch
                if norm.starts_with("http://") || norm.starts_with("https://") {
                    let b = app.browser.clone();
                    app.rt.spawn(async move {
                        let _ = b.navigate(&norm, false, push_history).await;
                    });
                }
            } else {
                let b = app.browser.clone();
                app.rt.spawn(async move { let _ = b.navigate(&norm, visual, push_history).await; });
            }
        }
        BrowserAction::GoBack => {
            if app.native_webview.is_attached() {
                app.native_webview.go_back();
            } else if let Some(url) = app.browser.back_url() {
                app.browser_url = url.clone();
                let (b, vis) = (app.browser.clone(), app.browser_render_visual);
                app.rt.spawn(async move { let _ = b.navigate(&url, vis, false).await; });
            }
        }
        BrowserAction::GoForward => {
            if app.native_webview.is_attached() {
                app.native_webview.go_forward();
            } else if let Some(url) = app.browser.forward_url() {
                app.browser_url = url.clone();
                let (b, vis) = (app.browser.clone(), app.browser_render_visual);
                app.rt.spawn(async move { let _ = b.navigate(&url, vis, false).await; });
            }
        }
        BrowserAction::Reload => {
            if app.native_webview.is_attached() {
                app.native_webview.reload();
            }
        }
        BrowserAction::StopLoading => {
            if app.native_webview.is_attached() {
                app.native_webview.stop();
            }
        }
        BrowserAction::OpenExternal(url) => {
            let norm = crate::views::browser::normalize_browser_url(&url);
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("open").arg(&norm).spawn();
            #[cfg(target_os = "linux")]
            let _ = std::process::Command::new("xdg-open").arg(&norm).spawn();
            #[cfg(target_os = "windows")]
            let _ = std::process::Command::new("cmd").args(["/C", "start", "", &norm]).spawn();
        }
        BrowserAction::ApplyViewport { width, height } => {
            if !app.native_webview.is_attached() {
                let b = app.browser.clone();
                app.rt.spawn(async move {
                    if let Err(e) = b.apply_viewport_and_refresh(width, height).await {
                        b.record_error(format!("Viewport update failed: {e}"));
                    }
                });
            }
        }
        BrowserAction::InteractClick { x, y } => {
            let b = app.browser.clone();
            app.rt.spawn(async move {
                if let Err(e) = b.interact_click(x, y).await {
                    b.record_error(format!("Click failed: {e}"));
                }
            });
        }
        BrowserAction::InteractScroll { x, y, dx, dy } => {
            let b = app.browser.clone();
            app.rt.spawn(async move {
                if let Err(e) = b.interact_scroll(x, y, dx, dy).await {
                    b.record_error(format!("Scroll failed: {e}"));
                }
            });
        }
        BrowserAction::InteractType { text, submit } => {
            let b = app.browser.clone();
            app.rt.spawn(async move {
                if let Err(e) = b.interact_type(&text, submit).await {
                    b.record_error(format!("Type failed: {e}"));
                }
            });
        }
        BrowserAction::InteractKey(key) => {
            let b = app.browser.clone();
            app.rt.spawn(async move {
                if let Err(e) = b.interact_key(&key).await {
                    b.record_error(format!("Key press failed: {e}"));
                }
            });
        }
        BrowserAction::RefreshFrame => {
            let b = app.browser.clone();
            app.rt.spawn(async move {
                if let Err(e) = b.refresh_cdp_frame().await {
                    b.record_error(format!("Frame refresh failed: {e}"));
                }
            });
        }
        BrowserAction::ApiRequest { method, url, body } => {
            let b = app.browser.clone();
            app.rt.spawn(async move {
                let _ = b.api_request(&method, &url, None, (!body.trim().is_empty()).then_some(body.as_str())).await;
            });
        }
        BrowserAction::AskAgentToTestUrl(url) => {
            app.prompt_draft = format!("/web-test Test and inspect {url} using `browser_navigate`, `browser_a11y_snapshot`, `browser_click`, and `browser_console_logs`.");
            app.active_tab = MainTab::Agents;
        }
    }
}

pub(super) fn handle_terminal_action(app: &mut ColibriAgentApp, act: TerminalAction) {
    match act {
        TerminalAction::RunCommand { tab_id, command } => app.terminal.run_in_tab(app.rt.handle(), tab_id, command),
        TerminalAction::NewTab => app.selected_term_tab = app.terminal.add_tab(app.workspace_or_fallback()),
        TerminalAction::StopTab(id) => app.terminal.stop_tab(&id),
        TerminalAction::ClearTab(id) => app.terminal.clear_tab(&id),
        TerminalAction::RefreshDiagnostics => {
            let t = app.terminal.clone();
            app.rt.spawn(async move { t.refresh_diagnostics().await; });
        }
        TerminalAction::OpenPortInBrowser(port) => {
            let url = format!("http://127.0.0.1:{port}");
            app.browser_url = url.clone();
            app.active_tab = MainTab::Browser;
            let (b, vis) = (app.browser.clone(), app.browser_render_visual);
            app.rt.spawn(async move { let _ = b.navigate(&url, vis, true).await; });
        }
        TerminalAction::KillPid(pid) => {
            let (t, logs) = (app.terminal.clone(), app.logs.clone());
            app.rt.spawn(async move {
                let _ = tokio::process::Command::new("kill").args(["-TERM", &pid.to_string()]).status().await;
                logs.warn("terminal", format!("Sent SIGTERM to PID {pid}"));
                tokio::time::sleep(Duration::from_millis(400)).await;
                t.refresh_diagnostics().await;
            });
        }
        TerminalAction::StopBgProcess(proc_id) => {
            let _ = app.fleet.processes().stop_process(&proc_id);
        }
        TerminalAction::SendOutputToAgent(tail) => {
            app.prompt_draft = format!("/debug-build Diagnose and fix the issue from this terminal output:\n```\n{tail}\n```");
            app.active_tab = MainTab::Agents;
        }
    }
}

pub(super) fn handle_skills_action(app: &mut ColibriAgentApp, display_skills: &[Skill], act: SkillsAction) {
    match act {
        SkillsAction::Reload => {
            app.reload_skills();
            app.skill_draft.status_msg = "Reloaded skills from disk.".into();
        }
        SkillsAction::ResetChatOverrides => {
            app.fleet.clear_chat_skill_overrides(&app.selected_chat_id);
            app.skill_draft.status_msg = "Reset skill overrides for this chat.".into();
        }
        SkillsAction::ToggleEnabled(name) => {
            if app.skill_edit_per_chat {
                if let Some(cur) = display_skills.iter().find(|s| s.name == name) {
                    app.fleet.set_chat_skill_override(
                        &app.selected_chat_id,
                        name,
                        ChatSkillOverride { enabled: !cur.enabled, pinned: cur.pinned, strict: cur.strict },
                    );
                }
            } else if let Some(s) = app.skills.lock().unwrap().iter_mut().find(|s| s.name == name) {
                s.enabled = !s.enabled;
            }
        }
        SkillsAction::TogglePinned(name) => {
            if app.skill_edit_per_chat {
                if let Some(cur) = display_skills.iter().find(|s| s.name == name) {
                    app.fleet.set_chat_skill_override(
                        &app.selected_chat_id,
                        name,
                        ChatSkillOverride { enabled: cur.enabled, pinned: !cur.pinned, strict: cur.strict },
                    );
                }
            } else if let Some(s) = app.skills.lock().unwrap().iter_mut().find(|s| s.name == name) {
                s.pinned = !s.pinned;
            }
        }
        SkillsAction::ToggleStrict(name) => {
            if app.skill_edit_per_chat {
                if let Some(cur) = display_skills.iter().find(|s| s.name == name) {
                    let next_strict = !cur.strict;
                    app.fleet.set_chat_skill_override(
                        &app.selected_chat_id,
                        name,
                        ChatSkillOverride { enabled: cur.enabled, pinned: cur.pinned || next_strict, strict: next_strict },
                    );
                }
            } else if let Some(s) = app.skills.lock().unwrap().iter_mut().find(|s| s.name == name) {
                s.strict = !s.strict;
                if s.strict { s.pinned = true; }
            }
        }
        SkillsAction::InvokeSlash(name) => {
            app.prompt_draft = format!("/{name} ");
            app.active_tab = MainTab::Agents;
        }
        SkillsAction::SaveNewSkill { name, description, allowed_tools, body, global, pinned, strict } => {
            let base = app.workspace_or_fallback();
            match save_skill_to_disk(&base, global, &name, &description, &allowed_tools, &body, pinned, strict) {
                Ok(path) => {
                    app.logs.info("skills", format!("Saved skill to {}", path.display()));
                    app.skill_draft.status_msg = format!("Saved to {}", path.display());
                    app.skill_draft.creating = false;
                    app.selected_skill_name = sanitize_skill_name(&name);
                    app.skill_draft.name.clear();
                    app.skill_draft.description.clear();
                    app.skill_draft.allowed_tools.clear();
                    app.skill_draft.body.clear();
                    app.skill_draft.pinned = false;
                    app.skill_draft.strict = false;
                    app.reload_skills();
                }
                Err(e) => app.skill_draft.status_msg = format!("Error: {e}"),
            }
        }
    }
}

pub(super) fn handle_memory_action(app: &mut ColibriAgentApp, act: MemoryAction) {
    match act {
        MemoryAction::ReindexWorkspace => {
            if let Some(ws) = app.workspace.clone() {
                let mem = app.fleet.memory().clone();
                app.rt.spawn_blocking(move || { mem.reindex_workspace(&ws); });
            }
        }
        MemoryAction::ToggleAutoLearn => {
            let on = app.fleet.is_auto_learn_enabled();
            app.fleet.set_auto_learn_enabled(!on);
        }
        MemoryAction::OpenOwnerMemoryFolder => {
            let dir = app.fleet.memory().owner_memory_dir();
            let _ = std::fs::create_dir_all(&dir);
            app.rt.spawn(async move {
                let _ = tokio::process::Command::new("open").arg(&dir).status().await;
            });
        }
        MemoryAction::AddMemory { kind, title, content } => {
            if matches!(kind, colibri_ide_memory::MemoryKind::Preference | colibri_ide_memory::MemoryKind::Feedback) {
                let _ = app.fleet.memory().learn_owner_memory(kind, title, content, vec!["manual".into()]);
            } else {
                let ws = app.workspace_or_fallback();
                let _ = app.fleet.memory().store_memory(&ws, kind, title, content, Vec::new(), Vec::new());
            }
        }
        MemoryAction::DeleteMemory(id) => {
            let _ = app.fleet.memory().delete_memory(&id);
        }
        MemoryAction::RewindCheckpoint(cp_id) => {
            match app.fleet.rewind_chat_checkpoint(&app.selected_chat_id, &cp_id) {
                Ok(n) => app.logs.info("checkpoints", format!("Rewound {n} file(s)")),
                Err(e) => app.logs.error("checkpoints", format!("Rewind failed: {e}")),
            }
        }
        MemoryAction::OpenFile(path) => app.open_file_in_inspector(path),
    }
}

pub(super) fn handle_mobile_action(app: &mut ColibriAgentApp, act: MobileAction) {
    let m = app.fleet.mobile().clone();
    match act {
        MobileAction::RefreshDevices => {
            app.rt.spawn(async move { let _ = m.refresh_devices().await; });
        }
        MobileAction::SelectDevice(id) => m.select_device(id),
        MobileAction::Boot { platform, device_id, cold } => {
            app.rt.spawn(async move { let _ = m.boot(Some(platform), Some(&device_id), cold).await; });
        }
        MobileAction::Shutdown { platform, device_id } => {
            app.rt.spawn(async move { let _ = m.shutdown(Some(platform), Some(&device_id)).await; });
        }
        MobileAction::Screenshot => {
            app.rt.spawn(async move { let _ = m.capture_screenshot(None, None).await; });
        }
        MobileAction::InspectUiTree => {
            app.rt.spawn(async move { let _ = m.inspect_ui_tree(None, None).await; });
        }
        MobileAction::Tap { x, y } => {
            app.rt.spawn(async move { let _ = m.tap(None, None, x, y).await; });
        }
        MobileAction::TypeText(text) => {
            app.rt.spawn(async move { let _ = m.type_text(None, None, &text).await; });
        }
        MobileAction::PressKey(key) => {
            app.rt.spawn(async move { let _ = m.press_key(None, None, &key).await; });
        }
        MobileAction::OpenDeeplink(url) => {
            app.rt.spawn(async move { let _ = m.open_deeplink(None, None, &url).await; });
        }
        MobileAction::FetchLogs(filter) => {
            app.rt.spawn(async move {
                let f = (!filter.trim().is_empty()).then_some(filter.as_str());
                let _ = m.read_logs(None, None, f, 120).await;
            });
        }
        MobileAction::AskAgentToTest(device_desc) => {
            app.prompt_draft = format!("/mobile-test Test the mobile app on `{device_desc}` using `mobile_ui_tree`, `mobile_tap`, `mobile_screenshot`, and `mobile_logs`.");
            app.active_tab = MainTab::Agents;
        }
        MobileAction::DebugLogsWithAgent(tail) => {
            app.prompt_draft = format!("/mobile-test Diagnose this crash/error from mobile device logs:\n```\n{tail}\n```");
            app.active_tab = MainTab::Agents;
        }
    }
}
