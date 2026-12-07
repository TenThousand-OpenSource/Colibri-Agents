//! Background Colibri poller, gateway switching, model selection, and skill reloading.

use crate::app::{AsyncSharedState, ColibriAgentApp, MainTab};
use colibri_ide_agent::AgentFleet;
use colibri_ide_core::{
    CLAUDE_CODE_SUBSCRIPTION_SENTINEL, ClaudeAuthMode, ColibriModel, GatewaySettings, LlmProvider,
    ServerLaunchConfig, parse_host_port,
};
use colibri_ide_llm::{
    ColibriClient, check_claude_cli_auth, run_claude_cli_login, run_claude_cli_logout,
};
use colibri_ide_runtime::monitor::SystemMonitor;
use colibri_ide_runtime::skills::discover_skills;
use std::sync::{Arc, Mutex};
use std::time::Duration;

impl ColibriAgentApp {
    pub(super) fn start_colibri_poller(&self) {
        let (client, monitor, shared, fleet) = (
            self.client.clone(),
            self.monitor.clone(),
            self.shared.clone(),
            self.fleet.clone(),
        );
        self.rt.spawn(async move {
            loop {
                refresh_models_once(&client, &monitor, &shared, &fleet, None, false, None).await;
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }

    pub fn sync_gateway_fields(&mut self) {
        let prof = self.gateway.active_profile();
        self.backend_url = prof.base_url;
        self.api_key = self.gateway.effective_api_key();
        self.kv_slots = self.gateway.kv_slots;
        self.ctx_len = self.gateway.ctx_len;
        self.gpu_mode = self.gateway.gpu_mode.clone();
        self.temperature = self.gateway.temperature;
        self.extra_model_dirs = self.gateway.extra_model_dirs.clone();
        self.shared.lock().unwrap().gateway = self.gateway.clone();
    }

    pub fn sync_monitor_edits_to_gateway(&mut self) {
        {
            let prof = self.gateway.active_profile_mut();
            prof.base_url = self.backend_url.clone();
            if self.api_key != CLAUDE_CODE_SUBSCRIPTION_SENTINEL {
                prof.api_key = self.api_key.clone();
            }
        }
        self.gateway.kv_slots = self.kv_slots;
        self.gateway.ctx_len = self.ctx_len;
        self.gateway.gpu_mode = self.gpu_mode.clone();
        self.gateway.temperature = self.temperature;
        self.gateway.extra_model_dirs = self.extra_model_dirs.clone();
        let _ = self.gateway.save_to_disk(&self.settings_path);
        self.shared.lock().unwrap().gateway = self.gateway.clone();
    }

    /// Saves the active `GatewaySettings`, clears stale models from any previous provider,
    /// probes the selected server/token, syncs allowed models into the active chat,
    /// and posts an explicit error directly into the active chat if the token/server fails.
    pub fn apply_gateway_and_probe(&mut self, clear_previous_models: bool, notify_chat_on_error: bool) {
        self.sync_gateway_fields();
        if let Err(e) = self.gateway.save_to_disk(&self.settings_path) {
            self.logs.warn("settings", e);
        }
        let seq = {
            let mut st = self.shared.lock().unwrap();
            st.gateway_probe_seq = st.gateway_probe_seq.wrapping_add(1);
            st.gateway_busy = true;
            st.gateway = self.gateway.clone();
            st.model_switch_error = None;
            st.gateway_status_note = Some(format!(
                "Connecting to {} & fetching models...",
                self.gateway.active_provider.label()
            ));
            if clear_previous_models {
                st.models.clear();
                st.selected_model_id = self.gateway.active_profile().preferred_model;
            }
            st.gateway_probe_seq
        };
        let (client, monitor, shared, fleet) = (
            self.client.clone(),
            self.monitor.clone(),
            self.shared.clone(),
            self.fleet.clone(),
        );
        let active_chat_id = Some(self.selected_chat_id.clone());
        self.rt.spawn(async move {
            refresh_models_once(
                &client,
                &monitor,
                &shared,
                &fleet,
                active_chat_id,
                notify_chat_on_error,
                Some(seq),
            )
            .await;
        });
    }

    /// Resolves the active provider's API token from process ENV, workspace `.env`/`.env.local`,
    /// `~/.env`, or login shell profile on a background thread (locking Settings inputs while
    /// running), then automatically saves & fetches available models when found.
    pub fn load_env_token_and_probe(&mut self) {
        let provider = self.gateway.active_provider;
        let workspace = self.workspace.clone();
        let settings_path = self.settings_path.clone();
        let seq = {
            let mut st = self.shared.lock().unwrap();
            st.gateway_probe_seq = st.gateway_probe_seq.wrapping_add(1);
            st.gateway_busy = true;
            st.gateway = self.gateway.clone();
            st.gateway_status_note = Some(format!(
                "Loading ENV ({}) for {}...",
                provider.env_key_names().join(", "),
                provider.label()
            ));
            st.gateway_probe_seq
        };

        let (client, monitor, shared, fleet, logs) = (
            self.client.clone(),
            self.monitor.clone(),
            self.shared.clone(),
            self.fleet.clone(),
            self.logs.clone(),
        );
        let active_chat_id = Some(self.selected_chat_id.clone());
        self.rt.spawn(async move {
            let found = tokio::task::spawn_blocking(move || {
                provider.resolve_env_token_with_source(workspace.as_deref(), true)
            })
            .await
            .ok()
            .flatten();

            let Some((token, source)) = found else {
                let mut st = shared.lock().unwrap();
                if st.gateway_probe_seq == seq {
                    st.gateway_busy = false;
                    st.gateway_status_note = Some(format!(
                        "No token found in ENV, .env, or shell profile (checked: {}). Paste key manually and click Save & Connect.",
                        provider.env_key_names().join(", ")
                    ));
                }
                logs.warn(
                    "settings",
                    format!(
                        "Load ENV found no token for {} (checked {})",
                        provider.short_name(),
                        provider.env_key_names().join(", ")
                    ),
                );
                return;
            };

            // Apply token to shared gateway, persist to disk, and queue UI sync
            let gw_to_save = {
                let mut st = shared.lock().unwrap();
                if st.gateway_probe_seq != seq || st.gateway.active_provider != provider {
                    if st.gateway_probe_seq == seq {
                        st.gateway_busy = false;
                    }
                    return;
                }
                st.gateway.profile_mut(provider).api_key = token.clone();
                st.pending_gateway_token = Some((provider, token));
                st.models.clear();
                st.gateway_status_note = Some(format!(
                    "Loaded token from {source} — connecting to {} & fetching models...",
                    provider.label()
                ));
                st.gateway.clone()
            };
            if let Err(e) = gw_to_save.save_to_disk(&settings_path) {
                logs.warn("settings", e);
            }
            logs.info(
                "settings",
                format!("Loaded {} API key from {source}", provider.short_name()),
            );

            refresh_models_once(
                &client,
                &monitor,
                &shared,
                &fleet,
                active_chat_id,
                true,
                Some(seq),
            )
            .await;
        });
    }

    pub fn trigger_refresh_models(&self) {
        let (client, monitor, shared, fleet) = (
            self.client.clone(),
            self.monitor.clone(),
            self.shared.clone(),
            self.fleet.clone(),
        );
        let active_chat_id = Some(self.selected_chat_id.clone());
        self.rt.spawn(async move {
            refresh_models_once(&client, &monitor, &shared, &fleet, active_chat_id, false, None).await;
        });
    }

    pub fn select_gateway_provider(&mut self, provider: LlmProvider) {
        if self.gateway.active_provider == provider {
            return;
        }
        self.gateway.active_provider = provider;
        self.logs
            .info("settings", format!("Switched active LLM gateway to {}", provider.label()));
        self.apply_gateway_and_probe(true, true);
    }

    /// Switches Claude authentication strictly between `Anthropic API Key` and `Claude Code Subscription`.
    pub fn set_claude_auth_mode(&mut self, mode: ClaudeAuthMode) {
        if self.gateway.claude_auth_mode == mode {
            return;
        }
        self.gateway.claude_auth_mode = mode;
        self.logs
            .info("settings", format!("Switched Claude auth mode to {}", mode.label()));
        self.apply_gateway_and_probe(true, false);
    }

    /// Launches Anthropic's official browser login (`claude auth login`) for Claude Pro/Max subscription.
    pub fn start_claude_code_login(&mut self) {
        self.gateway.active_provider = LlmProvider::AnthropicClaude;
        self.gateway.claude_auth_mode = ClaudeAuthMode::ClaudeCodeSubscription;
        self.sync_gateway_fields();
        let _ = self.gateway.save_to_disk(&self.settings_path);
        let seq = {
            let mut st = self.shared.lock().unwrap();
            st.gateway_probe_seq = st.gateway_probe_seq.wrapping_add(1);
            st.gateway_busy = true;
            st.gateway = self.gateway.clone();
            st.model_switch_error = None;
            st.gateway_status_note = Some(
                "Opening browser for Login with Claude Code — finish sign-in in your browser..."
                    .to_string(),
            );
            st.gateway_probe_seq
        };

        let (client, monitor, shared, fleet, logs) = (
            self.client.clone(),
            self.monitor.clone(),
            self.shared.clone(),
            self.fleet.clone(),
            self.logs.clone(),
        );
        let active_chat_id = Some(self.selected_chat_id.clone());
        self.rt.spawn(async move {
            match run_claude_cli_login().await {
                Ok(auth_status) => {
                    logs.info(
                        "settings",
                        format!("Claude Code login succeeded: {}", auth_status.summary_badge()),
                    );
                    {
                        let mut st = shared.lock().unwrap();
                        if st.gateway_probe_seq != seq {
                            return;
                        }
                        st.claude_cli_auth = auth_status;
                        st.gateway_status_note =
                            Some("Signed in to Claude Code — loading subscription models...".to_string());
                    }
                    refresh_models_once(
                        &client,
                        &monitor,
                        &shared,
                        &fleet,
                        active_chat_id,
                        true,
                        Some(seq),
                    )
                    .await;
                }
                Err(err) => {
                    logs.warn("settings", format!("Claude Code login failed: {err}"));
                    let fresh = check_claude_cli_auth().await;
                    let mut st = shared.lock().unwrap();
                    if st.gateway_probe_seq == seq {
                        st.claude_cli_auth = fresh;
                        st.gateway_busy = false;
                        st.gateway_status_note = Some(err);
                    }
                }
            }
        });
    }

    /// Signs out of Claude Code CLI subscription (`claude auth logout`).
    pub fn logout_claude_code(&mut self) {
        let seq = {
            let mut st = self.shared.lock().unwrap();
            st.gateway_probe_seq = st.gateway_probe_seq.wrapping_add(1);
            st.gateway_busy = true;
            st.gateway_status_note = Some("Signing out of Claude Code...".to_string());
            st.gateway_probe_seq
        };
        let (client, monitor, shared, fleet, logs) = (
            self.client.clone(),
            self.monitor.clone(),
            self.shared.clone(),
            self.fleet.clone(),
            self.logs.clone(),
        );
        self.rt.spawn(async move {
            let fresh = run_claude_cli_logout().await.unwrap_or_default();
            logs.info("settings", "Signed out of Claude Code CLI subscription");
            {
                let mut st = shared.lock().unwrap();
                if st.gateway_probe_seq != seq {
                    return;
                }
                st.claude_cli_auth = fresh;
                st.models.clear();
                st.selected_model_id.clear();
            }
            refresh_models_once(&client, &monitor, &shared, &fleet, None, false, Some(seq)).await;
        });
    }

    pub fn trigger_select_or_switch_model(&mut self, model: ColibriModel) {
        self.gateway.active_profile_mut().preferred_model = model.id.clone();
        let _ = self.gateway.save_to_disk(&self.settings_path);
        self.shared.lock().unwrap().gateway = self.gateway.clone();

        if model.is_loaded || self.gateway.active_provider != LlmProvider::Colibri {
            let next_id = self
                .fleet
                .switch_model(&self.selected_chat_id, &model.id, self.workspace.clone());
            if next_id != self.selected_chat_id {
                self.switch_to_chat(next_id);
                self.active_tab = MainTab::Agents;
            }
            let mut st = self.shared.lock().unwrap();
            st.selected_model_id = model.id.clone();
            st.model_switch_error = None;
            self.logs.info(
                "models",
                format!(
                    "Selected {} model '{}'",
                    self.gateway.active_provider.short_name(),
                    model.id
                ),
            );
            return;
        }

        let next_id = self
            .fleet
            .switch_model(&self.selected_chat_id, &model.id, self.workspace.clone());
        if next_id != self.selected_chat_id {
            self.switch_to_chat(next_id);
            self.active_tab = MainTab::Agents;
        }

        let Some(path) = model.local_path.clone() else {
            let mut st = self.shared.lock().unwrap();
            st.selected_model_id = model.id;
            st.model_switch_error = None;
            return;
        };
        let (host, port) = parse_host_port(&self.backend_url);
        let cfg = ServerLaunchConfig {
            model_path: path,
            model_id: model.id.clone(),
            host,
            port,
            kv_slots: self.kv_slots,
            ctx_len: (self.ctx_len > 0).then_some(self.ctx_len),
            gpu_mode: self.gpu_mode.clone(),
        };
        self.fleet.set_kv_slot_concurrency(self.kv_slots);
        {
            let mut st = self.shared.lock().unwrap();
            st.switching_model = Some(model.display_name.clone());
            st.model_switch_error = None;
        }

        let (client, shared, monitor, logs, fleet) = (
            self.client.clone(),
            self.shared.clone(),
            self.monitor.clone(),
            self.logs.clone(),
            self.fleet.clone(),
        );
        let chat_id = self.selected_chat_id.clone();
        self.rt.spawn(async move {
            match client.launch_or_switch_model(cfg).await {
                Ok(new_id) => {
                    refresh_models_once(&client, &monitor, &shared, &fleet, Some(chat_id), false, None).await;
                    let mut st = shared.lock().unwrap();
                    st.selected_model_id = new_id;
                    st.switching_model = None;
                    st.model_switch_error = None;
                }
                Err(err) => {
                    logs.error("models", format!("Model switch failed: {err}"));
                    let mut st = shared.lock().unwrap();
                    st.switching_model = None;
                    st.model_switch_error = Some(err);
                }
            }
        });
    }

    pub fn reload_skills(&mut self) {
        let base_dir = self.workspace_or_fallback();
        let fresh = discover_skills(&base_dir);
        let mut guard = self.skills.lock().unwrap();
        let old = guard.clone();
        *guard = fresh
            .into_iter()
            .map(|mut s| {
                if let Some(prev) = old.iter().find(|o| o.name == s.name) {
                    s.enabled = prev.enabled;
                    s.pinned = prev.pinned;
                    s.strict = prev.strict;
                }
                s
            })
            .collect();
        self.logs.info("skills", format!("Reloaded {} skill(s)", guard.len()));
    }

    pub fn quick_scale_kv_slots(&mut self, target_slots: usize) {
        self.kv_slots = target_slots.clamp(1, 8);
        let active_model = {
            let st = self.shared.lock().unwrap();
            st.models
                .iter()
                .find(|m| m.id == st.selected_model_id && m.local_path.is_some())
                .cloned()
                .or_else(|| st.models.iter().find(|m| m.is_loaded && m.local_path.is_some()).cloned())
        };
        if let Some(mut m) = active_model {
            m.is_loaded = false; // Force clean relaunch with new `--kv-slots`
            self.trigger_select_or_switch_model(m);
        } else {
            self.fleet.set_kv_slot_concurrency(self.kv_slots);
        }
    }
}

async fn refresh_models_once(
    client: &ColibriClient,
    monitor: &SystemMonitor,
    shared: &Arc<Mutex<AsyncSharedState>>,
    fleet: &AgentFleet,
    sync_chat_id: Option<String>,
    notify_chat_on_error: bool,
    explicit_seq: Option<u64>,
) {
    let gw: GatewaySettings = {
        let st = shared.lock().unwrap();
        // Background 5s poller yields while an explicit user Load ENV / Connect probe is running
        if explicit_seq.is_none() && st.gateway_busy {
            return;
        }
        st.gateway.clone()
    };
    let prof = gw.active_profile();
    let provider = gw.active_provider;
    let eff_key = gw.effective_api_key();

    if provider == LlmProvider::AnthropicClaude
        && gw.claude_auth_mode == ClaudeAuthMode::ClaudeCodeSubscription
    {
        let cli_auth = check_claude_cli_auth().await;
        let mut st = shared.lock().unwrap();
        if st.gateway.active_provider == provider {
            st.claude_cli_auth = cli_auth;
        }
    }

    let (health, models, probe_err) = client
        .probe_provider(provider, &prof.base_url, &eff_key, &gw.extra_model_dirs)
        .await;

    // Abort applying results if the user switched providers or triggered a newer probe while in flight
    {
        let mut st = shared.lock().unwrap();
        let stale_seq = explicit_seq.is_some_and(|s| st.gateway_probe_seq != s);
        if st.gateway.active_provider != provider || stale_seq {
            if let Some(s) = explicit_seq
                && st.gateway_probe_seq == s
            {
                st.gateway_busy = false;
            }
            return;
        }
    }

    let online = health.online;
    let kv_slots = health.kv_slots;
    let active_model = health.active_model.clone();
    monitor.update_health(health);
    if online {
        fleet.set_kv_slot_concurrency(kv_slots);
    }

    let chosen = {
        let mut st = shared.lock().unwrap();
        if let Some(s) = explicit_seq
            && st.gateway_probe_seq == s
        {
            st.gateway_busy = false;
        }
        st.models = models;

        if let Some(ref err) = probe_err {
            st.gateway_status_note = Some(err.clone());
            if provider.requires_api_key() || notify_chat_on_error {
                st.model_switch_error = Some(err.clone());
            }
        } else if online {
            st.gateway_status_note = Some(format!(
                "Connected to {} · {} model(s) available",
                provider.label(),
                st.models.len()
            ));
            st.model_switch_error = None;
        }

        // Choose a valid model for the active provider (never keeping an old model ID from another provider!)
        let current_valid = !st.selected_model_id.is_empty()
            && st.models.iter().any(|m| m.is_loaded && m.id == st.selected_model_id);
        if !current_valid && st.switching_model.is_none() {
            if !prof.preferred_model.is_empty()
                && st.models.iter().any(|m| m.id == prof.preferred_model)
            {
                st.selected_model_id = prof.preferred_model.clone();
            } else if let Some(am) = active_model
                .filter(|s| !s.is_empty())
                .filter(|s| st.models.iter().any(|m| m.id == *s))
            {
                st.selected_model_id = am;
            } else if let Some(first) = st.models.iter().find(|m| m.is_loaded).or_else(|| st.models.first()) {
                st.selected_model_id = first.id.clone();
            } else if !online && provider.requires_api_key() {
                st.selected_model_id.clear();
            }
        }
        st.selected_model_id.clone()
    };

    if let Some(ref err) = probe_err
        && notify_chat_on_error
        && let Some(ref cid) = sync_chat_id
    {
        fleet.push_chat_notice(
            cid,
            format!(
                "⚠ {} gateway error: {err}",
                provider.label()
            ),
            true,
        );
    }

    if !chosen.is_empty() {
        // Update the active chat's model if it switched providers or had an outdated model from a different provider
        let valid_ids: Vec<String> = shared.lock().unwrap().models.iter().map(|m| m.id.clone()).collect();
        if let Some(ref cid) = sync_chat_id
            && let Some(c) = fleet.get_chat(cid)
            && (c.model_id.is_empty() || !valid_ids.iter().any(|id| id == &c.model_id))
        {
            fleet.set_chat_model_id(cid, &chosen);
        }
        for c in fleet.snapshot_chats() {
            fleet.bind_initial_model_if_empty(&c.id, &chosen);
        }
    }
}
