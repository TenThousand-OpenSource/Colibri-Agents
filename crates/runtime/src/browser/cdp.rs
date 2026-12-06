//! Pure-Rust RFC-6455 WebSocket + Chrome DevTools Protocol (CDP) interactive browser driver.
//! Enables real SPA clicking, form typing, JS evaluation, live console logs, DOM A11y snapshots,
//! and screenshots via locally installed Chrome/Chromium without embedding WebView.

use crate::browser::visual::find_headless_chrome;
use base64::Engine;
use colibri_ide_core::LogStore;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};
use tokio::sync::Mutex as AsyncMutex;

const MAX_CONSOLE_LOGS: usize = 200;

/// Minimal RFC-6455 text WebSocket client over `tokio::net::TcpStream` for local CDP.
struct WsClient {
    stream: TcpStream,
    read_buf: Vec<u8>,
}

impl WsClient {
    async fn connect(ws_url: &str) -> Result<Self, String> {
        let parsed = url::Url::parse(ws_url).map_err(|e| format!("Invalid WS URL: {e}"))?;
        let host = parsed.host_str().unwrap_or("127.0.0.1");
        let port = parsed.port().unwrap_or(80);
        let path = match parsed.query() {
            Some(q) => format!("{}?{q}", parsed.path()),
            None => parsed.path().to_string(),
        };

        let mut stream = TcpStream::connect((host, port))
            .await
            .map_err(|e| format!("CDP TCP connect failed: {e}"))?;

        let key = base64::engine::general_purpose::STANDARD.encode(uuid::Uuid::new_v4().as_bytes());
        let req = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: {host}:{port}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {key}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(|e| format!("WS handshake write failed: {e}"))?;

        let mut buf = Vec::with_capacity(4096);
        let mut tmp = [0u8; 1024];
        let header_end = loop {
            let n = stream.read(&mut tmp).await.map_err(|e| format!("WS handshake read failed: {e}"))?;
            if n == 0 {
                return Err("CDP WebSocket closed during handshake".into());
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            if buf.len() > 16_384 {
                return Err("WS handshake headers too large".into());
            }
        };

        let headers = String::from_utf8_lossy(&buf[..header_end]);
        if !headers.contains("101") {
            return Err(format!("CDP WebSocket rejected handshake: {}", headers.lines().next().unwrap_or("")));
        }

        // Verify RFC-6455 Sec-WebSocket-Accept
        let mut hasher = Sha1::new();
        hasher.update(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
        let expected_accept = base64::engine::general_purpose::STANDARD.encode(hasher.finalize());
        if !headers.to_lowercase().contains(&expected_accept.to_lowercase()) {
            // Some proxies differ in case only; check raw accept safely
            if !headers.contains(&expected_accept) {
                return Err("Invalid Sec-WebSocket-Accept from Chrome".into());
            }
        }

        let leftover = buf[header_end..].to_vec();
        Ok(Self {
            stream,
            read_buf: leftover,
        })
    }

    async fn send_text(&mut self, text: &str) -> Result<(), String> {
        let payload = text.as_bytes();
        let mask: [u8; 4] = [0x37, 0xFA, 0x21, 0x3D];
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x81); // FIN + text frame
        if payload.len() < 126 {
            frame.push(0x80 | (payload.len() as u8));
        } else if payload.len() <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }
        self.stream
            .write_all(&frame)
            .await
            .map_err(|e| format!("WS send failed: {e}"))
    }

    async fn recv_text(&mut self) -> Result<String, String> {
        let mut assembled = Vec::new();
        loop {
            let (fin, opcode, payload) = self.read_frame().await?;
            match opcode {
                0x1 | 0x0 => {
                    assembled.extend_from_slice(&payload);
                    if fin {
                        return String::from_utf8(assembled)
                            .map_err(|e| format!("Invalid UTF-8 in WS frame: {e}"));
                    }
                }
                0x8 => return Err("CDP WebSocket closed by peer".into()),
                0x9 => {
                    // RFC-6455 Pong response (masked, echoing small ping payload)
                    let ping_bytes = &payload[..payload.len().min(125)];
                    let mask: [u8; 4] = [0x12, 0x34, 0x56, 0x78];
                    let mut pong = Vec::with_capacity(6 + ping_bytes.len());
                    pong.push(0x8A);
                    pong.push(0x80 | (ping_bytes.len() as u8));
                    pong.extend_from_slice(&mask);
                    for (i, &b) in ping_bytes.iter().enumerate() {
                        pong.push(b ^ mask[i & 3]);
                    }
                    let _ = self.stream.write_all(&pong).await;
                }
                _ => {}
            }
        }
    }

