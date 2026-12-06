//! iOS Simulator (`xcrun simctl`) and Android Emulator/Device (`adb` / `emulator`) runtime bridge.

pub mod android;
pub mod ios;

use colibri_ide_core::LogStore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MobilePlatform {
    Ios,
    Android,
}

impl MobilePlatform {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ios => "iOS",
            Self::Android => "Android",
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "ios" | "iphone" | "ipad" | "simulator" | "sim" => Some(Self::Ios),
            "android" | "adb" | "avd" | "emulator" => Some(Self::Android),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileDevice {
    /// iOS UDID, Android adb serial (`emulator-5554`), or AVD name (`avd:Pixel_8`).
    pub id: String,
    pub name: String,
    pub platform: MobilePlatform,
    pub runtime: String,
    /// `"Booted"`, `"Shutdown"`, `"Device"`, `"AVD (Stopped)"`, etc.
    pub state: String,
    pub is_emulator: bool,
}

impl MobileDevice {
    pub fn is_booted(&self) -> bool {
        matches!(self.state.as_str(), "Booted" | "Device" | "Online")
    }
}

#[derive(Clone)]
pub struct MobileScreenshot {
    pub id: u64,
    pub device_id: String,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub saved_path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileUiNode {
    pub index: usize,
    pub role: String,
    pub text: String,
    pub resource_id: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl MobileUiNode {
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

struct MobileInner {
    devices: Vec<MobileDevice>,
    selected_id: Option<String>,
    screenshot: Option<MobileScreenshot>,
    ui_tree: Vec<MobileUiNode>,
    device_logs: Vec<String>,
    loading: bool,
    last_error: Option<String>,
    next_shot_id: u64,
}

#[derive(Clone)]
pub struct MobileManager {
    inner: Arc<Mutex<MobileInner>>,
    logs: LogStore,
}

impl MobileManager {
    pub fn new(logs: LogStore) -> Self {
        Self {
            inner: Arc::new(Mutex::new(MobileInner {
                devices: Vec::new(),
                selected_id: None,
                screenshot: None,
                ui_tree: Vec::new(),
                device_logs: Vec::new(),
                loading: false,
                last_error: None,
                next_shot_id: 1,
            })),
            logs,
        }
    }

    pub fn snapshot_devices(&self) -> Vec<MobileDevice> {
        self.inner.lock().unwrap().devices.clone()
    }

    pub fn selected_device(&self) -> Option<MobileDevice> {
        let g = self.inner.lock().unwrap();
        g.selected_id
            .as_deref()
            .and_then(|id| g.devices.iter().find(|d| d.id == id))
            .or_else(|| g.devices.iter().find(|d| d.is_booted()))
            .or_else(|| g.devices.first())
            .cloned()
    }

    pub fn select_device(&self, id: String) {
        self.inner.lock().unwrap().selected_id = Some(id);
    }

    pub fn latest_screenshot(&self) -> Option<MobileScreenshot> {
        self.inner.lock().unwrap().screenshot.clone()
    }

    pub fn latest_ui_tree(&self) -> Vec<MobileUiNode> {
        self.inner.lock().unwrap().ui_tree.clone()
    }

    pub fn latest_logs(&self) -> Vec<String> {
        self.inner.lock().unwrap().device_logs.clone()
    }

    pub fn is_loading(&self) -> bool {
        self.inner.lock().unwrap().loading
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner.lock().unwrap().last_error.clone()
    }

    fn set_loading(&self, val: bool) {
        self.inner.lock().unwrap().loading = val;
    }

    fn set_error(&self, err: Option<String>) {
        if let Some(ref e) = err {
            self.logs.warn("mobile", e);
        }
        self.inner.lock().unwrap().last_error = err;
    }

    /// Discovers available iOS Simulators, running Android devices/emulators, and installed AVDs in parallel.
    pub async fn refresh_devices(&self) -> Vec<MobileDevice> {
        self.set_loading(true);
        let (ios_res, and_res) = tokio::join!(
            ios::list_ios_simulators(),
            android::list_android_devices_and_avds(),
        );
        let mut combined = Vec::new();
        if let Ok(list) = ios_res {
            combined.extend(list);
        }
        if let Ok(list) = and_res {
            combined.extend(list);
        }
        // Sort booted devices first, then by platform & name
        combined.sort_by(|a, b| {
            b.is_booted()
                .cmp(&a.is_booted())
                .then_with(|| a.platform.label().cmp(b.platform.label()))
                .then_with(|| a.name.cmp(&b.name))
        });

        let count = combined.len();
        {
            let mut g = self.inner.lock().unwrap();
            g.devices = combined.clone();
            g.loading = false;
            if g.selected_id.is_none()
                && let Some(first) = g.devices.iter().find(|d| d.is_booted()).or_else(|| g.devices.first())
            {
                g.selected_id = Some(first.id.clone());
            }
        }
        self.logs.info("mobile", format!("Discovered {count} iOS/Android device(s) & simulator(s)"));
        combined
    }

    pub async fn resolve_device(
        &self,
        platform: Option<MobilePlatform>,
        device_id: Option<&str>,
    ) -> Result<MobileDevice, String> {
        let mut list = self.snapshot_devices();
        if list.is_empty() {
            list = self.refresh_devices().await;
        }
        if let Some(id) = device_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(d) = list.iter().find(|d| d.id == id || d.name.eq_ignore_ascii_case(id)) {
                return Ok(d.clone());
            }
            if let Some(p) = platform {
                return Ok(MobileDevice {
                    id: id.to_string(),
                    name: id.to_string(),
                    platform: p,
                    runtime: String::new(),
                    state: "Unknown".into(),
                    is_emulator: true,
                });
            }
        }
        let filtered = |d: &&MobileDevice| platform.is_none_or(|p| d.platform == p);
        if let Some(d) = list.iter().filter(filtered).find(|d| d.is_booted()) {
            return Ok(d.clone());
        }
        if let Some(d) = self.selected_device().filter(|d| platform.is_none_or(|p| d.platform == p)) {
            return Ok(d);
        }
        list.into_iter()
            .find(|d| platform.is_none_or(|p| d.platform == p))
            .ok_or_else(|| "No matching iOS Simulator or Android Emulator/Device found".to_string())
    }

    pub async fn boot(&self, platform: Option<MobilePlatform>, device_id: Option<&str>, cold_boot: bool) -> Result<String, String> {
        self.set_loading(true);
        let dev = self.resolve_device(platform, device_id).await;
        let res = match dev {
            Ok(d) => match d.platform {
                MobilePlatform::Ios => ios::boot_ios(&d.id).await,
                MobilePlatform::Android => {
                    let avd = d.id.strip_prefix("avd:").unwrap_or(&d.name);
                    android::boot_android_avd(avd, cold_boot).await
                }
            },
            Err(e) => Err(e),
        };
        self.set_loading(false);
        match res {
            Ok(msg) => {
                self.set_error(None);
                self.logs.info("mobile", &msg);
                let _ = self.refresh_devices().await;
                Ok(msg)
            }
            Err(e) => {
                self.set_error(Some(e.clone()));
                Err(e)
            }
        }
    }

    pub async fn shutdown(&self, platform: Option<MobilePlatform>, device_id: Option<&str>) -> Result<String, String> {
        let d = self.resolve_device(platform, device_id).await?;
        let res = match d.platform {
            MobilePlatform::Ios => ios::shutdown_ios(&d.id).await,
            MobilePlatform::Android => android::shutdown_android(&d.id).await,
        };
        let _ = self.refresh_devices().await;
        res
    }

    pub async fn install_and_launch(
        &self,
        platform: Option<MobilePlatform>,
        device_id: Option<&str>,
        app_path: Option<&Path>,
        bundle_or_pkg: Option<&str>,
    ) -> Result<String, String> {
        let d = self.resolve_device(platform, device_id).await?;
        match d.platform {
            MobilePlatform::Ios => ios::install_and_launch_ios(&d.id, app_path, bundle_or_pkg).await,
            MobilePlatform::Android => android::install_and_launch_android(&d.id, app_path, bundle_or_pkg).await,
        }
    }

    pub async fn capture_screenshot(
        &self,
        platform: Option<MobilePlatform>,
        device_id: Option<&str>,
    ) -> Result<MobileScreenshot, String> {
        self.set_loading(true);
        let d = match self.resolve_device(platform, device_id).await {
            Ok(d) => d,
            Err(e) => {
                self.set_loading(false);
                self.set_error(Some(e.clone()));
                return Err(e);
            }
        };
        let shot_id = {
            let mut g = self.inner.lock().unwrap();
            let id = g.next_shot_id;
            g.next_shot_id += 1;
            id
        };
        let res = match d.platform {
            MobilePlatform::Ios => ios::screenshot_ios(&d.id, shot_id).await,
            MobilePlatform::Android => android::screenshot_android(&d.id, shot_id).await,
        };
        self.set_loading(false);
        match res {
            Ok(shot) => {
                self.set_error(None);
                self.inner.lock().unwrap().screenshot = Some(shot.clone());
                Ok(shot)
            }
            Err(e) => {
                self.set_error(Some(e.clone()));
                Err(e)
            }
        }
    }

    pub async fn inspect_ui_tree(
        &self,
        platform: Option<MobilePlatform>,
        device_id: Option<&str>,
    ) -> Result<Vec<MobileUiNode>, String> {
        let d = self.resolve_device(platform, device_id).await?;
        let nodes = match d.platform {
            MobilePlatform::Ios => ios::ui_tree_ios().await?,
            MobilePlatform::Android => android::ui_tree_android(&d.id).await?,
        };
        self.inner.lock().unwrap().ui_tree = nodes.clone();
        Ok(nodes)
    }

    pub async fn tap(
        &self,
        platform: Option<MobilePlatform>,
        device_id: Option<&str>,
        x: i32,
        y: i32,
    ) -> Result<String, String> {
        let d = self.resolve_device(platform, device_id).await?;
        let msg = match d.platform {
            MobilePlatform::Ios => ios::tap_ios(x, y).await?,
            MobilePlatform::Android => android::tap_android(&d.id, x, y).await?,
        };
        let _ = self.capture_screenshot(Some(d.platform), Some(&d.id)).await;
        Ok(msg)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn swipe(
        &self,
        platform: Option<MobilePlatform>,
        device_id: Option<&str>,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u32,
    ) -> Result<String, String> {
        let d = self.resolve_device(platform, device_id).await?;
        let msg = match d.platform {
            MobilePlatform::Ios => ios::swipe_ios(x1, y1, x2, y2).await?,
            MobilePlatform::Android => android::swipe_android(&d.id, x1, y1, x2, y2, duration_ms).await?,
        };
        let _ = self.capture_screenshot(Some(d.platform), Some(&d.id)).await;
        Ok(msg)
    }

    pub async fn type_text(
        &self,
        platform: Option<MobilePlatform>,
        device_id: Option<&str>,
        text: &str,
    ) -> Result<String, String> {
        let d = self.resolve_device(platform, device_id).await?;
        let msg = match d.platform {
            MobilePlatform::Ios => ios::type_ios(text).await?,
            MobilePlatform::Android => android::type_android(&d.id, text).await?,
        };
        let _ = self.capture_screenshot(Some(d.platform), Some(&d.id)).await;
        Ok(msg)
    }

    pub async fn press_key(
        &self,
        platform: Option<MobilePlatform>,
        device_id: Option<&str>,
        key: &str,
    ) -> Result<String, String> {
        let d = self.resolve_device(platform, device_id).await?;
        let msg = match d.platform {
            MobilePlatform::Ios => ios::key_ios(key).await?,
            MobilePlatform::Android => android::keyevent_android(&d.id, key).await?,
        };
        let _ = self.capture_screenshot(Some(d.platform), Some(&d.id)).await;
        Ok(msg)
    }

    pub async fn open_deeplink(
        &self,
        platform: Option<MobilePlatform>,
        device_id: Option<&str>,
        url: &str,
    ) -> Result<String, String> {
        let d = self.resolve_device(platform, device_id).await?;
        match d.platform {
            MobilePlatform::Ios => ios::open_deeplink_ios(&d.id, url).await,
            MobilePlatform::Android => android::open_deeplink_android(&d.id, url).await,
        }
    }

    pub async fn read_logs(
        &self,
        platform: Option<MobilePlatform>,
        device_id: Option<&str>,
        filter: Option<&str>,
        lines: usize,
    ) -> Result<Vec<String>, String> {
        let d = self.resolve_device(platform, device_id).await?;
        let out = match d.platform {
            MobilePlatform::Ios => ios::read_logs_ios(&d.id, filter, lines).await?,
            MobilePlatform::Android => android::read_logs_android(&d.id, filter, lines).await?,
        };
        self.inner.lock().unwrap().device_logs = out.clone();
        Ok(out)
    }
}

pub(crate) fn decode_mobile_png(
    png_bytes: &[u8],
    shot_id: u64,
    device_id: &str,
    saved_path: PathBuf,
) -> Result<MobileScreenshot, String> {
    let img = image::load_from_memory(png_bytes)
        .map_err(|e| format!("Failed decoding mobile screenshot PNG: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Ok(MobileScreenshot {
        id: shot_id,
        device_id: device_id.to_string(),
        width: w as usize,
        height: h as usize,
        rgba: rgba.into_raw(),
        saved_path,
    })
}
