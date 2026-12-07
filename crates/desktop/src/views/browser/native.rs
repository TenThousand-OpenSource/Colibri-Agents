//! Safe Rust wrapper around the native embedded hardware-accelerated `WKWebView` (macOS),
//! with a clean no-op fallback on non-macOS platforms and in headless tests.

use egui::{Pos2, Rect};
use std::collections::VecDeque;

#[derive(Debug, Clone, Default)]
pub struct NativeWebViewState {
    pub url: String,
    pub title: String,
    pub is_loading: bool,
    pub progress: f32,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NativeConsoleEntry {
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ThrottleProfile {
    pub enabled: bool,
    pub offline: bool,
    pub latency_ms: u32,
    pub download_kbps: u32,
    pub upload_kbps: u32,
}

impl ThrottleProfile {
    pub const fn disabled() -> Self {
        Self {
            enabled: false,
            offline: false,
            latency_ms: 0,
            download_kbps: 0,
            upload_kbps: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub enum MenuSpecItem {
    Header(String),
    Separator,
    Item {
        tag: i32,
        checked: bool,
        label: String,
    },
}

#[cfg(target_os = "macos")]
mod ffi {
    use std::ffi::{c_char, c_void};

    #[repr(C)]
    pub struct ColibriWebViewFlags {
        pub is_loading: bool,
        pub progress: f64,
        pub can_go_back: bool,
        pub can_go_forward: bool,
    }

    unsafe extern "C" {
        pub fn colibri_webview_create(parent_ns_view: *mut c_void) -> *mut c_void;
        pub fn colibri_webview_destroy(handle: *mut c_void);
        pub fn colibri_webview_set_frame(
            handle: *mut c_void,
            x: f64,
            y: f64,
            w: f64,
            h: f64,
            visible: bool,
        );
        pub fn colibri_webview_set_dark_mode(handle: *mut c_void, dark: bool);
        pub fn colibri_webview_set_zoom(handle: *mut c_void, zoom: f64);
        pub fn colibri_webview_set_mobile_ua(handle: *mut c_void, mobile: bool);
        pub fn colibri_webview_set_throttling(
            handle: *mut c_void,
            enabled: bool,
            offline: bool,
            latency_ms: u32,
            download_kbps: u32,
            upload_kbps: u32,
        );
        pub fn colibri_webview_show_menu(
            handle: *mut c_void,
            menu_kind: i32,
            x: f64,
            y: f64,
            spec_utf8: *const c_char,
        );
        pub fn colibri_webview_pop_menu_selection(
            handle: *mut c_void,
            out_kind: *mut i32,
            out_tag: *mut i32,
        ) -> bool;
        pub fn colibri_webview_navigate(handle: *mut c_void, url_cstr: *const c_char);
        pub fn colibri_webview_go_back(handle: *mut c_void);
        pub fn colibri_webview_go_forward(handle: *mut c_void);
        pub fn colibri_webview_reload(handle: *mut c_void);
        pub fn colibri_webview_stop(handle: *mut c_void);
        pub fn colibri_webview_eval_js(handle: *mut c_void, js_cstr: *const c_char);
        pub fn colibri_webview_get_state(
            handle: *mut c_void,
            url_buf: *mut c_char,
            url_cap: usize,
            title_buf: *mut c_char,
            title_cap: usize,
            err_buf: *mut c_char,
            err_cap: usize,
        ) -> ColibriWebViewFlags;
        pub fn colibri_webview_pop_console(
            handle: *mut c_void,
            buf: *mut c_char,
            cap: usize,
        ) -> usize;
    }
}

pub struct NativeWebView {
    #[cfg(target_os = "macos")]
    handle: *mut std::ffi::c_void,
    last_rect: Option<Rect>,
    last_visible: bool,
    last_dark_mode: Option<bool>,
    last_zoom: Option<f64>,
    last_mobile_ua: Option<bool>,
    last_throttle: Option<ThrottleProfile>,
    pending_url: Option<String>,
    pending_menu_selection: Option<(i32, i32)>,
    pub state: NativeWebViewState,
    pub console_logs: VecDeque<NativeConsoleEntry>,
    pub last_agent_synced_url: String,
}

impl Default for NativeWebView {
    fn default() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            handle: std::ptr::null_mut(),
            last_rect: None,
            last_visible: false,
            last_dark_mode: None,
            last_zoom: None,
            last_mobile_ua: None,
            last_throttle: None,
            pending_url: None,
            pending_menu_selection: None,
            state: NativeWebViewState::default(),
            console_logs: VecDeque::with_capacity(200),
            last_agent_synced_url: String::new(),
        }
    }
}

impl NativeWebView {
    pub fn is_supported() -> bool {
        cfg!(target_os = "macos")
    }

    pub fn is_attached(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            !self.handle.is_null()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    /// Lazily attaches the native `WKWebView` to `eframe::Frame`'s `NSView` on macOS.
    pub fn ensure_attached(&mut self, frame: &eframe::Frame) {
        #[cfg(target_os = "macos")]
        {
            if !self.handle.is_null() {
                return;
            }
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(wh) = frame.window_handle()
                && let RawWindowHandle::AppKit(ak) = wh.as_raw()
            {
                let ns_view = ak.ns_view.as_ptr();
                // SAFETY: called on the main UI thread inside `eframe::App::update` with a valid AppKit NSView.
                let h = unsafe { ffi::colibri_webview_create(ns_view) };
                if !h.is_null() {
                    self.handle = h;
                    if let Some(url) = self.pending_url.take() {
                        self.navigate(&url);
                    }
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = frame;
        }
    }

    /// Positions and shows/hides the native `WKWebView` to match the exact `egui` Browser rect.
    pub fn sync_bounds(&mut self, rect: Option<Rect>, dark_mode: bool) {
        #[cfg(target_os = "macos")]
        {
            if self.handle.is_null() {
                return;
            }
            if self.last_dark_mode != Some(dark_mode) {
                self.last_dark_mode = Some(dark_mode);
                // SAFETY: `self.handle` is a live ColibriWebViewHost owned by `self`.
                unsafe { ffi::colibri_webview_set_dark_mode(self.handle, dark_mode) };
            }
            let visible = rect.is_some_and(|r| r.width() >= 10.0 && r.height() >= 10.0);
            if visible == self.last_visible && rect == self.last_rect {
                return;
            }
            self.last_visible = visible;
            self.last_rect = rect;
            let r = rect.unwrap_or(Rect::NOTHING);
            // SAFETY: called on main UI thread with valid owned handle.
            unsafe {
                ffi::colibri_webview_set_frame(
                    self.handle,
                    r.left() as f64,
                    r.top() as f64,
                    r.width().max(0.0) as f64,
                    r.height().max(0.0) as f64,
                    visible,
                );
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (rect, dark_mode);
        }
    }

    /// Updates WebKit `pageZoom` (used for Fit-to-Window scaling and explicit zoom presets).
    pub fn set_zoom(&mut self, zoom: f64) {
        let clamped = zoom.clamp(0.25, 3.0);
        if self
            .last_zoom
            .is_some_and(|prev| (prev - clamped).abs() < 0.002)
        {
            return;
        }
        self.last_zoom = Some(clamped);
        #[cfg(target_os = "macos")]
        if !self.handle.is_null() {
            // SAFETY: `self.handle` is a valid owned handle on the main UI thread.
            unsafe { ffi::colibri_webview_set_zoom(self.handle, clamped) };
        }
    }

    /// Switches between desktop and mobile Safari user-agent for authentic mobile layout emulation.
    pub fn set_mobile_ua(&mut self, mobile: bool) {
        if self.last_mobile_ua == Some(mobile) {
            return;
        }
        self.last_mobile_ua = Some(mobile);
        #[cfg(target_os = "macos")]
        if !self.handle.is_null() {
            // SAFETY: `self.handle` is a valid owned handle on the main UI thread.
            unsafe { ffi::colibri_webview_set_mobile_ua(self.handle, mobile) };
        }
    }

    /// Applies network throttling / offline emulation to both navigations and live JS fetch/XHR.
    pub fn set_throttling(&mut self, profile: ThrottleProfile) {
        if self.last_throttle == Some(profile) {
            return;
        }
        self.last_throttle = Some(profile);
        #[cfg(target_os = "macos")]
        if !self.handle.is_null() {
            // SAFETY: `self.handle` is a valid owned handle on the main UI thread.
            unsafe {
                ffi::colibri_webview_set_throttling(
                    self.handle,
                    profile.enabled,
                    profile.offline,
                    profile.latency_ms,
                    profile.download_kbps,
                    profile.upload_kbps,
                );
            }
        }
    }

    /// Opens a native macOS `NSMenu` directly above the `WKWebView` without hiding the webpage.
    pub fn show_menu(&self, menu_kind: i32, anchor: Pos2, items: &[MenuSpecItem]) {
        #[cfg(target_os = "macos")]
        {
            if self.handle.is_null() || items.is_empty() {
                return;
            }
            let mut spec = String::new();
            for item in items {
                match item {
                    MenuSpecItem::Header(title) => {
                        let clean = title.replace(['\n', '\r'], " ");
                        spec.push_str("H|");
                        spec.push_str(&clean);
                        spec.push('\n');
                    }
                    MenuSpecItem::Separator => {
                        spec.push_str("S\n");
                    }
                    MenuSpecItem::Item {
                        tag,
                        checked,
                        label,
                    } => {
                        let clean = label.replace(['\n', '\r'], " ");
                        let chk = if *checked { '1' } else { '0' };
                        spec.push_str(&format!("I|{tag}|{chk}|{clean}\n"));
                    }
                }
            }
            if let Ok(cstr) = std::ffi::CString::new(spec) {
                // SAFETY: `self.handle` is valid and `cstr` is NUL-terminated.
                unsafe {
                    ffi::colibri_webview_show_menu(
                        self.handle,
                        menu_kind,
                        anchor.x as f64,
                        anchor.y as f64,
                        cstr.as_ptr(),
                    );
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (menu_kind, anchor, items);
        }
    }

    /// Returns and clears the most recent native `NSMenu` selection `(menu_kind, tag)`.
    pub fn take_menu_selection(&mut self) -> Option<(i32, i32)> {
        self.pending_menu_selection.take()
    }

    pub fn navigate(&mut self, raw_url: &str) {
        let url = normalize_browser_url(raw_url);
        if url.is_empty() {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            if self.handle.is_null() {
                self.pending_url = Some(url);
                return;
            }
            if let Ok(cstr) = std::ffi::CString::new(url.as_str()) {
                // SAFETY: `self.handle` is valid and `cstr` is NUL-terminated.
                unsafe { ffi::colibri_webview_navigate(self.handle, cstr.as_ptr()) };
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.pending_url = Some(url);
        }
    }

    pub fn go_back(&self) {
        #[cfg(target_os = "macos")]
        if !self.handle.is_null() {
            unsafe { ffi::colibri_webview_go_back(self.handle) };
        }
    }

    pub fn go_forward(&self) {
        #[cfg(target_os = "macos")]
        if !self.handle.is_null() {
            unsafe { ffi::colibri_webview_go_forward(self.handle) };
        }
    }

    pub fn reload(&self) {
        #[cfg(target_os = "macos")]
        if !self.handle.is_null() {
            unsafe { ffi::colibri_webview_reload(self.handle) };
        }
    }

    pub fn stop(&self) {
        #[cfg(target_os = "macos")]
        if !self.handle.is_null() {
            unsafe { ffi::colibri_webview_stop(self.handle) };
        }
    }

    pub fn eval_js(&self, js: &str) {
        #[cfg(target_os = "macos")]
        if !self.handle.is_null()
            && let Ok(cstr) = std::ffi::CString::new(js)
        {
            unsafe { ffi::colibri_webview_eval_js(self.handle, cstr.as_ptr()) };
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = js;
        }
    }

    /// Polls live URL, title, loading progress, navigation flags, native menu clicks, and JS console messages.
    pub fn poll_state(&mut self) {
        #[cfg(target_os = "macos")]
        {
            if self.handle.is_null() {
                return;
            }
            let mut kind: i32 = 0;
            let mut tag: i32 = 0;
            // SAFETY: valid out pointers on main thread.
            if unsafe {
                ffi::colibri_webview_pop_menu_selection(self.handle, &mut kind, &mut tag)
            } {
                self.pending_menu_selection = Some((kind, tag));
            }

            let mut url_buf = [0i8; 2048];
            let mut title_buf = [0i8; 512];
            let mut err_buf = [0i8; 512];
            // SAFETY: buffers are valid writable C strings of their declared capacities.
            let flags = unsafe {
                ffi::colibri_webview_get_state(
                    self.handle,
                    url_buf.as_mut_ptr(),
                    url_buf.len(),
                    title_buf.as_mut_ptr(),
                    title_buf.len(),
                    err_buf.as_mut_ptr(),
                    err_buf.len(),
                )
            };
            self.state.is_loading = flags.is_loading;
            self.state.progress = flags.progress.clamp(0.0, 1.0) as f32;
            self.state.can_go_back = flags.can_go_back;
            self.state.can_go_forward = flags.can_go_forward;
            self.state.url = cbuf_to_string(&url_buf);
            self.state.title = cbuf_to_string(&title_buf);
            let err = cbuf_to_string(&err_buf);
            self.state.last_error = (!err.is_empty()).then_some(err);

            let mut msg_buf = [0i8; 2048];
            for _ in 0..32 {
                // SAFETY: `msg_buf` is valid for `msg_buf.len()` bytes.
                let n = unsafe {
                    ffi::colibri_webview_pop_console(
                        self.handle,
                        msg_buf.as_mut_ptr(),
                        msg_buf.len(),
                    )
                };
                if n == 0 {
                    break;
                }
                let raw = cbuf_to_string(&msg_buf);
                let (level, message) = raw
                    .split_once('|')
                    .map(|(l, m)| (l.to_string(), m.to_string()))
                    .unwrap_or_else(|| ("log".to_string(), raw));
                if self.console_logs.len() >= 250 {
                    self.console_logs.pop_front();
                }
                self.console_logs.push_back(NativeConsoleEntry { level, message });
            }
        }
    }
}

impl Drop for NativeWebView {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if !self.handle.is_null() {
            // SAFETY: called once on drop; zeroes handle afterward.
            unsafe { ffi::colibri_webview_destroy(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}

#[cfg(target_os = "macos")]
fn cbuf_to_string(buf: &[i8]) -> String {
    // SAFETY: Objective-C always NUL-terminates `buf`.
    unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

/// Normalizes user-typed URLs (`localhost:3000` -> `http://localhost:3000`, `tenthousand.io` -> `https://tenthousand.io`).
pub fn normalize_browser_url(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.starts_with("http://")
        || t.starts_with("https://")
        || t.starts_with("file://")
        || t.starts_with("about:")
    {
        return t.to_string();
    }
    if t.starts_with('/') {
        return format!("file://{t}");
    }
    if t.starts_with("localhost") || t.starts_with("127.0.0.1") || t.starts_with("[::1]") {
        format!("http://{t}")
    } else {
        format!("https://{t}")
    }
}
