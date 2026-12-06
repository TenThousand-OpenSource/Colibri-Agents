use base64::Engine;
use chrono::{DateTime, Local};
use colibri_ide_core::LogStore;
use image::imageops::FilterType;
use std::io::Cursor;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::process::Command;

#[derive(Clone)]
pub struct ScreenFrame {
    pub id: u64,
    pub captured_at: DateTime<Local>,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub jpeg_base64: String,
    pub saved_path: PathBuf,
    pub active_app: String,
    pub active_window: String,
}

#[derive(Debug, Clone)]
pub struct ScreenConfig {
    pub live_sharing: bool,
    pub attach_to_agents: bool,
    pub display_index: u32,
    pub interval_ms: u64,
    pub max_dimension: u32,
}

impl Default for ScreenConfig {
    fn default() -> Self {
        Self {
            live_sharing: false,
            attach_to_agents: false,
            display_index: 1,
            interval_ms: 1500,
            max_dimension: 1280,
        }
    }
}

struct ScreenInner {
    config: ScreenConfig,
    latest: Option<ScreenFrame>,
    history: Vec<ScreenFrame>,
    next_id: u64,
    last_error: Option<String>,
    in_flight: bool,
}

#[derive(Clone)]
pub struct ScreenManager {
    inner: Arc<Mutex<ScreenInner>>,
    logs: LogStore,
}

impl ScreenManager {
    pub fn new(logs: LogStore) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ScreenInner {
                config: ScreenConfig::default(),
                latest: None,
                history: Vec::new(),
                next_id: 1,
                last_error: None,
                in_flight: false,
            })),
            logs,
        }
    }

    pub fn config(&self) -> ScreenConfig {
        self.inner.lock().unwrap().config.clone()
    }

    pub fn set_config(&self, cfg: ScreenConfig) {
        self.inner.lock().unwrap().config = cfg;
    }

    pub fn latest(&self) -> Option<ScreenFrame> {
        self.inner.lock().unwrap().latest.clone()
    }

    pub fn history(&self) -> Vec<ScreenFrame> {
        self.inner.lock().unwrap().history.clone()
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner.lock().unwrap().last_error.clone()
    }

    pub fn is_capturing(&self) -> bool {
        self.inner.lock().unwrap().in_flight
    }

    pub fn start_live_loop(&self, rt: &tokio::runtime::Handle) {
        let mgr = self.clone();
        rt.spawn(async move {
            loop {
                let cfg = mgr.config();
                if cfg.live_sharing {
                    let _ = mgr.capture_once(Some(cfg.display_index)).await;
                    tokio::time::sleep(std::time::Duration::from_millis(cfg.interval_ms.max(400)))
                        .await;
                } else {
                    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                }
            }
        });
    }

    pub async fn capture_once(&self, display_index: Option<u32>) -> Result<ScreenFrame, String> {
        {
            let mut g = self.inner.lock().unwrap();
            if g.in_flight {
                return g
                    .latest
                    .clone()
                    .ok_or_else(|| "Capture already in progress".to_string());
            }
            g.in_flight = true;
        }

        let res = self.capture_impl(display_index).await;

        {
            let mut g = self.inner.lock().unwrap();
            g.in_flight = false;
            match &res {
                Ok(frame) => {
                    g.last_error = None;
                    g.latest = Some(frame.clone());
                    g.history.push(frame.clone());
                    if g.history.len() > 12 {
                        g.history.remove(0);
                    }
                }
                Err(e) => g.last_error = Some(e.clone()),
            }
        }
        res
    }

    async fn capture_impl(&self, display_index: Option<u32>) -> Result<ScreenFrame, String> {
        let cfg = self.config();
        let display = display_index.unwrap_or(cfg.display_index);
        let dir = std::env::temp_dir().join("colibri-ide-screens");
        let _ = std::fs::create_dir_all(&dir);

        let id = {
            let mut g = self.inner.lock().unwrap();
            let id = g.next_id;
            g.next_id += 1;
            id
        };
        let out_path = dir.join(format!("screen-{id}.png"));
        let (active_app, active_window) = detect_active_window().await;

        capture_os_screen(&out_path, display).await?;

        let max_dim = cfg.max_dimension.clamp(320, 1920);
        let path_clone = out_path.clone();
        let (width, height, rgba, jpeg_base64) = tokio::task::spawn_blocking(move || {
            let img = image::open(&path_clone)
                .map_err(|e| format!("Failed to decode screenshot PNG: {e}"))?;
            let resized = if img.width() > max_dim || img.height() > max_dim {
                img.resize(max_dim, max_dim, FilterType::Triangle)
            } else {
                img
            };
            let rgba_img = resized.to_rgba8();
            let (w, h) = rgba_img.dimensions();
            let mut jpeg_bytes = Cursor::new(Vec::new());
            resized
                .to_rgb8()
                .write_to(&mut jpeg_bytes, image::ImageFormat::Jpeg)
                .map_err(|e| format!("JPEG encode error: {e}"))?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(jpeg_bytes.into_inner());
            Ok::<_, String>((w as usize, h as usize, rgba_img.into_raw(), b64))
        })
        .await
        .map_err(|e| format!("Image worker error: {e}"))??;

        self.logs.debug(
            "screen",
            format!("Captured frame #{id} ({width}x{height}) app='{active_app}'"),
        );

        Ok(ScreenFrame {
            id,
            captured_at: Local::now(),
            width,
            height,
            rgba,
            jpeg_base64,
            saved_path: out_path,
            active_app,
            active_window,
        })
    }
}

async fn capture_os_screen(out_path: &PathBuf, display: u32) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("screencapture");
        cmd.arg("-x").arg("-t").arg("png");
        if display > 0 {
            cmd.arg("-D").arg(display.to_string());
        }
        let out = cmd
            .arg(out_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| format!("Failed to invoke screencapture: {e}"))?;
        if !out.status.success() || !out_path.is_file() {
            return Err(format!(
                "Screen capture failed (grant Screen Recording permission in System Settings): {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let _ = display;
        let ok = Command::new("grim").arg(out_path).status().await.is_ok_and(|s| s.success())
            || Command::new("scrot").arg(out_path).status().await.is_ok_and(|s| s.success());
        if ok && out_path.is_file() {
            Ok(())
        } else {
            Err("Install `grim` (Wayland) or `scrot` (X11) for screen capture".to_string())
        }
    }
    #[cfg(target_os = "windows")]
    {
        let _ = (out_path, display);
        Err("Windows screen capture not yet configured".to_string())
    }
}

pub async fn detect_active_window() -> (String, String) {
    #[cfg(target_os = "macos")]
    {
        let script = r#"
            tell application "System Events"
                set frontApp to first application process whose frontmost is true
                set appName to name of frontApp
                set winTitle to ""
                try
                    set winTitle to name of front window of frontApp
                end try
                return appName & "|||" & winTitle
            end tell
        "#;
        if let Ok(out) = Command::new("osascript")
            .args(["-e", script])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .await
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if let Some((app, win)) = text.split_once("|||") {
                return (app.trim().to_string(), win.trim().to_string());
            }
            if !text.is_empty() {
                return (text, String::new());
            }
        }
    }
    ("Desktop".to_string(), String::new())
}
