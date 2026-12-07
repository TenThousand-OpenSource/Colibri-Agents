pub mod automation;
pub mod dev;
mod edit_match;
pub mod fs;
pub mod memory_proto;
pub mod mobile;
pub mod os;
mod schemas;

pub use os::{InstalledApp, discover_installed_apps, launch_application};

use crate::checkpoints::CheckpointStore;
use crate::context::parse_json_tolerant;
use colibri_ide_core::{LogStore, resolve_workspace_path, truncate_str};
use colibri_ide_memory::MemoryHub;
use colibri_ide_runtime::audio::AudioEngine;
use colibri_ide_runtime::browser::TestingBrowser;
use colibri_ide_runtime::input::InputController;
use colibri_ide_runtime::mobile::MobileManager;
use colibri_ide_runtime::process::BackgroundProcessManager;
use colibri_ide_runtime::protocol::{LspManager, McpClientManager};
use colibri_ide_runtime::screen::ScreenManager;
use colibri_ide_runtime::skills::Skill;
use colibri_ide_runtime::terminal::TerminalManager;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Debug, Clone)]
pub struct ToolOutput {
    pub ok: bool,
    pub output: String,
    pub diff: Option<String>,
    pub touched_file: Option<PathBuf>,
    pub spawn_request: Option<SpawnAgentRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpawnAgentRequest {
    pub role: String,
    pub prompt: String,
    pub thinking_mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelegateTaskRequest {
    pub target_role: String,
    pub prompt: String,
    pub reason: String,
    pub thinking_mode: Option<String>,
    #[serde(default)]
    pub owned_files: Vec<String>,
}

#[derive(Clone)]
pub struct ToolExecutor {
    pub workspace: PathBuf,
    pub chat_id: Option<String>,
    pub logs: LogStore,
    pub screen: ScreenManager,
    pub browser: TestingBrowser,
    pub terminal: TerminalManager,
    pub skills: Arc<Mutex<Vec<Skill>>>,
    pub write_lock: Arc<AsyncMutex<()>>,
    pub memory: MemoryHub,
    pub audio: AudioEngine,
    pub input: InputController,
    pub mobile: MobileManager,
    pub processes: BackgroundProcessManager,
    pub mcp: McpClientManager,
    pub lsp: LspManager,
    pub checkpoints: CheckpointStore,
}

impl ToolExecutor {
    pub fn new(
        workspace: PathBuf,
        logs: LogStore,
        screen: ScreenManager,
        browser: TestingBrowser,
        terminal: TerminalManager,
        skills: Arc<Mutex<Vec<Skill>>>,
        write_lock: Arc<AsyncMutex<()>>,
    ) -> Self {
        let memory = MemoryHub::default_hub(logs.clone());
        let audio = AudioEngine::new(logs.clone());
        let input = InputController::new(logs.clone());
        let mobile = MobileManager::new(logs.clone());
        let processes = BackgroundProcessManager::new(logs.clone());
        let mcp = McpClientManager::new(logs.clone());
        let lsp = LspManager::new(logs.clone());
        Self {
            workspace,
            chat_id: None,
            logs,
            screen,
            browser,
            terminal,
            skills,
            write_lock,
            memory,
            audio,
            input,
            mobile,
            processes,
            mcp,
            lsp,
            checkpoints: CheckpointStore::new(),
        }
    }

    pub fn with_chat_id(mut self, chat_id: impl Into<String>) -> Self {
        self.chat_id = Some(chat_id.into());
        self
    }

    pub fn with_services(
        mut self,
        memory: MemoryHub,
        audio: AudioEngine,
        input: InputController,
        mobile: MobileManager,
        processes: BackgroundProcessManager,
        checkpoints: CheckpointStore,
    ) -> Self {
        self.memory = memory;
        self.audio = audio;
        self.input = input;
        self.mobile = mobile;
        self.processes = processes;
        self.checkpoints = checkpoints;
        self
    }

    pub fn resolve_path(&self, raw: &str) -> PathBuf {
        resolve_workspace_path(&self.workspace, raw)
    }

    pub fn requires_approval(tool_name: &str) -> bool {
        matches!(
            tool_name,
            "write_file"
                | "edit_file"
                | "multi_edit"
                | "run_command"
                | "start_process"
                | "open_app"
                | "apple_script"
                | "clipboard_write"
                | "mouse_click"
                | "mouse_drag"
                | "keyboard_type"
                | "keyboard_shortcut"
                | "mcp_call"
                | "mobile_boot"
                | "mobile_shutdown"
                | "mobile_install_and_launch"
        )
    }

    pub fn is_read_only_tool(tool_name: &str) -> bool {
        matches!(
            tool_name,
            "read_file"
                | "list_dir"
                | "find_files"
                | "outline_file"
                | "grep_search"
                | "repo_map"
                | "code_search"
                | "memory_search"
                | "debug_inspect"
                | "lsp_diagnostics"
                | "load_skill"
                | "list_installed_apps"
                | "capture_screen"
                | "ui_tree"
                | "clipboard_read"
                | "browser_inspect"
                | "browser_console_logs"
                | "browser_a11y_snapshot"
                | "web_search"
                | "mcp_list_tools"
                | "read_process_logs"
                | "mobile_list_devices"
                | "mobile_screenshot"
                | "mobile_ui_tree"
                | "mobile_logs"
                | "update_steps"
                | "update_focus"
                | "delegate_task"
                | "post_team_message"
                | "read_team_board"
                | "consult_agent"
                | "remember_user_preference"
                | "ask_user"
        )
    }


    pub async fn execute(&self, name: &str, raw_args: &str) -> ToolOutput {
        let args: Value = parse_json_tolerant(raw_args).unwrap_or_else(|_| json!({}));
        self.logs.info("tools", format!("Executing `{name}` args={}", truncate_str(raw_args, 200)));

        match name {
            "read_file" => self.tool_read_file(&args).await,
            "write_file" => self.tool_write_file(&args).await,
            "edit_file" => self.tool_edit_file(&args).await,
            "multi_edit" => self.tool_multi_edit(&args).await,
            "list_dir" => self.tool_list_dir(&args).await,
            "find_files" => self.tool_find_files(&args).await,
            "outline_file" => self.tool_outline_file(&args).await,
            "grep_search" => self.tool_grep_search(&args).await,
            "repo_map" => self.tool_repo_map(&args).await,
            "code_search" => self.tool_code_search(&args).await,
            "memory_store" => self.tool_memory_store(&args).await,
            "memory_search" => self.tool_memory_search(&args).await,
            "remember_user_preference" => self.tool_remember_user_preference(&args).await,
            "run_command" => self.tool_run_command(&args).await,
            "start_process" => self.tool_start_process(&args).await,
            "read_process_logs" => self.tool_read_process_logs(&args).await,
            "send_process_input" => self.tool_send_process_input(&args).await,
            "stop_process" => self.tool_stop_process(&args).await,
            "browser_navigate" => self.tool_browser_navigate(&args).await,
            "browser_click" => self.tool_browser_click(&args).await,
            "browser_type" => self.tool_browser_type(&args).await,
            "browser_eval_js" => self.tool_browser_eval_js(&args).await,
            "browser_console_logs" => self.tool_browser_console_logs().await,
            "browser_a11y_snapshot" => self.tool_browser_a11y_snapshot(&args).await,
            "browser_http_request" => self.tool_browser_http_request(&args).await,
            "browser_inspect" => self.tool_browser_inspect(&args),
            "web_search" => self.tool_web_search(&args).await,
            "debug_inspect" => self.tool_debug_inspect(&args).await,
            "lsp_diagnostics" => self.tool_lsp_diagnostics(&args).await,
            "mcp_list_tools" => self.tool_mcp_list_tools().await,
            "mcp_call" => self.tool_mcp_call(&args).await,
            "mobile_list_devices" => self.tool_mobile_list_devices().await,
            "mobile_boot" => self.tool_mobile_boot(&args).await,
            "mobile_shutdown" => self.tool_mobile_shutdown(&args).await,
            "mobile_install_and_launch" => self.tool_mobile_install_and_launch(&args).await,
            "mobile_screenshot" => self.tool_mobile_screenshot(&args).await,
            "mobile_ui_tree" => self.tool_mobile_ui_tree(&args).await,
            "mobile_tap" => self.tool_mobile_tap(&args).await,
            "mobile_swipe" => self.tool_mobile_swipe(&args).await,
            "mobile_type" => self.tool_mobile_type(&args).await,
            "mobile_key" => self.tool_mobile_key(&args).await,
            "mobile_open_deeplink" => self.tool_mobile_open_deeplink(&args).await,
            "mobile_logs" => self.tool_mobile_logs(&args).await,
            "load_skill" => self.tool_load_skill(&args),
            "mouse_move" => self.tool_mouse_move(&args).await,
            "mouse_click" => self.tool_mouse_click(&args).await,
            "mouse_drag" => self.tool_mouse_drag(&args).await,
            "mouse_scroll" => self.tool_mouse_scroll(&args).await,
            "keyboard_type" => self.tool_keyboard_type(&args).await,
            "keyboard_shortcut" => self.tool_keyboard_shortcut(&args).await,
            "ui_tree" => self.tool_ui_tree(&args).await,
            "play_audio" => self.tool_play_audio(&args).await,
            "play_tone" => self.tool_play_tone(&args).await,
            "speak_text" => self.tool_speak_text(&args).await,
            "list_installed_apps" => self.tool_list_installed_apps(&args).await,
            "open_app" => self.tool_open_app(&args).await,
            "capture_screen" => self.tool_capture_screen(&args).await,
            "clipboard_read" => self.tool_clipboard_read().await,
            "clipboard_write" => self.tool_clipboard_write(&args).await,
            "apple_script" => self.tool_apple_script(&args).await,
            "spawn_agent" => self.tool_spawn_agent(&args),
            other => err_out(format!("Unknown tool `{other}`")),
        }
    }
}

pub(crate) fn err_out(msg: impl Into<String>) -> ToolOutput {
    ToolOutput {
        ok: false,
        output: msg.into(),
        diff: None,
        touched_file: None,
        spawn_request: None,
    }
}

pub(crate) fn ok_out(msg: impl Into<String>) -> ToolOutput {
    ToolOutput {
        ok: true,
        output: msg.into(),
        diff: None,
        touched_file: None,
        spawn_request: None,
    }
}
