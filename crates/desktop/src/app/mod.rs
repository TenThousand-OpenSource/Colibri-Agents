mod actions;
mod git_actions;
mod workspace_actions;

pub use workspace_actions::scan_workspace_files;

use crate::sidebar::WorkspaceExplorerState;
use crate::views::browser::{BrowserSubTab, BrowserTextureCache, NativeWebView};
use crate::views::editor::FileEditorState;
use crate::views::git::GitSnapshot;
use crate::views::mobile::{MobileRightTab, MobileTextureCache};
use crate::views::screen::ScreenTextureCache;
use crate::views::skills::SkillEditorDraft;
use crate::views::theme;
use colibri_ide_agent::{
    AgentFleet, InstalledApp, PromptAttachment, SpawnStrategy, discover_installed_apps,
};
use colibri_ide_core::{
    ColibriModel, GatewaySettings, LogLevel, LogStore, ThinkingMode,
};
use colibri_ide_llm::{ClaudeCliAuthStatus, ColibriClient};
use colibri_ide_memory::{MemoryKind, default_data_dir};
use colibri_ide_runtime::browser::TestingBrowser;
use colibri_ide_runtime::monitor::SystemMonitor;
use colibri_ide_runtime::screen::ScreenManager;
use colibri_ide_runtime::skills::{Skill, discover_skills};
use colibri_ide_runtime::terminal::TerminalManager;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainTab {
    Agents,
    TeamBoard,
    Browser,
    Terminal,
    Skills,
    Memory,
    Mobile,
    ScreenShare,
    Apps,
    Monitor,
    Settings,
    Logs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    FileViewer,
    Diffs,
    Git,
    MiniScreen,
    Telemetry,
}

#[derive(Clone, Default)]
pub struct AsyncSharedState {
    pub gateway: GatewaySettings,
    pub gateway_status_note: Option<String>,
    pub gateway_busy: bool,
    pub gateway_probe_seq: u64,
    pub pending_gateway_token: Option<(colibri_ide_core::LlmProvider, String)>,
    pub claude_cli_auth: ClaudeCliAuthStatus,
    pub models: Vec<ColibriModel>,
    pub selected_model_id: String,
    pub switching_model: Option<String>,
    pub model_switch_error: Option<String>,
    pub quick_cmd_output: String,
    pub installed_apps: Vec<InstalledApp>,
    pub git: GitSnapshot,
    pub ai_commit_suggestion: Option<String>,
}

pub struct ColibriAgentApp {
    pub rt: tokio::runtime::Runtime,
    pub logs: LogStore,
    pub client: ColibriClient,
    pub monitor: SystemMonitor,
    pub screen: ScreenManager,
    pub browser: TestingBrowser,
    pub terminal: TerminalManager,
    pub skills: Arc<Mutex<Vec<Skill>>>,
    pub fleet: AgentFleet,
    pub shared: Arc<Mutex<AsyncSharedState>>,

    pub active_tab: MainTab,
    pub inspector_tab: InspectorTab,
    pub show_inspector: bool,
    pub selected_chat_id: String,
    pub renaming_chat_id: Option<String>,
    pub rename_chat_draft: String,

    /// `None` on fresh first launch — user explicitly picks a folder via "Select workspace".
    pub workspace: Option<PathBuf>,
    pub workspace_files: Vec<PathBuf>,
    pub editor: FileEditorState,
    pub explorer: WorkspaceExplorerState,

    pub gateway: GatewaySettings,
    pub settings_path: PathBuf,
    pub settings_show_token: bool,
    pub backend_url: String,
    pub api_key: String,
    pub extra_model_dirs: Vec<PathBuf>,
    pub kv_slots: usize,
    pub ctx_len: u64,
    pub gpu_mode: String,
    pub temperature: f32,

    pub prompt_draft: String,
    pub prompt_attachments: Vec<PromptAttachment>,
    pub git_commit_draft: String,
    pub spawn_strategy: SpawnStrategy,
    pub fixed_agent_count: usize,
    pub max_auto_agents: usize,
    pub attach_screen: bool,
    pub web_research: bool,
    pub last_reasoning_mode: ThinkingMode,

    pub browser_url: String,
    pub browser_type_input: String,
    pub browser_sub_tab: BrowserSubTab,
    pub browser_render_visual: bool,
    pub browser_api_method: String,
    pub browser_api_body: String,
    pub browser_cache: BrowserTextureCache,
    pub native_webview: NativeWebView,
    pub browser_native_rect: Option<egui::Rect>,