    async fn read_exact_buf(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let mut tmp = [0u8; 8192];
        while self.read_buf.len() < n {
            let k = self.stream.read(&mut tmp).await.map_err(|e| format!("WS read failed: {e}"))?;
            if k == 0 {
                return Err("CDP WebSocket EOF".into());
            }
            self.read_buf.extend_from_slice(&tmp[..k]);
        }
        Ok(self.read_buf.drain(..n).collect())
    }

    async fn read_frame(&mut self) -> Result<(bool, u8, Vec<u8>), String> {
        let h = self.read_exact_buf(2).await?;
        let fin = (h[0] & 0x80) != 0;
        let opcode = h[0] & 0x0F;
        let masked = (h[1] & 0x80) != 0;
        let len7 = (h[1] & 0x7F) as usize;
        let len = if len7 < 126 {
            len7
        } else if len7 == 126 {
            let b = self.read_exact_buf(2).await?;
            u16::from_be_bytes([b[0], b[1]]) as usize
        } else {
            let b = self.read_exact_buf(8).await?;
            u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize
        };
        let mask = if masked {
            let m = self.read_exact_buf(4).await?;
            Some([m[0], m[1], m[2], m[3]])
        } else {
            None
        };
        let mut payload = self.read_exact_buf(len).await?;
        if let Some(m) = mask {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= m[i & 3];
            }
        }
        Ok((fin, opcode, payload))
    }
}

pub(super) const SAME_TAB_INTERCEPT_JS: &str = r#"(() => {
    if (window.__colibriSameTabInstalled) return;
    window.__colibriSameTabInstalled = true;
    const origOpen = window.open;
    window.open = function(url) {
        if (typeof url === 'string' && url.length > 0 && !url.startsWith('javascript:')) {
            try { window.location.assign(url); } catch (_) {}
            return window;
        }
        return origOpen ? origOpen.apply(this, arguments) : null;
    };
    document.addEventListener('click', function(e) {
        const a = e.target && e.target.closest ? e.target.closest('a[target]') : null;
        if (a && a.getAttribute('target') && a.getAttribute('target').toLowerCase() !== '_self') {
            a.setAttribute('target', '_self');
        }
    }, true);
})();"#;

struct CdpLiveState {
    chrome: Child,
    ws: WsClient,
    next_id: u64,
    last_url: Option<String>,
}

#[derive(Clone)]
pub struct CdpBrowser {
    live: Arc<AsyncMutex<Option<CdpLiveState>>>,
    console_logs: Arc<Mutex<VecDeque<String>>>,
    logs: LogStore,
}

impl CdpBrowser {
    pub fn new(logs: LogStore) -> Self {
        Self {
            live: Arc::new(AsyncMutex::new(None)),
            console_logs: Arc::new(Mutex::new(VecDeque::with_capacity(MAX_CONSOLE_LOGS))),
            logs,
        }
    }

    pub fn console_logs(&self) -> Vec<String> {
        self.console_logs.lock().unwrap().iter().cloned().collect()
    }

    pub async fn current_url(&self) -> Option<String> {
        let guard = self.live.lock().await;
        guard.as_ref().and_then(|s| s.last_url.clone())
    }

    pub(super) async fn set_last_url(&self, url: String) {
        if let Some(state) = self.live.lock().await.as_mut() {
            state.last_url = Some(url);
        }
    }

