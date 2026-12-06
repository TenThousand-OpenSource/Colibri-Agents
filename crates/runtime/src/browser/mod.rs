pub mod cdp;
mod cdp_commands;
pub mod html;
mod interact;
pub mod visual;
mod web_search;

pub use cdp::CdpBrowser;
pub use html::{BrowserLink, normalize_url, parse_html_summary};
pub use visual::{BrowserScreenshot, find_headless_chrome};
pub use web_search::parse_ddg_html_results;

use chrono::{DateTime, Local};
use colibri_ide_core::{LogStore, truncate_str};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkLogEntry {
    pub id: u64,
    pub timestamp: DateTime<Local>,
    pub method: String,
    pub url: String,
    pub status: u16,
    pub latency_ms: u64,
    pub size_bytes: usize,
    pub content_type: String,
    pub headers: Vec<(String, String)>,
    pub body_preview: String,
}

#[derive(Clone)]
pub struct BrowserPage {
    pub url: String,
    pub final_url: String,
    pub status: u16,
    pub latency_ms: u64,
    pub content_type: String,
    pub title: String,
    pub readable_text: String,
    pub raw_body: String,
    pub headers: Vec<(String, String)>,
    pub links: Vec<BrowserLink>,
    pub console_notes: Vec<String>,
    pub screenshot: Option<BrowserScreenshot>,
    pub loaded_at: DateTime<Local>,
}

struct BrowserInner {
    current: Option<BrowserPage>,
    history: Vec<String>,
    history_index: Option<usize>,
    network_log: Vec<NetworkLogEntry>,
    loading: bool,
    interacting: bool,
    last_interaction: Option<String>,
    last_error: Option<String>,
    viewport_width: u32,
    viewport_height: u32,
    chrome_binary: Option<PathBuf>,
    next_id: u64,
}

#[derive(Clone)]
pub struct TestingBrowser {
    http: reqwest::Client,
    inner: Arc<Mutex<BrowserInner>>,
    cdp: CdpBrowser,
    scroll_in_flight: Arc<AtomicBool>,
    logs: LogStore,
}

