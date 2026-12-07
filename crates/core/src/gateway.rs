//! Multi-provider LLM gateway configuration (Colibri default + local servers + OpenAI, Claude Code/Anthropic, DeepSeek, Gemini).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ClaudeAuthMode {
    #[default]
    ApiKey,
    ClaudeCodeSubscription,
}

impl ClaudeAuthMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::ApiKey => "Anthropic API Key",
            Self::ClaudeCodeSubscription => "Claude Code Subscription",
        }
    }
}

/// Sentinel passed as `api_key` to `ColibriClient` when `AnthropicClaude` is configured
/// to authenticate via the official Claude Code CLI subscription instead of an API key.
pub const CLAUDE_CODE_SUBSCRIPTION_SENTINEL: &str = "__claude_code_subscription__";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl UiThemeMode {
    pub fn all() -> &'static [Self] {
        &[Self::System, Self::Light, Self::Dark]
    }

    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Auto",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::System => "◐",
            Self::Dark => "☾",
            Self::Light => "☀",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub enum LlmProvider {
    #[default]
    Colibri,
    Ollama,
    LlamaCpp,
    LmStudio,
    CustomLocal,
    OpenAi,
    AnthropicClaude,
    DeepSeek,
    Gemini,
}

impl LlmProvider {
    pub fn local_providers() -> &'static [Self] {
        &[
            Self::Colibri,
            Self::Ollama,
            Self::LlamaCpp,
            Self::LmStudio,
            Self::CustomLocal,
        ]
    }

    pub fn cloud_providers() -> &'static [Self] {
        &[
            Self::OpenAi,
            Self::AnthropicClaude,
            Self::DeepSeek,
            Self::Gemini,
        ]
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Colibri,
            Self::Ollama,
            Self::LlamaCpp,
            Self::LmStudio,
            Self::CustomLocal,
            Self::OpenAi,
            Self::AnthropicClaude,
            Self::DeepSeek,
            Self::Gemini,
        ]
    }

    pub fn is_local(self) -> bool {
        matches!(
            self,
            Self::Colibri | Self::Ollama | Self::LlamaCpp | Self::LmStudio | Self::CustomLocal
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Colibri => "Colibri Server (Default)",
            Self::Ollama => "Ollama (Local)",
            Self::LlamaCpp => "llama.cpp Server",
            Self::LmStudio => "LM Studio",
            Self::CustomLocal => "Custom OpenAI Server",
            Self::OpenAi => "OpenAI",
            Self::AnthropicClaude => "Claude / Claude Code",
            Self::DeepSeek => "DeepSeek",
            Self::Gemini => "Google Gemini",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::Colibri => "Colibri",
            Self::Ollama => "Ollama",
            Self::LlamaCpp => "llama.cpp",
            Self::LmStudio => "LM Studio",
            Self::CustomLocal => "Custom",
            Self::OpenAi => "OpenAI",
            Self::AnthropicClaude => "Claude",
            Self::DeepSeek => "DeepSeek",
            Self::Gemini => "Gemini",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Colibri => "Native local Colibri gateway (`coli serve`) with KV-slot telemetry and 1-click local model switching.",
            Self::Ollama => "Local Ollama OpenAI-compatible server (`ollama serve`).",
            Self::LlamaCpp => "Local `llama-server` from llama.cpp with Jinja tool calling.",
            Self::LmStudio => "Local LM Studio developer server.",
            Self::CustomLocal => "Any OpenAI-compatible server (vLLM, SGLang, MLX-LM, OpenRouter, proxy).",
            Self::OpenAi => "OpenAI API (`gpt-5`, `gpt-4.1`, `o3`, `o4-mini`) using an OpenAI API token.",
            Self::AnthropicClaude => "Native Anthropic Messages API (`claude-sonnet-4-6`, `claude-opus-4-6`) with Anthropic API key or Claude Code token.",
            Self::DeepSeek => "DeepSeek API (`deepseek-chat`, `deepseek-reasoner`) using a DeepSeek token.",
            Self::Gemini => "Google Gemini API (`gemini-2.5-pro`, `gemini-2.5-flash`) using a Gemini API token.",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::Colibri => "http://127.0.0.1:8000",
            Self::Ollama => "http://127.0.0.1:11434",
            Self::LlamaCpp => "http://127.0.0.1:8080",
            Self::LmStudio => "http://127.0.0.1:1234",
            Self::CustomLocal => "http://127.0.0.1:8000",
            Self::OpenAi => "https://api.openai.com",
            Self::AnthropicClaude => "https://api.anthropic.com",
            Self::DeepSeek => "https://api.deepseek.com",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
        }
    }

    pub fn env_key_names(self) -> &'static [&'static str] {
        match self {
            Self::Colibri => &["COLI_API_KEY"],
            Self::Ollama | Self::LlamaCpp | Self::LmStudio | Self::CustomLocal => &["OPENAI_API_KEY", "LLM_API_KEY"],
            Self::OpenAi => &["OPENAI_API_KEY"],
            Self::AnthropicClaude => &["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_API_KEY"],
            Self::DeepSeek => &["DEEPSEEK_API_KEY"],
            Self::Gemini => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        }
    }

    pub fn token_hint(self) -> &'static str {
        match self {
            Self::Colibri | Self::Ollama | Self::LlamaCpp | Self::LmStudio => "optional (local server)",
            Self::CustomLocal => "optional Bearer token",
            Self::OpenAi => "sk-...",
            Self::AnthropicClaude => "sk-ant-api03-... or Claude Code token",
            Self::DeepSeek => "sk-...",
            Self::Gemini => "AIza...",
        }
    }

    pub fn requires_api_key(self) -> bool {
        !self.is_local()
    }

    /// Reads the first non-empty API token from this provider's standard environment variables.
    pub fn read_env_token(self) -> Option<String> {
        self.env_key_names()
            .iter()
            .find_map(|var| std::env::var(var).ok().filter(|v| !v.trim().is_empty()))
    }

    /// Thoroughly resolves an API token for this provider from:
    /// 1. Current process environment variables,
    /// 2. Workspace `.env.local` / `.env` and `~/.env` files,
    /// 3. User login shell environment (macOS/Linux GUI apps don't inherit `~/.zshrc` exports).
    ///
    /// Returns `(token, human_readable_source)`.
    pub fn resolve_env_token_with_source(
        self,
        workspace: Option<&Path>,
        probe_login_shell: bool,
    ) -> Option<(String, String)> {
        let keys = self.env_key_names();

        // 1. Process environment
        for &var in keys {
            if let Ok(val) = std::env::var(var)
                && !val.trim().is_empty()
            {
                return Some((val.trim().to_string(), format!("ENV {var}")));
            }
        }

        // 2. Dotenv files (workspace `.env.local`, workspace `.env`, `~/.env`)
        let mut dotenv_candidates: Vec<(PathBuf, &'static str)> = Vec::new();
        if let Some(ws) = workspace {
            dotenv_candidates.push((ws.join(".env.local"), ".env.local"));
            dotenv_candidates.push((ws.join(".env"), ".env"));
        }
        if let Some(home) = dirs::home_dir() {
            dotenv_candidates.push((home.join(".env"), "~/.env"));
        }
        for (path, label) in dotenv_candidates {
            if let Ok(contents) = std::fs::read_to_string(&path)
                && let Some((var, val)) = parse_dotenv_keys(&contents, keys)
            {
                return Some((val, format!("{label} ({var})")));
            }
        }

        // 3. Login shell environment (handles macOS GUI apps where `~/.zshrc` is not inherited)
        if probe_login_shell && let Some(found) = probe_login_shell_env(keys) {
            return Some(found);
        }

        None
    }
}

