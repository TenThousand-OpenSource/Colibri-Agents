use crate::anthropic::{curated_claude_models, fetch_anthropic_models};
use crate::claude_cli::{check_claude_cli_auth, curated_claude_subscription_models};
use colibri_ide_core::{
    CLAUDE_CODE_SUBSCRIPTION_SENTINEL, ColibriHealth, ColibriModel, LlmProvider, LogStore,
    dir_size_quick, prettify_model_id,
};
use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

/// Builds a clean OpenAI-compatible endpoint URL without duplicating `/v1` or `/openai` segments.
pub fn openai_endpoint(base_url: &str, suffix: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let sfx = suffix.trim_start_matches('/');
    if base.ends_with("/v1")
        || base.ends_with("/openai")
        || base.ends_with("/v1beta")
        || base.ends_with("/v1beta/openai")
    {
        format!("{base}/{sfx}")
    } else {
        format!("{base}/v1/{sfx}")
    }
}

#[derive(Clone)]
pub struct ColibriClient {
    pub(crate) http: reqwest::Client,
    pub(crate) logs: LogStore,
}

impl ColibriClient {
    pub fn new(logs: LogStore) -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .expect("failed to construct reqwest client");
        Self { http, logs }
    }

    pub async fn fetch_health(&self, base_url: &str, api_key: &str) -> ColibriHealth {
        let url = format!("{}/health", base_url.trim_end_matches('/'));
        let mut req = self.http.get(&url).timeout(Duration::from_secs(3));
        if !api_key.is_empty() {
            req = req.bearer_auth(api_key);
        }
        let Ok(resp) = req.send().await else {
            return ColibriHealth {
                online: false,
                status: "offline".to_string(),
                kv_slots: 1,
                ..Default::default()
            };
        };

        let ok = resp.status().is_success();
        let status_code = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        let status = body
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or(if ok { "ready" } else { "loading" })
            .to_string();

        ColibriHealth {
            online: ok,
            status: if ok {
                status
            } else {
                format!("{status} ({status_code})")
            },
            active_model: body
                .get("model_id")
                .or_else(|| body.get("model"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
            context_tokens: body
                .get("context_tokens")
                .or_else(|| body.get("context_length"))
                .or_else(|| body.get("n_ctx"))
                .or_else(|| body.get("max_model_len"))
                .and_then(|v| v.as_u64())
                .filter(|&c| c > 0),
            live_prompt_tokens: body
                .pointer("/live/0/prompt_tokens")
                .and_then(|v| v.as_u64())
                .map(|p| {
                    let gen_tok = body.pointer("/live/0/tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                    p.saturating_add(gen_tok)
                })
                .filter(|&t| t > 0),
            max_tokens: body.get("max_tokens").and_then(|v| v.as_u64()),
            kv_slots: body
                .get("kv_slots")
                .or_else(|| body.pointer("/scheduler/capacity"))
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .max(1) as usize,
            active_requests: body
                .pointer("/scheduler/active")
                .or_else(|| body.get("active"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize,
            queued_requests: body
                .pointer("/scheduler/queued")
                .or_else(|| body.get("queued"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize,
            context_compaction: body
                .get("context_compaction")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            last_tps: body
                .pointer("/turn/tps")
                .or_else(|| body.pointer("/stats/tok_per_sec"))
                .or_else(|| body.get("tok_per_sec"))
                .and_then(|v| v.as_f64()),
            engine_rss_gb: body
                .pointer("/system/engine_rss_gb")
                .or_else(|| body.pointer("/process/rss_gb"))
                .and_then(|v| v.as_f64()),
        }
    }

    pub async fn fetch_loaded_models(&self, base_url: &str, api_key: &str) -> Vec<ColibriModel> {
        let url = openai_endpoint(base_url, "models");
        let mut req = self.http.get(&url).timeout(Duration::from_secs(6));
        if !api_key.trim().is_empty() {
            req = req.bearer_auth(api_key.trim());
        }
        let Ok(resp) = req.send().await else {
            return Vec::new();
        };
        if !resp.status().is_success() {
            return Vec::new();
        }
        let Ok(body) = resp.json::<Value>().await else {
            return Vec::new();
        };
        let Some(data) = body.get("data").and_then(|v| v.as_array()) else {
            return Vec::new();
        };

        data.iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?.to_string();
                let caps: Vec<&str> = item
                    .get("capabilities")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
                    .unwrap_or_default();
                let mods: Vec<&str> = item
                    .get("input_modalities")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
                    .unwrap_or_default();
                Some(ColibriModel {
                    display_name: prettify_model_id(&id),
                    id,
                    local_path: None,
                    family: item
                        .get("architecture")
                        .or_else(|| item.get("family"))
                        .or_else(|| item.get("owned_by"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("openai")
                        .to_string(),
                    size_bytes: 0,
                    context_length: item
                        .get("context_tokens")
                        .or_else(|| item.get("context_length"))
                        .or_else(|| item.get("max_model_len"))
                        .or_else(|| item.get("n_ctx"))
                        .and_then(|v| v.as_u64())
                        .filter(|&c| c > 0),
                    supports_vision: mods.contains(&"image") || caps.contains(&"vision"),
                    supports_tools: true,
                    is_loaded: true,
                    is_gguf: false,
                })
            })
            .collect()
    }

    /// Provider-aware health & model probe supporting Colibri, Ollama, llama.cpp, LM Studio,
    /// Custom OpenAI servers, OpenAI, Anthropic/Claude Code, DeepSeek, and Google Gemini.
    pub async fn probe_provider(
        &self,
        provider: LlmProvider,
        base_url: &str,
        api_key: &str,
        extra_dirs: &[PathBuf],
    ) -> (ColibriHealth, Vec<ColibriModel>, Option<String>) {
        match provider {
            LlmProvider::Colibri => {
                let health = self.fetch_health(base_url, api_key).await;
                let models = self.refresh_all_models(base_url, api_key, extra_dirs).await;
                let err = (!health.online).then(|| format!("Colibri offline at {base_url}"));
                (health, models, err)
            }
            LlmProvider::AnthropicClaude => {
                if api_key.trim() == CLAUDE_CODE_SUBSCRIPTION_SENTINEL {
                    let cli = check_claude_cli_auth().await;
                    if !cli.cli_installed {
                        return (
                            ColibriHealth {
                                online: false,
                                status: "CLI not installed".into(),
                                kv_slots: 4,
                                ..Default::default()
                            },
                            Vec::new(),
                            Some(cli.raw_note),
                        );
                    }
                    if !cli.logged_in {
                        return (
                            ColibriHealth {
                                online: false,
                                status: "login required".into(),
                                kv_slots: 4,
                                ..Default::default()
                            },
                            Vec::new(),
                            Some("Claude Code subscription is not signed in. Click 'Login with Claude Code' in Settings.".into()),
                        );
                    }
                    let list = curated_claude_subscription_models();
                    let active = list.first().map(|m| m.id.clone());
                    return (
                        ColibriHealth {
                            online: true,
                            status: format!("ready ({})", cli.summary_badge()),
                            active_model: active,
                            kv_slots: 4,
                            ..Default::default()
                        },
                        list,
                        None,
                    );
                }
                if api_key.trim().is_empty() {
                    return (
                        ColibriHealth {
                            online: false,
                            status: "token required".into(),
                            kv_slots: 4,
                            ..Default::default()
                        },
                        Vec::new(),
                        Some("Anthropic API key is missing. Enter your key or switch to Claude Code Subscription in Settings.".into()),
                    );
                }
                match fetch_anthropic_models(&self.http, base_url, api_key).await {
                    Ok(mut list) => {
                        if list.is_empty() {
                            list = curated_claude_models();
                        }
                        let active = list.first().map(|m| m.id.clone());
                        (
                            ColibriHealth {
                                online: true,
                                status: "ready (Claude API)".into(),
                                active_model: active,
                                kv_slots: 4,
                                ..Default::default()
                            },
                            list,
                            None,
                        )
                    }
                    Err(e) => {
                        // Do NOT pretend a fake/invalid token works: return offline + empty model list + explicit error!
                        (
                            ColibriHealth {
                                online: false,
                                status: "auth error".into(),
                                kv_slots: 4,
                                ..Default::default()
                            },
                            Vec::new(),
                            Some(format!("Claude / Anthropic token error: {e}")),
                        )
                    }
                }
            }
            other => {
                if other.requires_api_key() && api_key.trim().is_empty() {
                    return (
                        ColibriHealth {
                            online: false,
                            status: "token required".into(),
                            kv_slots: 4,
                            ..Default::default()
                        },
                        Vec::new(),
                        Some(format!("{} API token is missing. Open ⚙ Settings and enter a valid token.", other.short_name())),
                    );
                }
                let url = openai_endpoint(base_url, "models");
                let mut req = self.http.get(&url).timeout(Duration::from_secs(7));
                if !api_key.trim().is_empty() {
                    req = req.bearer_auth(api_key.trim());
                }
                let (ok, err_opt) = match req.send().await {
                    Ok(r) if r.status().is_success() => (true, None),
                    Ok(r) => {
                        let st = r.status();
                        let txt = r.text().await.unwrap_or_default();
                        let hint = if st.as_u16() == 401 || st.as_u16() == 403 || st.as_u16() == 400 {
                            format!("Invalid or rejected {} token (HTTP {st}): {txt}", other.short_name())
                        } else {
                            format!("{} HTTP {st}: {txt}", other.short_name())
                        };
                        (false, Some(hint))
                    }
                    Err(e) => (false, Some(format!("Cannot reach {} at {url}: {e}", other.short_name()))),
                };

                if !ok {
                    return (
                        ColibriHealth {
                            online: false,
                            status: if other.requires_api_key() { "auth / connection error".into() } else { "offline".into() },
                            kv_slots: if other.is_local() { 1 } else { 4 },
                            ..Default::default()
                        },
                        Vec::new(),
                        err_opt,
                    );
                }

                let mut models = self.fetch_loaded_models(base_url, api_key).await;
                if other == LlmProvider::OpenAi {
                    // Keep chat/reasoning models returned for this user's token
                    let filtered: Vec<ColibriModel> = models
                        .iter()
                        .filter(|m| {
                            let id = m.id.to_lowercase();
                            id.starts_with("gpt-")
                                || id.starts_with("o1")
                                || id.starts_with("o3")
                                || id.starts_with("o4")
                                || id.contains("codex")
                                || id.contains("chatgpt")
                        })
                        .cloned()
                        .collect();
                    if !filtered.is_empty() {
                        models = filtered;
                    }
                    models.sort_by(|a, b| b.id.cmp(&a.id));
                } else if other == LlmProvider::Gemini {
                    // Strip `models/` prefix Gemini's OpenAI endpoint returns & hide non-chat endpoints
                    for m in &mut models {
                        if let Some(clean) = m.id.strip_prefix("models/").map(str::to_string) {
                            m.display_name = clean.clone();
                            m.id = clean;
                        }
                        m.supports_vision = true;
                    }
                    models.retain(|m| {
                        let lo = m.id.to_lowercase();
                        lo.contains("gemini")
                            && !lo.contains("embedding")
                            && !lo.contains("aqa")
                            && !lo.contains("imagen")
                            && !lo.contains("veo")
                            && !lo.contains("tts")
                    });
                }
                if models.is_empty() && other.requires_api_key() {
                    models = curated_models_for_provider(other);
                }
                // For llama.cpp local server, also check `/health` for n_ctx if available
                let mut ctx_tokens = None;
                if other == LlmProvider::LlamaCpp {
                    ctx_tokens = self.fetch_health(base_url, api_key).await.context_tokens;
                }
                let active = models.first().map(|m| m.id.clone());
                let kv = if other.is_local() { 1 } else { 4 };
                (
                    ColibriHealth {
                        online: true,
                        status: format!("ready ({})", other.short_name()),
                        active_model: active,
                        context_tokens: ctx_tokens,
                        kv_slots: kv,
                        ..Default::default()
                    },
                    models,
                    None,
                )
            }
        }
    }

    pub async fn refresh_all_models(
        &self,
        base_url: &str,
        api_key: &str,
        extra_dirs: &[PathBuf],
    ) -> Vec<ColibriModel> {
        let mut loaded = self.fetch_loaded_models(base_url, api_key).await;
        let local = discover_local_models(extra_dirs);

        for m in &mut loaded {
            if let Some(loc) = local.iter().find(|l| {
                l.id.eq_ignore_ascii_case(&m.id)
                    || l.display_name.eq_ignore_ascii_case(&m.display_name)
                    || m.id.to_lowercase().contains(&l.id.to_lowercase())
            }) {
                m.local_path = loc.local_path.clone();
                m.size_bytes = loc.size_bytes;
                m.is_gguf = loc.is_gguf;
                if m.family == "colibri" && !loc.family.is_empty() {
                    m.family = loc.family.clone();
                }
            }
        }

        for loc in local {
            let exists = loaded.iter().any(|m| {
                m.id.eq_ignore_ascii_case(&loc.id)
                    || m.local_path.as_ref() == loc.local_path.as_ref()
            });
            if !exists {
                loaded.push(loc);
            }
        }
        loaded
    }
}

pub fn discover_local_models(extra_dirs: &[PathBuf]) -> Vec<ColibriModel> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join("colibri-models"));
    }
    for d in extra_dirs {
        if !roots.contains(d) {
            roots.push(d.clone());
        }
    }

    let mut models = Vec::new();
    let mut seen = HashSet::new();

    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let has_config = path.join("config.json").is_file();
            let has_gguf = path.join("gguf.json").is_file();
            if !has_config && !has_gguf && !name.ends_with(".colibri") {
                continue;
            }
            let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !seen.insert(canonical.clone()) {
                continue;
            }

            let id = name.strip_suffix(".colibri").unwrap_or(name).to_string();
            let mut family = "colibri".to_string();
            let mut supports_vision = false;

            if let Ok(cfg_text) = std::fs::read_to_string(path.join("config.json"))
                && let Ok(cfg) = serde_json::from_str::<Value>(&cfg_text)
            {
                if let Some(mt) = cfg
                    .get("model_type")
                    .or_else(|| cfg.pointer("/text_config/model_type"))
                    .and_then(|v| v.as_str())
                {
                    family = mt.to_string();
                }
                supports_vision = cfg.get("vision_config").is_some();
            }

            models.push(ColibriModel {
                display_name: prettify_model_id(&id),
                id,
                local_path: Some(canonical),
                family,
                size_bytes: dir_size_quick(&path),
                // Do not treat theoretical `max_position_embeddings` (e.g. 1M) as live runtime context;
                // real runtime context limit comes exclusively from the live server's `/health` or `/v1/models`.
                context_length: None,
                supports_vision,
                supports_tools: true,
                is_loaded: false,
                is_gguf: has_gguf,
            });
        }
    }

    models.sort_by(|a, b| a.display_name.cmp(&b.display_name));
    models
}

fn curated_models_for_provider(provider: LlmProvider) -> Vec<ColibriModel> {
    let entries: &[(&str, &str, bool)] = match provider {
        LlmProvider::OpenAi => &[
            ("gpt-4.1", "GPT-4.1", true),
            ("gpt-4o", "GPT-4o", true),
            ("o4-mini", "o4-mini", true),
            ("o3", "o3", true),
        ],
        LlmProvider::DeepSeek => &[
            ("deepseek-chat", "DeepSeek Chat (V3)", false),
            ("deepseek-reasoner", "DeepSeek Reasoner (R1)", false),
        ],
        LlmProvider::Gemini => &[
            ("gemini-2.5-pro", "Gemini 2.5 Pro", true),
            ("gemini-2.5-flash", "Gemini 2.5 Flash", true),
            ("gemini-2.5-flash-lite", "Gemini 2.5 Flash-Lite", true),
        ],
        LlmProvider::AnthropicClaude => return curated_claude_models(),
        _ => &[],
    };
    entries
        .iter()
        .map(|(id, label, vision)| ColibriModel {
            id: (*id).to_string(),
            display_name: (*label).to_string(),
            local_path: None,
            family: provider.short_name().to_lowercase(),
            size_bytes: 0,
            context_length: None,
            supports_vision: *vision,
            supports_tools: true,
            is_loaded: true,
            is_gguf: false,
        })
        .collect()
}