impl TestingBrowser {
    pub fn new(logs: LogStore) -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(30))
            .user_agent("ColibriAgentsBrowser/1.0")
            .build()
            .expect("failed to build browser http client");

        let chrome_binary = find_headless_chrome();
        if let Some(ref c) = chrome_binary {
            logs.info("browser", format!("Headless visual renderer detected: {}", c.display()));
        }

        let cdp = CdpBrowser::new(logs.clone());
        Self {
            http,
            inner: Arc::new(Mutex::new(BrowserInner {
                current: None,
                history: Vec::new(),
                history_index: None,
                network_log: Vec::new(),
                loading: false,
                interacting: false,
                last_interaction: None,
                last_error: None,
                viewport_width: 1280,
                viewport_height: 800,
                chrome_binary,
                next_id: 1,
            })),
            cdp,
            scroll_in_flight: Arc::new(AtomicBool::new(false)),
            logs,
        }
    }

    pub fn cdp(&self) -> &CdpBrowser {
        &self.cdp
    }

    pub fn current_page(&self) -> Option<BrowserPage> {
        self.inner.lock().unwrap().current.clone()
    }

    pub fn network_log(&self) -> Vec<NetworkLogEntry> {
        self.inner.lock().unwrap().network_log.clone()
    }

    pub fn is_loading(&self) -> bool {
        self.inner.lock().unwrap().loading
    }

    pub fn is_interacting(&self) -> bool {
        self.inner.lock().unwrap().interacting
    }

    pub fn last_interaction(&self) -> Option<String> {
        self.inner.lock().unwrap().last_interaction.clone()
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner.lock().unwrap().last_error.clone()
    }

    pub fn record_error(&self, err: impl Into<String>) {
        let msg = err.into();
        self.logs.warn("browser", &msg);
        self.inner.lock().unwrap().last_error = Some(msg);
    }

    pub fn has_visual_renderer(&self) -> bool {
        self.inner.lock().unwrap().chrome_binary.is_some()
    }

    pub fn viewport(&self) -> (u32, u32) {
        let g = self.inner.lock().unwrap();
        (g.viewport_width, g.viewport_height)
    }

    pub fn set_viewport(&self, w: u32, h: u32) {
        let mut g = self.inner.lock().unwrap();
        g.viewport_width = w.clamp(320, 2560);
        g.viewport_height = h.clamp(320, 1600);
    }

    pub fn can_go_back(&self) -> bool {
        self.inner.lock().unwrap().history_index.is_some_and(|i| i > 0)
    }

    pub fn can_go_forward(&self) -> bool {
        let g = self.inner.lock().unwrap();
        g.history_index.is_some_and(|i| i + 1 < g.history.len())
    }

    pub fn back_url(&self) -> Option<String> {
        let mut g = self.inner.lock().unwrap();
        let idx = g.history_index?;
        if idx == 0 {
            return None;
        }
        g.history_index = Some(idx - 1);
        g.history.get(idx - 1).cloned()
    }

    pub fn forward_url(&self) -> Option<String> {
        let mut g = self.inner.lock().unwrap();
        let idx = g.history_index?;
        if idx + 1 >= g.history.len() {
            return None;
        }
        g.history_index = Some(idx + 1);
        g.history.get(idx + 1).cloned()
    }

    pub fn clear_network_log(&self) {
        self.inner.lock().unwrap().network_log.clear();
    }

    pub async fn navigate(
        &self,
        raw_url: &str,
        render_visual: bool,
        push_history: bool,
    ) -> Result<BrowserPage, String> {
        let url = normalize_url(raw_url);
        {
            let mut g = self.inner.lock().unwrap();
            g.loading = true;
            g.last_error = None;
        }
        self.logs.info("browser", format!("Navigating to {url}"));

        let started = Instant::now();
        let resp = match self.http.get(&url).send().await {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("Failed to load {url}: {e}");
                let mut g = self.inner.lock().unwrap();
                g.loading = false;
                g.last_error = Some(msg.clone());
                self.logs.error("browser", &msg);
                return Err(msg);
            }
        };

        let status = resp.status().as_u16();
        let final_url = resp.url().to_string();
        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let content_type = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| "text/plain".to_string());
        let raw_body = resp.text().await.unwrap_or_default();
        let latency_ms = started.elapsed().as_millis() as u64;

        let is_html = content_type.to_lowercase().contains("html")
            || raw_body.trim_start().starts_with("<!DOCTYPE")
            || raw_body.trim_start().starts_with("<html");

        let (title, readable_text, links) = if is_html {
            parse_html_summary(&raw_body, &final_url)
        } else {
            let pretty = serde_json::from_str::<serde_json::Value>(&raw_body)
                .ok()
                .and_then(|v| serde_json::to_string_pretty(&v).ok())
                .unwrap_or_else(|| raw_body.clone());
            (final_url.clone(), pretty, Vec::new())
        };

        let mut console_notes = Vec::new();
        if status >= 400 {
            console_notes.push(format!("HTTP error status {status} from {final_url}"));
        }

        let screenshot = if render_visual && is_html {
            let (chrome, vw, vh, shot_id) = {
                let mut g = self.inner.lock().unwrap();
                let id = g.next_id;
                g.next_id += 1;
                (g.chrome_binary.clone(), g.viewport_width, g.viewport_height, id)
            };
            match self.render_via_cdp(&final_url, vw, vh, shot_id).await {
                Ok(shot) => Some(shot),
                Err(cdp_err) => {
                    self.logs.warn(
                        "browser",
                        format!("Live CDP render failed ({cdp_err}); falling back to static screenshot"),
                    );
                    if let Some(bin) = chrome {
                        match visual::render_chrome_screenshot(&bin, &final_url, vw, vh, shot_id).await {
                            Ok((shot, notes)) => {
                                console_notes.extend(notes);
                                Some(shot)
                            }
                            Err(e) => {
                                console_notes.push(format!("Visual render note: {e} (CDP: {cdp_err})"));
                                None
                            }
                        }
                    } else {
                        console_notes.push(format!("Visual render unavailable: {cdp_err}"));
                        None
                    }
                }
            }
        } else {
            None
        };

        let net_id = self.next_id();
        let net_entry = NetworkLogEntry {
            id: net_id,
            timestamp: Local::now(),
            method: "GET".to_string(),
            url: final_url.clone(),
            status,
            latency_ms,
            size_bytes: raw_body.len(),
            content_type: content_type.clone(),
            headers: headers.clone(),
            body_preview: truncate_str(&raw_body, 1200),
        };

        let page = BrowserPage {
            url,
            final_url: final_url.clone(),
            status,
            latency_ms,
            content_type,
            title,
            readable_text,
            raw_body,
            headers,
            links,
            console_notes,
            screenshot,
            loaded_at: Local::now(),
        };

        {
            let mut g = self.inner.lock().unwrap();
            g.loading = false;
            g.current = Some(page.clone());
            g.network_log.push(net_entry);
            if g.network_log.len() > 200 {
                g.network_log.remove(0);
            }
            if push_history {
                if let Some(idx) = g.history_index {
                    g.history.truncate(idx + 1);
                }
                g.history.push(final_url);
                g.history_index = Some(g.history.len() - 1);
            }
        }
        Ok(page)
    }

    pub async fn api_request(
        &self,
        method: &str,
        raw_url: &str,
        headers_map: Option<&serde_json::Map<String, serde_json::Value>>,
        body: Option<&str>,
    ) -> Result<NetworkLogEntry, String> {
        let url = normalize_url(raw_url);
        let m = reqwest::Method::from_bytes(method.trim().to_uppercase().as_bytes())
            .map_err(|_| format!("Invalid HTTP method: {method}"))?;

        let started = Instant::now();
        let mut req = self.http.request(m.clone(), &url);
        if let Some(hmap) = headers_map {
            for (k, v) in hmap {
                if let Some(vs) = v.as_str() {
                    req = req.header(k.as_str(), vs);
                }
            }
        }
        if let Some(b) = body
            && !b.is_empty()
        {
            if b.trim_start().starts_with('{') || b.trim_start().starts_with('[') {
                req = req.header("Content-Type", "application/json");
            }
            req = req.body(b.to_string());
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("HTTP {m} {url} failed: {e}"))?;
        let status = resp.status().as_u16();
        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let content_type = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| "text/plain".to_string());
        let text = resp.text().await.unwrap_or_default();
        let latency_ms = started.elapsed().as_millis() as u64;

        let entry = NetworkLogEntry {
            id: self.next_id(),
            timestamp: Local::now(),
            method: m.to_string(),
            url,
            status,
            latency_ms,
            size_bytes: text.len(),
            content_type,
            headers,
            body_preview: truncate_str(&text, 12_000),
        };

        {
            let mut g = self.inner.lock().unwrap();
            g.network_log.push(entry.clone());
            if g.network_log.len() > 200 {
                g.network_log.remove(0);
            }
        }
        self.logs.info(
            "browser",
            format!("{} {} -> {} ({}ms)", entry.method, entry.url, entry.status, entry.latency_ms),
        );
        Ok(entry)
    }

    fn next_id(&self) -> u64 {
        let mut g = self.inner.lock().unwrap();
        let id = g.next_id;
        g.next_id += 1;
        id
    }
}
