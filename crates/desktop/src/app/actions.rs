//! Background Colibri poller, gateway switching, model selection, and skill reloading.

use crate::app::{AsyncSharedState, ColibriAgentApp, MainTab};
use colibri_ide_agent::AgentFleet;
use colibri_ide_core::{
    ColibriModel, GatewaySettings, LlmProvider, ServerLaunchConfig, parse_host_port,
};
use colibri_ide_llm::ColibriClient;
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
                refresh_models_once(&client, &monitor, &shared, &fleet, None, false).await;
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }

    pub fn sync_gateway_fields(&mut self) {
        let prof = self.gateway.active_profile();
        self.backend_url = prof.base_url;
        self.api_key = prof.api_key;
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
            prof.api_key = self.api_key.clone();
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
        {
            let mut st = self.shared.lock().unwrap();
            st.gateway = self.gateway.clone();
            st.model_switch_error = None;
            st.gateway_status_note = Some(format!(
                "Connecting to {}...",
                self.gateway.active_provider.label()
            ));
            if clear_previous_models {
                st.models.clear();
                st.selected_model_id = self.gateway.active_profile().preferred_model;
            }
        }
        let (client, monitor, shared, fleet) = (
            self.client.clone(),
            self.monitor.clone(),
            self.shared.clone(),
            self.fleet.clone(),
        );
        let active_chat_id = Some(self.selected_chat_id.clone());
        self.rt.spawn(async move {
            refresh_models_once(&client, &monitor, &shared, &fleet, active_chat_id, notify_chat_on_error).await;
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
            refresh_models_once(&client, &monitor, &shared, &fleet, active_chat_id, false).await;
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
                    refresh_models_once(&client, &monitor, &shared, &fleet, Some(chat_id), false).await;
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
) {
    let gw: GatewaySettings = shared.lock().unwrap().gateway.clone();
    let prof = gw.active_profile();
    let provider = gw.active_provider;

    let (health, models, probe_err) = client
        .probe_provider(provider, &prof.base_url, &prof.api_key, &gw.extra_model_dirs)
        .await;

    // Abort applying results if the user switched providers while this probe was in flight
    if shared.lock().unwrap().gateway.active_provider != provider {
        return;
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