fn parse_dotenv_keys(contents: &str, keys: &[&str]) -> Option<(String, String)> {
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let stripped = line.strip_prefix("export ").map(str::trim).unwrap_or(line);
        let Some((k, v)) = stripped.split_once('=') else {
            continue;
        };
        let k = k.trim();
        if !keys.contains(&k) {
            continue;
        }
        let val = v.trim();
        let unquoted = if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            &val[1..val.len() - 1]
        } else {
            val.split(" #").next().unwrap_or(val).trim()
        };
        if !unquoted.is_empty() {
            return Some((k.to_string(), unquoted.to_string()));
        }
    }
    None
}

#[cfg(unix)]
fn probe_login_shell_env(keys: &[&str]) -> Option<(String, String)> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "/bin/zsh".to_string());
    // Emit safe KEY=VAL lines for ONLY the requested provider env variable names.
    let script = keys
        .iter()
        .map(|k| format!("if [ -n \"${{{k}}}\" ]; then printf '%s=%s\\n' '{k}' \"${{{k}}}\"; fi"))
        .collect::<Vec<_>>()
        .join("; ");
    // Try interactive-login then login shell (zsh reads `.zshrc` on `-i` and `.zprofile` on `-l`).
    for flag in ["-lic", "-lc"] {
        let Ok(out) = std::process::Command::new(&shell)
            .args([flag, &script])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            if let Some((k, v)) = line.split_once('=')
                && keys.contains(&k.trim())
                && !v.trim().is_empty()
            {
                return Some((v.trim().to_string(), format!("login shell ({})", k.trim())));
            }
        }
    }
    None
}

