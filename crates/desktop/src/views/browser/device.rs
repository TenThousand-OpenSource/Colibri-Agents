//! Chrome DevTools-style Device Dimensions, Fit-to-Window / Zoom, and Network Throttling
//! controls for the built-in IDE Browser.

use super::native::{MenuSpecItem, NativeWebView, ThrottleProfile};
use crate::views::theme::{
    accent_amber, accent_cyan, accent_rose, bg_elevated, border_subtle, text_muted, text_primary,
    text_secondary,
};
use egui::{Color32, CornerRadius, Pos2, RichText, Sense, Shape, Stroke, Ui, Vec2};

pub const MENU_KIND_DIMENSIONS: i32 = 1;
pub const MENU_KIND_ZOOM: i32 = 2;
pub const MENU_KIND_THROTTLING: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DevicePreset {
    #[default]
    Responsive,
    IPhoneSE,
    IPhone16,
    IPhone16ProMax,
    Pixel9,
    Pixel9Pro,
    Pixel10,
    GalaxyA55,
    Pixel9ProFold,
    GalaxyZFold6,
    IPadMini,
    IPadPro13,
    SurfacePro10,
    Desktop1440,
    NestHubMax,
}

impl DevicePreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Responsive => "Responsive",
            Self::IPhoneSE => "iPhone SE",
            Self::IPhone16 => "iPhone 16",
            Self::IPhone16ProMax => "iPhone 16 Pro Max",
            Self::Pixel9 => "Pixel 9",
            Self::Pixel9Pro => "Pixel 9 Pro",
            Self::Pixel10 => "Pixel 10",
            Self::GalaxyA55 => "Samsung Galaxy A55",
            Self::Pixel9ProFold => "Pixel 9 Pro Fold",
            Self::GalaxyZFold6 => "Galaxy Z Fold 6",
            Self::IPadMini => "iPad Mini",
            Self::IPadPro13 => "iPad Pro 13",
            Self::SurfacePro10 => "Surface Pro 10",
            Self::Desktop1440 => "Desktop 1440",
            Self::NestHubMax => "Nest Hub Max",
        }
    }

    pub fn base_size(self) -> Option<(u32, u32)> {
        match self {
            Self::Responsive => None,
            Self::IPhoneSE => Some((375, 667)),
            Self::IPhone16 => Some((393, 852)),
            Self::IPhone16ProMax => Some((440, 956)),
            Self::Pixel9 => Some((412, 915)),
            Self::Pixel9Pro => Some((412, 915)),
            Self::Pixel10 => Some((412, 915)),
            Self::GalaxyA55 => Some((360, 800)),
            Self::Pixel9ProFold => Some((373, 841)),
            Self::GalaxyZFold6 => Some((344, 882)),
            Self::IPadMini => Some((768, 1024)),
            Self::IPadPro13 => Some((1024, 1366)),
            Self::SurfacePro10 => Some((912, 1368)),
            Self::Desktop1440 => Some((1440, 900)),
            Self::NestHubMax => Some((1280, 800)),
        }
    }

    pub fn is_mobile_ua(self) -> bool {
        matches!(
            self,
            Self::IPhoneSE
                | Self::IPhone16
                | Self::IPhone16ProMax
                | Self::Pixel9
                | Self::Pixel9Pro
                | Self::Pixel10
                | Self::GalaxyA55
                | Self::Pixel9ProFold
                | Self::GalaxyZFold6
        )
    }

    pub fn tag(self) -> i32 {
        match self {
            Self::Responsive => 0,
            Self::IPhoneSE => 1,
            Self::IPhone16 => 2,
            Self::IPhone16ProMax => 3,
            Self::Pixel9 => 4,
            Self::Pixel9Pro => 5,
            Self::Pixel10 => 6,
            Self::GalaxyA55 => 7,
            Self::Pixel9ProFold => 8,
            Self::GalaxyZFold6 => 9,
            Self::IPadMini => 10,
            Self::IPadPro13 => 11,
            Self::SurfacePro10 => 12,
            Self::Desktop1440 => 13,
            Self::NestHubMax => 14,
        }
    }

    pub fn from_tag(tag: i32) -> Option<Self> {
        Some(match tag {
            0 => Self::Responsive,
            1 => Self::IPhoneSE,
            2 => Self::IPhone16,
            3 => Self::IPhone16ProMax,
            4 => Self::Pixel9,
            5 => Self::Pixel9Pro,
            6 => Self::Pixel10,
            7 => Self::GalaxyA55,
            8 => Self::Pixel9ProFold,
            9 => Self::GalaxyZFold6,
            10 => Self::IPadMini,
            11 => Self::IPadPro13,
            12 => Self::SurfacePro10,
            13 => Self::Desktop1440,
            14 => Self::NestHubMax,
            _ => return None,
        })
    }

    pub fn menu_groups() -> &'static [(&'static str, &'static [Self])] {
        &[
            (
                "Mobile",
                &[
                    Self::IPhoneSE,
                    Self::IPhone16,
                    Self::IPhone16ProMax,
                    Self::Pixel9,
                    Self::Pixel9Pro,
                    Self::Pixel10,
                    Self::GalaxyA55,
                ],
            ),
            ("Foldables", &[Self::Pixel9ProFold, Self::GalaxyZFold6]),
            (
                "Tablets & Desktops",
                &[
                    Self::IPadMini,
                    Self::IPadPro13,
                    Self::SurfacePro10,
                    Self::Desktop1440,
                ],
            ),
            ("Smart Displays", &[Self::NestHubMax]),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ZoomPreset {
    #[default]
    FitToWindow,
    Pct50,
    Pct75,
    Pct100,
    Pct125,
    Pct150,
    Pct200,
}

impl ZoomPreset {
    pub fn all() -> &'static [Self] {
        &[
            Self::FitToWindow,
            Self::Pct50,
            Self::Pct75,
            Self::Pct100,
            Self::Pct125,
            Self::Pct150,
            Self::Pct200,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::FitToWindow => "Fit to window",
            Self::Pct50 => "50%",
            Self::Pct75 => "75%",
            Self::Pct100 => "100%",
            Self::Pct125 => "125%",
            Self::Pct150 => "150%",
            Self::Pct200 => "200%",
        }
    }

    pub fn fixed_factor(self) -> Option<f32> {
        match self {
            Self::FitToWindow => None,
            Self::Pct50 => Some(0.50),
            Self::Pct75 => Some(0.75),
            Self::Pct100 => Some(1.00),
            Self::Pct125 => Some(1.25),
            Self::Pct150 => Some(1.50),
            Self::Pct200 => Some(2.00),
        }
    }

    pub fn tag(self) -> i32 {
        match self {
            Self::FitToWindow => 0,
            Self::Pct50 => 50,
            Self::Pct75 => 75,
            Self::Pct100 => 100,
            Self::Pct125 => 125,
            Self::Pct150 => 150,
            Self::Pct200 => 200,
        }
    }

    pub fn from_tag(tag: i32) -> Option<Self> {
        Some(match tag {
            0 => Self::FitToWindow,
            50 => Self::Pct50,
            75 => Self::Pct75,
            100 => Self::Pct100,
            125 => Self::Pct125,
            150 => Self::Pct150,
            200 => Self::Pct200,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThrottlingPreset {
    #[default]
    NoThrottling,
    Fast4G,
    Slow4G,
    ThreeG,
    Offline,
    Custom,
}

impl ThrottlingPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::NoThrottling => "No throttling",
            Self::Fast4G => "Fast 4G",
            Self::Slow4G => "Slow 4G",
            Self::ThreeG => "3G",
            Self::Offline => "Offline",
            Self::Custom => "Custom",
        }
    }

    pub fn tag(self) -> i32 {
        match self {
            Self::NoThrottling => 0,
            Self::Fast4G => 1,
            Self::Slow4G => 2,
            Self::ThreeG => 3,
            Self::Offline => 4,
            Self::Custom => 5,
        }
    }

    pub fn from_tag(tag: i32) -> Option<Self> {
        Some(match tag {
            0 => Self::NoThrottling,
            1 => Self::Fast4G,
            2 => Self::Slow4G,
            3 => Self::ThreeG,
            4 => Self::Offline,
            5 => Self::Custom,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct BrowserDeviceState {
    pub preset: DevicePreset,
    pub custom_locked: bool,
    pub width: u32,
    pub height: u32,
    pub landscape: bool,
    pub zoom: ZoomPreset,
    pub throttling: ThrottlingPreset,
    pub custom_latency_ms: u32,
    pub custom_down_kbps: u32,
    pub custom_up_kbps: u32,
    pub last_computed_zoom: f32,
}

impl Default for BrowserDeviceState {
    fn default() -> Self {
        Self {
            preset: DevicePreset::Responsive,
            custom_locked: false,
            width: 1280,
            height: 800,
            landscape: false,
            zoom: ZoomPreset::FitToWindow,
            throttling: ThrottlingPreset::NoThrottling,
            custom_latency_ms: 300,
            custom_down_kbps: 1000,
            custom_up_kbps: 500,
            last_computed_zoom: 1.0,
        }
    }
}

pub struct ResolvedViewport {
    pub frame_size: Vec2,
    pub css_width: u32,
    pub css_height: u32,
    pub page_zoom: f64,
    pub is_framed_device: bool,
}

impl BrowserDeviceState {
    pub fn select_preset(&mut self, preset: DevicePreset) {
        self.preset = preset;
        self.landscape = false;
        match preset.base_size() {
            Some((w, h)) => {
                self.custom_locked = true;
                self.width = w;
                self.height = h;
            }
            None => {
                self.custom_locked = false;
            }
        }
    }

    pub fn rotate(&mut self) {
        if self.preset == DevicePreset::Responsive && !self.custom_locked {
            self.custom_locked = true;
        }
        self.landscape = !self.landscape;
        std::mem::swap(&mut self.width, &mut self.height);
    }

    pub fn throttle_profile(&self) -> ThrottleProfile {
        match self.throttling {
            ThrottlingPreset::NoThrottling => ThrottleProfile::disabled(),
            ThrottlingPreset::Fast4G => ThrottleProfile {
                enabled: true,
                offline: false,
                latency_ms: 150,
                download_kbps: 1600,
                upload_kbps: 750,
            },
            ThrottlingPreset::Slow4G => ThrottleProfile {
                enabled: true,
                offline: false,
                latency_ms: 400,
                download_kbps: 500,
                upload_kbps: 500,
            },
            ThrottlingPreset::ThreeG => ThrottleProfile {
                enabled: true,
                offline: false,
                latency_ms: 2000,
                download_kbps: 400,
                upload_kbps: 400,
            },
            ThrottlingPreset::Offline => ThrottleProfile {
                enabled: true,
                offline: true,
                latency_ms: 0,
                download_kbps: 0,
                upload_kbps: 0,
            },
            ThrottlingPreset::Custom => ThrottleProfile {
                enabled: true,
                offline: false,
                latency_ms: self.custom_latency_ms,
                download_kbps: self.custom_down_kbps.max(10),
                upload_kbps: self.custom_up_kbps.max(10),
            },
        }
    }

    pub fn apply_menu_selection(&mut self, kind: i32, tag: i32) -> bool {
        match kind {
            MENU_KIND_DIMENSIONS => {
                if let Some(p) = DevicePreset::from_tag(tag) {
                    self.select_preset(p);
                    return true;
                }
            }
            MENU_KIND_ZOOM => {
                if let Some(z) = ZoomPreset::from_tag(tag) {
                    self.zoom = z;
                    return true;
                }
            }
            MENU_KIND_THROTTLING => {
                if let Some(t) = ThrottlingPreset::from_tag(tag) {
                    self.throttling = t;
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    /// Computes the exact native frame size and WebKit `pageZoom` for the available container.
    pub fn resolve_viewport(&mut self, container: Vec2) -> ResolvedViewport {
        let avail_w = container.x.max(200.0);
        let avail_h = container.y.max(200.0);

        if self.preset == DevicePreset::Responsive && !self.custom_locked {
            self.width = avail_w.round() as u32;
            self.height = avail_h.round() as u32;
            let zoom = self.zoom.fixed_factor().unwrap_or(1.0);
            self.last_computed_zoom = zoom;
            return ResolvedViewport {
                frame_size: Vec2::new((avail_w - 4.0).max(180.0), (avail_h - 4.0).max(180.0)),
                css_width: self.width,
                css_height: self.height,
                page_zoom: zoom as f64,
                is_framed_device: false,
            };
        }

        let dev_w = self.width.clamp(240, 3840) as f32;
        let dev_h = self.height.clamp(240, 3840) as f32;
        let max_w = (avail_w - 16.0).max(180.0);
        let max_h = (avail_h - 16.0).max(180.0);

        let zoom = match self.zoom.fixed_factor() {
            None => (max_w / dev_w).min(max_h / dev_h).clamp(0.25, 1.0),
            Some(fixed) => fixed,
        };
        self.last_computed_zoom = zoom;

        let disp_w = (dev_w * zoom).min(max_w).max(160.0);
        let disp_h = (dev_h * zoom).min(max_h).max(160.0);

        ResolvedViewport {
            frame_size: Vec2::new(disp_w, disp_h),
            css_width: self.width,
            css_height: self.height,
            page_zoom: zoom as f64,
            is_framed_device: true,
        }
    }

    fn dimensions_menu_spec(&self) -> Vec<MenuSpecItem> {
        let mut out = vec![MenuSpecItem::Item {
            tag: DevicePreset::Responsive.tag(),
            checked: self.preset == DevicePreset::Responsive,
            label: DevicePreset::Responsive.label().to_string(),
        }];
        for (group, devices) in DevicePreset::menu_groups() {
            out.push(MenuSpecItem::Header((*group).to_string()));
            for &dev in *devices {
                let lbl = if let Some((w, h)) = dev.base_size() {
                    format!("{}  ({w} × {h})", dev.label())
                } else {
                    dev.label().to_string()
                };
                out.push(MenuSpecItem::Item {
                    tag: dev.tag(),
                    checked: self.preset == dev,
                    label: lbl,
                });
            }
        }
        out
    }

    fn zoom_menu_spec(&self) -> Vec<MenuSpecItem> {
        ZoomPreset::all()
            .iter()
            .map(|&z| MenuSpecItem::Item {
                tag: z.tag(),
                checked: self.zoom == z,
                label: z.label().to_string(),
            })
            .collect()
    }

    fn throttling_menu_spec(&self) -> Vec<MenuSpecItem> {
        vec![
            MenuSpecItem::Header("Disabled".to_string()),
            MenuSpecItem::Item {
                tag: ThrottlingPreset::NoThrottling.tag(),
                checked: self.throttling == ThrottlingPreset::NoThrottling,
                label: "No throttling".to_string(),
            },
            MenuSpecItem::Header("Presets".to_string()),
            MenuSpecItem::Item {
                tag: ThrottlingPreset::Fast4G.tag(),
                checked: self.throttling == ThrottlingPreset::Fast4G,
                label: "Fast 4G".to_string(),
            },
            MenuSpecItem::Item {
                tag: ThrottlingPreset::Slow4G.tag(),
                checked: self.throttling == ThrottlingPreset::Slow4G,
                label: "Slow 4G".to_string(),
            },
            MenuSpecItem::Item {
                tag: ThrottlingPreset::ThreeG.tag(),
                checked: self.throttling == ThrottlingPreset::ThreeG,
                label: "3G".to_string(),
            },
            MenuSpecItem::Item {
                tag: ThrottlingPreset::Offline.tag(),
                checked: self.throttling == ThrottlingPreset::Offline,
                label: "Offline".to_string(),
            },
            MenuSpecItem::Header("Custom".to_string()),
            MenuSpecItem::Item {
                tag: ThrottlingPreset::Custom.tag(),
                checked: self.throttling == ThrottlingPreset::Custom,
                label: "Custom...".to_string(),
            },
        ]
    }
}

/// Renders the Chrome DevTools-style Device Toolbar (Dimensions dropdown, W × H, Fit to window / Zoom,
/// Network Throttling dropdown, and Rotate button). Returns `true` if viewport dimensions changed.
pub fn render_device_toolbar(
    ui: &mut Ui,
    device: &mut BrowserDeviceState,
    native_wv: &NativeWebView,
) -> bool {
    let mut viewport_changed = false;
    let native_active = native_wv.is_attached();

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;

        // 1. Dimensions dropdown (Chrome-style)
        let dim_label = if device.preset == DevicePreset::Responsive && device.custom_locked {
            "Dimensions: Responsive (Custom)".to_string()
        } else {
            format!("Dimensions: {}", device.preset.label())
        };
        let dim_tint = (device.preset != DevicePreset::Responsive || device.custom_locked)
            .then_some(accent_cyan());

        if native_active {
            let resp = dropdown_trigger_button(
                ui,
                &dim_label,
                dim_tint,
                "Choose device viewport dimensions (Responsive, Mobile, Foldables, Tablets, Desktop)",
            );
            if resp.clicked() {
                let anchor = Pos2::new(resp.rect.left(), resp.rect.bottom() + 2.0);
                native_wv.show_menu(MENU_KIND_DIMENSIONS, anchor, &device.dimensions_menu_spec());
            }
        } else {
            egui::ComboBox::from_id_salt("browser_dimensions_combo")
                .selected_text(RichText::new(&dim_label).size(11.0))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(device.preset == DevicePreset::Responsive, "Responsive")
                        .clicked()
                    {
                        device.select_preset(DevicePreset::Responsive);
                        viewport_changed = true;
                    }
                    for (group, devices) in DevicePreset::menu_groups() {
                        ui.separator();
                        ui.label(RichText::new(*group).size(10.0).color(text_muted()));
                        for &dev in *devices {
                            if ui
                                .selectable_label(device.preset == dev, dev.label())
                                .clicked()
                            {
                                device.select_preset(dev);
                                viewport_changed = true;
                            }
                        }
                    }
                });
        }

        // Editable W × H fields
        let prev_w = device.width;
        let prev_h = device.height;
        ui.add(
            egui::DragValue::new(&mut device.width)
                .range(240..=3840)
                .speed(4)
                .max_decimals(0),
        )
        .on_hover_text("Viewport width (CSS px)");
        ui.label(RichText::new("×").size(11.0).color(text_muted()));
        ui.add(
            egui::DragValue::new(&mut device.height)
                .range(240..=3840)
                .speed(4)
                .max_decimals(0),
        )
        .on_hover_text("Viewport height (CSS px)");
        if device.width != prev_w || device.height != prev_h {
            device.preset = DevicePreset::Responsive;
            device.custom_locked = true;
            viewport_changed = true;
        }

        // Rotate orientation button (swap W <-> H)
        if ui
            .add(
                egui::Button::new(RichText::new("⟳").size(12.0).color(text_secondary()))
                    .fill(bg_elevated())
                    .corner_radius(CornerRadius::same(6)),
            )
            .on_hover_text("Rotate viewport (portrait / landscape)")
            .clicked()
        {
            device.rotate();
            viewport_changed = true;
        }

        ui.separator();

        // 2. Fit to window / Zoom dropdown
        let zoom_label = match device.zoom {
            ZoomPreset::FitToWindow => {
                let pct = (device.last_computed_zoom * 100.0).round() as u32;
                if pct != 100 {
                    format!("Fit to window ({pct}%)")
                } else {
                    "Fit to window".to_string()
                }
            }
            other => other.label().to_string(),
        };
        if native_active {
            let resp = dropdown_trigger_button(
                ui,
                &zoom_label,
                None,
                "Viewport zoom level (Fit to window or fixed scale)",
            );
            if resp.clicked() {
                let anchor = Pos2::new(resp.rect.left(), resp.rect.bottom() + 2.0);
                native_wv.show_menu(MENU_KIND_ZOOM, anchor, &device.zoom_menu_spec());
            }
        } else {
            egui::ComboBox::from_id_salt("browser_zoom_combo")
                .selected_text(RichText::new(&zoom_label).size(11.0))
                .show_ui(ui, |ui| {
                    for &z in ZoomPreset::all() {
                        if ui.selectable_label(device.zoom == z, z.label()).clicked() {
                            device.zoom = z;
                        }
                    }
                });
        }

        ui.separator();

        // 3. Network Throttling dropdown
        let throttle_label = match device.throttling {
            ThrottlingPreset::Custom => format!(
                "Custom ({}ms · {}k)",
                device.custom_latency_ms, device.custom_down_kbps
            ),
            other => other.label().to_string(),
        };
        let throttle_tint = match device.throttling {
            ThrottlingPreset::NoThrottling => None,
            ThrottlingPreset::Offline => Some(accent_rose()),
            _ => Some(accent_amber()),
        };

        if native_active {
            let resp = dropdown_trigger_button(
                ui,
                &throttle_label,
                throttle_tint,
                "Network throttling preset (Fast 4G, Slow 4G, 3G, Offline, Custom)",
            );
            if resp.clicked() {
                let anchor = Pos2::new(resp.rect.left(), resp.rect.bottom() + 2.0);
                native_wv.show_menu(MENU_KIND_THROTTLING, anchor, &device.throttling_menu_spec());
            }
        } else {
            egui::ComboBox::from_id_salt("browser_throttling_combo")
                .selected_text(RichText::new(&throttle_label).size(11.0))
                .show_ui(ui, |ui| {
                    ui.label(RichText::new("Disabled").size(10.0).color(text_muted()));
                    if ui
                        .selectable_label(
                            device.throttling == ThrottlingPreset::NoThrottling,
                            "No throttling",
                        )
                        .clicked()
                    {
                        device.throttling = ThrottlingPreset::NoThrottling;
                    }
                    ui.separator();
                    ui.label(RichText::new("Presets").size(10.0).color(text_muted()));
                    for p in [
                        ThrottlingPreset::Fast4G,
                        ThrottlingPreset::Slow4G,
                        ThrottlingPreset::ThreeG,
                        ThrottlingPreset::Offline,
                    ] {
                        if ui
                            .selectable_label(device.throttling == p, p.label())
                            .clicked()
                        {
                            device.throttling = p;
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("Custom").size(10.0).color(text_muted()));
                    if ui
                        .selectable_label(device.throttling == ThrottlingPreset::Custom, "Custom...")
                        .clicked()
                    {
                        device.throttling = ThrottlingPreset::Custom;
                    }
                });
        }
    });

    // Inline custom throttling controls when Custom is selected
    if device.throttling == ThrottlingPreset::Custom {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Custom throttling:").size(10.5).color(accent_amber()));
            ui.label(RichText::new("Latency").size(10.5).color(text_muted()));
            ui.add(
                egui::DragValue::new(&mut device.custom_latency_ms)
                    .range(0..=15_000)
                    .speed(25)
                    .suffix(" ms"),
            );
            ui.label(RichText::new("Down").size(10.5).color(text_muted()));
            ui.add(
                egui::DragValue::new(&mut device.custom_down_kbps)
                    .range(10..=100_000)
                    .speed(50)
                    .suffix(" Kbps"),
            );
            ui.label(RichText::new("Up").size(10.5).color(text_muted()));
            ui.add(
                egui::DragValue::new(&mut device.custom_up_kbps)
                    .range(10..=100_000)
                    .speed(50)
                    .suffix(" Kbps"),
            );
            if ui.small_button("Reset").clicked() {
                device.throttling = ThrottlingPreset::NoThrottling;
            }
        });
    }

    viewport_changed
}

/// Crisp dropdown button with a vector caret (`▾`) that never relies on fragile Unicode glyphs.
fn dropdown_trigger_button(
    ui: &mut Ui,
    label: &str,
    accent: Option<Color32>,
    hover_text: &str,
) -> egui::Response {
    let font = egui::FontId::proportional(11.2);
    let text_color = accent.unwrap_or_else(text_primary);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, text_color);
    let pad_x = 9.0;
    let caret_space = 14.0;
    let desired = Vec2::new(
        galley.size().x + pad_x * 2.0 + caret_space,
        (galley.size().y + 8.0).max(24.0),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let fill = if resp.hovered() {
        ui.visuals().widgets.hovered.bg_fill
    } else if let Some(ac) = accent {
        Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 22)
    } else {
        bg_elevated()
    };
    let stroke_col = accent.unwrap_or_else(border_subtle);
    ui.painter().rect(
        rect,
        CornerRadius::same(6),
        fill,
        Stroke::new(1.0_f32, stroke_col),
        egui::StrokeKind::Inside,
    );
    let text_pos = Pos2::new(
        rect.left() + pad_x,
        rect.center().y - galley.size().y * 0.5,
    );
    ui.painter().galley(text_pos, galley, text_color);

    // Vector downward caret
    let cx = rect.right() - 10.0;
    let cy = rect.center().y + 0.5;
    let caret = Shape::convex_polygon(
        vec![
            Pos2::new(cx - 3.5, cy - 2.0),
            Pos2::new(cx + 3.5, cy - 2.0),
            Pos2::new(cx, cy + 2.5),
        ],
        if accent.is_some() {
            text_color
        } else {
            text_secondary()
        },
        Stroke::NONE,
    );
    ui.painter().add(caret);

    resp.on_hover_text(hover_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_fit_to_window_scales_down_and_preserves_css_viewport() {
        let mut dev = BrowserDeviceState::default();
        dev.select_preset(DevicePreset::IPhone16ProMax); // 440 x 956
        assert_eq!((dev.width, dev.height), (440, 956));
        assert!(dev.preset.is_mobile_ua());

        // Fit inside a 900 x 500 IDE browser pane
        let res = dev.resolve_viewport(Vec2::new(900.0, 500.0));
        assert!(res.is_framed_device);
        assert!(res.page_zoom < 0.6 && res.page_zoom > 0.45);
        assert!(res.frame_size.y <= 484.5);
        assert_eq!((res.css_width, res.css_height), (440, 956));

        // Rotate to landscape
        dev.rotate();
        assert_eq!((dev.width, dev.height), (956, 440));
    }

    #[test]
    fn throttling_and_menu_selection_round_trip() {
        let mut dev = BrowserDeviceState::default();
        assert!(!dev.throttle_profile().enabled);

        assert!(dev.apply_menu_selection(MENU_KIND_THROTTLING, ThrottlingPreset::Slow4G.tag()));
        let slow = dev.throttle_profile();
        assert!(slow.enabled && !slow.offline);
        assert_eq!(slow.latency_ms, 400);
        assert_eq!(slow.download_kbps, 500);

        assert!(dev.apply_menu_selection(MENU_KIND_THROTTLING, ThrottlingPreset::Offline.tag()));
        assert!(dev.throttle_profile().offline);

        assert!(dev.apply_menu_selection(MENU_KIND_ZOOM, ZoomPreset::Pct75.tag()));
        assert_eq!(dev.zoom, ZoomPreset::Pct75);

        assert!(dev.apply_menu_selection(MENU_KIND_DIMENSIONS, DevicePreset::IPadPro13.tag()));
        assert_eq!(dev.preset, DevicePreset::IPadPro13);
        assert_eq!((dev.width, dev.height), (1024, 1366));
    }
}