    async fn ensure_connected(&self) -> Result<(), String> {
        let mut guard = self.live.lock().await;
        if let Some(state) = guard.as_mut() {
            match state.chrome.try_wait() {
                Ok(None) => return Ok(()),
                _ => {
                    self.logs.warn("cdp", "Chrome CDP process exited; reconnecting...");
                    *guard = None;
                }
            }
        }
        let chrome_bin = find_headless_chrome()
            .ok_or_else(|| "Google Chrome / Chromium not found for interactive CDP mode".to_string())?;

        // Reserve an ephemeral free port on localhost
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("Cannot bind local CDP port: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        drop(listener);

        let user_data = std::env::temp_dir().join(format!("colibri-cdp-{}", uuid::Uuid::new_v4().simple()));
        let child = Command::new(&chrome_bin)
            .args([
                "--headless=new",
                "--disable-gpu",
                "--no-first-run",
                "--no-default-browser-check",
                "--remote-allow-origins=*",
                "--force-device-scale-factor=1",
                "--disable-blink-features=AutomationControlled",
                "--window-size=1280,820",
                &format!("--remote-debugging-port={port}"),
                &format!("--user-data-dir={}", user_data.display()),
                "about:blank",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("Failed spawning Chrome for CDP: {e}"))?;

        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| e.to_string())?;

        let mut ws_url = None;
        for _ in 0..60 {
            if let Ok(resp) = http.get(format!("http://127.0.0.1:{port}/json/list")).send().await
                && let Ok(list) = resp.json::<Vec<Value>>().await
                && let Some(u) = list
                    .iter()
                    .find(|t| t["type"].as_str() == Some("page"))
                    .and_then(|t| t["webSocketDebuggerUrl"].as_str())
            {
                ws_url = Some(u.to_string());
                break;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        let ws_url = ws_url.ok_or_else(|| "Chrome CDP target did not become ready in time".to_string())?;
        let ws = WsClient::connect(&ws_url).await?;

        let mut state = CdpLiveState {
            chrome: child,
            ws,
            next_id: 1,
            last_url: None,
        };
        let _ = state
            .ws
            .send_text(&json!({ "id": 1, "method": "Page.enable", "params": {} }).to_string())
            .await;
        let _ = state
            .ws
            .send_text(&json!({ "id": 2, "method": "Runtime.enable", "params": {} }).to_string())
            .await;
        let _ = state
            .ws
            .send_text(&json!({ "id": 3, "method": "Emulation.setFocusEmulationEnabled", "params": { "enabled": true } }).to_string())
            .await;
        let _ = state
            .ws
            .send_text(&json!({ "id": 4, "method": "Page.bringToFront", "params": {} }).to_string())
            .await;
        let _ = state
            .ws
            .send_text(&json!({ "id": 5, "method": "Page.addScriptToEvaluateOnNewDocument", "params": { "source": SAME_TAB_INTERCEPT_JS } }).to_string())
            .await;
        state.next_id = 6;
        *guard = Some(state);
        self.logs.info("cdp", format!("Connected interactive Chrome DevTools session on port {port}"));
        Ok(())
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.ensure_connected().await?;
        let mut guard = self.live.lock().await;
        let state = guard.as_mut().ok_or_else(|| "CDP not connected".to_string())?;
        let id = state.next_id;
        state.next_id += 1;

        let req = json!({ "id": id, "method": method, "params": params }).to_string();
        if let Err(e) = state.ws.send_text(&req).await {
            *guard = None;
            return Err(e);
        }

        let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
        loop {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            if rem.is_zero() {
                return Err(format!("CDP call `{method}` timed out"));
            }
            let raw = match tokio::time::timeout(rem, state.ws.recv_text()).await {
                Ok(Ok(t)) => t,
                Ok(Err(e)) => {
                    *guard = None;
                    return Err(e);
                }
                Err(_) => return Err(format!("CDP call `{method}` timed out")),
            };
            let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if let Some(ev_method) = msg.get("method").and_then(|v| v.as_str()) {
                self.capture_event(ev_method, &msg["params"]);
            }
            if msg.get("id").and_then(|v| v.as_u64()) == Some(id) {
                if let Some(err) = msg.get("error") {
                    return Err(format!("CDP {method} error: {err}"));
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    fn capture_event(&self, method: &str, params: &Value) {
        let entry = match method {
            "Runtime.consoleAPICalled" => {
                let level = params["type"].as_str().unwrap_or("log");
                let text = params["args"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .map(|a| a["value"].as_str().map(str::to_string).unwrap_or_else(|| a["description"].as_str().unwrap_or("").to_string()))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                Some(format!("[console.{level}] {text}"))
            }
            "Runtime.exceptionThrown" => {
                let text = params.pointer("/exceptionDetails/text").and_then(|v| v.as_str()).unwrap_or("JS Exception");
                Some(format!("[pageerror] {text}"))
            }
            _ => None,
        };
        if let Some(line) = entry {
            let mut logs = self.console_logs.lock().unwrap();
            if logs.len() >= MAX_CONSOLE_LOGS {
                logs.pop_front();
            }
            logs.push_back(line);
        }
    }
}