    pub selected_term_tab: String,
    pub term_cmd_input: String,
    pub term_history_cursor: Option<usize>,

    pub selected_skill_name: String,
    pub skill_filter: String,
    pub skill_edit_per_chat: bool,
    pub skill_draft: SkillEditorDraft,

    pub memory_query: String,
    pub memory_new_kind: MemoryKind,
    pub memory_new_title: String,
    pub memory_new_content: String,

    pub mobile_cache: MobileTextureCache,
    pub mobile_type_input: String,
    pub mobile_deeplink_input: String,
    pub mobile_log_filter: String,
    pub mobile_right_tab: MobileRightTab,

    pub cmd_palette_open: bool,
    pub cmd_palette_query: String,

    pub screen_cache: ScreenTextureCache,
    pub app_filter: String,
    pub quick_cmd: String,
    pub log_min_level: LogLevel,
    pub log_source_filter: String,
    pub log_search: String,
    pub log_auto_scroll: bool,
}

impl ColibriAgentApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_colibri_theme(&cc.egui_ctx);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build tokio runtime");

        let default_term_cwd = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
        let logs = LogStore::new();
        let client = ColibriClient::new(logs.clone());
        let monitor = SystemMonitor::new();
        let screen = ScreenManager::new(logs.clone());
        let browser = TestingBrowser::new(logs.clone());
        let terminal = TerminalManager::new(default_term_cwd.clone(), logs.clone());

        // Start with NO workspace opened on fresh first launch!
        let initial_skills = discover_skills(&default_term_cwd);
        let strict_count = initial_skills.iter().filter(|s| s.enabled && s.strict).count();
        logs.info(
            "skills",
            format!("Loaded {} Claude-compatible skill(s) ({strict_count} strict guardrails)", initial_skills.len()),
        );
        let skills = Arc::new(Mutex::new(initial_skills));
        let fleet = AgentFleet::new(
            None,
            "",
            client.clone(),
            logs.clone(),
            monitor.clone(),
            screen.clone(),
            browser.clone(),
            terminal.clone(),
            skills.clone(),
        );

        // Enable native SQLite 3 (WAL + FTS5 + BLOB vectors) persistence and restore saved chats
        let db_path = default_data_dir().join("colibri.db");
        let _ = fleet.enable_persistence(db_path);

        let initial_chats = fleet.snapshot_chats();
        let first_chat = initial_chats.first().cloned();
        let selected_chat_id = first_chat.as_ref().map(|c| c.id.clone()).unwrap_or_default();
        let workspace = first_chat.and_then(|c| c.workspace);
        let workspace_files = workspace
            .as_deref()
            .map(scan_workspace_files)
            .unwrap_or_default();
        if let Some(ref ws) = workspace {
            terminal.set_default_workspace(ws);
            let mem = fleet.memory().clone();
            let ws_c = ws.clone();
            rt.spawn_blocking(move || { mem.reindex_workspace(&ws_c); });
        }

        monitor.start_background_loop(rt.handle());
        screen.start_live_loop(rt.handle());
        let term_diag = terminal.clone();
        rt.spawn(async move { term_diag.refresh_diagnostics().await; });

        let selected_term_tab = terminal.snapshot_tabs().first().map(|t| t.id.clone()).unwrap_or_default();
        let selected_skill_name = skills.lock().unwrap().first().map(|s| s.name.clone()).unwrap_or_default();

        let settings_path = default_data_dir().join("settings.json");
        let gateway = GatewaySettings::load_or_default(&settings_path);
        let active_prof = gateway.active_profile();
        let backend_url = active_prof.base_url.clone();
        let api_key = gateway.effective_api_key();
        let extra_model_dirs = gateway.extra_model_dirs.clone();
        let kv_slots = gateway.kv_slots;
        let ctx_len = gateway.ctx_len;
        let gpu_mode = gateway.gpu_mode.clone();
        let temperature = gateway.temperature;

        let shared = Arc::new(Mutex::new(AsyncSharedState {
            gateway: gateway.clone(),
            selected_model_id: active_prof.preferred_model,
            installed_apps: discover_installed_apps(),
            ..Default::default()
        }));

        let app = Self {
            rt,
            logs,
            client,
            monitor,
            screen,
            browser,
            terminal,
            skills,
            fleet,
            shared,
            active_tab: MainTab::Agents,
            inspector_tab: InspectorTab::FileViewer,
            show_inspector: true,
            selected_chat_id,
            renaming_chat_id: None,
            rename_chat_draft: String::new(),
            workspace,
            workspace_files,
            editor: FileEditorState::default(),
            explorer: WorkspaceExplorerState::default(),
            gateway,
            settings_path,
            settings_show_token: false,
            backend_url,
            api_key,
            extra_model_dirs,
            kv_slots,
            ctx_len,
            gpu_mode,
            temperature,
            prompt_draft: String::new(),
            prompt_attachments: Vec::new(),
            git_commit_draft: String::new(),
            spawn_strategy: SpawnStrategy::AutoScale,
            fixed_agent_count: 3,
            max_auto_agents: 4,
            attach_screen: false,
            web_research: false,
            last_reasoning_mode: ThinkingMode::High,
            browser_url: "http://127.0.0.1:8000/health".to_string(),
            browser_type_input: String::new(),
            browser_sub_tab: BrowserSubTab::Visual,
            browser_render_visual: true,
            browser_api_method: "GET".to_string(),
            browser_api_body: String::new(),
            browser_cache: BrowserTextureCache::default(),
            native_webview: NativeWebView::default(),
            browser_native_rect: None,
            selected_term_tab,
            term_cmd_input: String::new(),
            term_history_cursor: None,
            selected_skill_name,
            skill_filter: String::new(),
            skill_edit_per_chat: true,
            skill_draft: SkillEditorDraft::default(),
            memory_query: String::new(),
            memory_new_kind: MemoryKind::Plan,
            memory_new_title: String::new(),
            memory_new_content: String::new(),
            mobile_cache: MobileTextureCache::default(),
            mobile_type_input: String::new(),
            mobile_deeplink_input: String::new(),
            mobile_log_filter: String::new(),
            mobile_right_tab: MobileRightTab::UiTree,
            cmd_palette_open: false,
            cmd_palette_query: String::new(),
            screen_cache: ScreenTextureCache::default(),
            app_filter: String::new(),
            quick_cmd: String::new(),
            log_min_level: LogLevel::Info,
            log_source_filter: String::new(),
            log_search: String::new(),
            log_auto_scroll: true,
        };

        app.start_colibri_poller();
        app.trigger_refresh_models();
        app.refresh_git_status();
        app
    }

    pub fn workspace_or_fallback(&self) -> PathBuf {
        self.workspace
            .clone()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(std::env::temp_dir))
    }

    pub fn switch_to_chat(&mut self, chat_id: String) {
        if let Some(chat) = self.fleet.get_chat(&chat_id) {
            self.selected_chat_id = chat.id;
            if self.workspace != chat.workspace {
                self.workspace = chat.workspace;
                self.workspace_files = self
                    .workspace
                    .as_deref()
                    .map(scan_workspace_files)
                    .unwrap_or_default();
                if let Some(ref ws) = self.workspace {
                    self.terminal.set_default_workspace(ws);
                    let mem = self.fleet.memory().clone();
                    let ws_c = ws.clone();
                    self.rt.spawn_blocking(move || { mem.reindex_workspace(&ws_c); });
                }
                self.reload_skills();
            }
        }
    }

    /// Creates a new chat bound to the provided workspace & active model.
    pub fn start_new_chat(&mut self, workspace: Option<PathBuf>, model_id: String) -> String {
        let id = self.fleet.create_chat(workspace, model_id, None);
        self.switch_to_chat(id.clone());
        self.active_tab = MainTab::Agents;
        id
    }

    /// Selecting a new workspace binds it to the initial empty chat (if none was set yet)
    /// or initializes a brand-new chat when switching from another workspace.
    pub fn switch_workspace(&mut self, new_ws: PathBuf) {
        let model_id = self.shared.lock().unwrap().selected_model_id.clone();
        let next_id = self
            .fleet
            .switch_workspace(&self.selected_chat_id, new_ws.clone(), model_id);
        self.selected_chat_id = next_id;
        self.workspace = Some(new_ws.clone());
        self.workspace_files = scan_workspace_files(&new_ws);
        self.terminal.set_default_workspace(&new_ws);
        let mem = self.fleet.memory().clone();
        self.rt.spawn_blocking(move || { mem.reindex_workspace(&new_ws); });
        self.reload_skills();
        self.refresh_git_status();
        self.active_tab = MainTab::Agents;
    }

    pub fn delete_chat(&mut self, chat_id: &str) {
        let fallback_model = self.shared.lock().unwrap().selected_model_id.clone();
        let next_id = self
            .fleet
            .delete_chat(chat_id, self.workspace.clone(), fallback_model);
        self.switch_to_chat(next_id);
    }

}