#[cfg(not(unix))]
fn probe_login_shell_env(_keys: &[&str]) -> Option<(String, String)> {
    None
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderProfile {
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub preferred_model: String,
}

impl ProviderProfile {
    pub fn default_for(provider: LlmProvider) -> Self {
        Self {
            base_url: provider.default_base_url().to_string(),
            api_key: provider.read_env_token().unwrap_or_default(),
            preferred_model: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewaySettings {
    #[serde(default)]
    pub active_provider: LlmProvider,
    #[serde(default)]
    pub profiles: BTreeMap<LlmProvider, ProviderProfile>,
    #[serde(default = "default_kv_slots")]
    pub kv_slots: usize,
    #[serde(default = "default_ctx_len")]
    pub ctx_len: u64,
    #[serde(default = "default_gpu_mode")]
    pub gpu_mode: String,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
    #[serde(default)]
    pub extra_model_dirs: Vec<PathBuf>,
    #[serde(default)]
    pub theme_mode: UiThemeMode,
    #[serde(default)]
    pub claude_auth_mode: ClaudeAuthMode,
}

fn default_kv_slots() -> usize { 1 }
fn default_ctx_len() -> u64 { 32768 }
fn default_gpu_mode() -> String { "auto".to_string() }
fn default_temperature() -> f32 { 0.4 }

impl Default for GatewaySettings {
    fn default() -> Self {
        let mut profiles = BTreeMap::new();
        for &p in LlmProvider::all() {
            let mut prof = ProviderProfile::default_for(p);
            if p == LlmProvider::Colibri
                && let Ok(env_url) = std::env::var("COLIBRI_BACKEND")
                && !env_url.trim().is_empty()
            {
                prof.base_url = env_url;
            }
            profiles.insert(p, prof);
        }
        Self {
            active_provider: LlmProvider::Colibri,
            profiles,
            kv_slots: default_kv_slots(),
            ctx_len: default_ctx_len(),
            gpu_mode: default_gpu_mode(),
            temperature: default_temperature(),
            extra_model_dirs: Vec::new(),
            theme_mode: UiThemeMode::System,
            claude_auth_mode: ClaudeAuthMode::ApiKey,
        }
    }
}

impl GatewaySettings {
    pub fn profile(&self, provider: LlmProvider) -> ProviderProfile {
        self.profiles
            .get(&provider)
            .cloned()
            .unwrap_or_else(|| ProviderProfile::default_for(provider))
    }

    pub fn active_profile(&self) -> ProviderProfile {
        self.profile(self.active_provider)
    }

    /// Returns the effective credential for the active provider:
    /// when `AnthropicClaude` uses `ClaudeCodeSubscription`, returns the dedicated
    /// subscription sentinel (mutually exclusive with any stored API key).
    pub fn effective_api_key(&self) -> String {
        if self.active_provider == LlmProvider::AnthropicClaude
            && self.claude_auth_mode == ClaudeAuthMode::ClaudeCodeSubscription
        {
            CLAUDE_CODE_SUBSCRIPTION_SENTINEL.to_string()
        } else {
            self.active_profile().api_key
        }
    }

    pub fn profile_mut(&mut self, provider: LlmProvider) -> &mut ProviderProfile {
        self.profiles
            .entry(provider)
            .or_insert_with(|| ProviderProfile::default_for(provider))
    }

    pub fn active_profile_mut(&mut self) -> &mut ProviderProfile {
        self.profile_mut(self.active_provider)
    }

    pub fn load_or_default(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let mut cfg = serde_json::from_str::<Self>(&raw).unwrap_or_default();
        for &p in LlmProvider::all() {
            cfg.profiles
                .entry(p)
                .or_insert_with(|| ProviderProfile::default_for(p));
        }
        cfg.kv_slots = cfg.kv_slots.clamp(1, 8);
        cfg
    }

    /// Atomically persists settings with owner-only (`0600`) file permissions on Unix to protect API tokens.
    pub fn save_to_disk(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Failed creating settings dir: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed serializing settings: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| format!("Failed writing settings: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, path).map_err(|e| format!("Failed replacing settings file: {e}"))?;
        Ok(())
    }
}
