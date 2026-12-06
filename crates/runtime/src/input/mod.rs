//! Native macOS CoreGraphics `CGEvent` mouse & Unicode keyboard automation +
//! Accessibility UI tree inspection + Emergency Kill-Switch failsafe.

pub mod ax_tree;
pub mod cgevent;

pub use ax_tree::{UiElement, inspect_frontmost_ui_tree};
pub use cgevent::{MouseButton, display_logical_size};

use colibri_ide_core::LogStore;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Safe facade for Computer Use input (mouse, keyboard, shortcuts, accessibility tree)
/// guarded by a global Emergency Kill-Switch.
#[derive(Clone)]
pub struct InputController {
    emergency_stopped: Arc<AtomicBool>,
    logs: LogStore,
}

impl InputController {
    pub fn new(logs: LogStore) -> Self {
        Self {
            emergency_stopped: Arc::new(AtomicBool::new(false)),
            logs,
        }
    }

    pub fn trigger_emergency_stop(&self) {
        self.emergency_stopped.store(true, Ordering::SeqCst);
        self.logs.warn("input", "EMERGENCY STOP triggered — all automated mouse/keyboard input halted");
    }

    pub fn reset_emergency_stop(&self) {
        self.emergency_stopped.store(false, Ordering::SeqCst);
        self.logs.info("input", "Input controller emergency stop cleared");
    }

    pub fn is_emergency_stopped(&self) -> bool {
        self.emergency_stopped.load(Ordering::SeqCst)
    }

    fn ensure_allowed(&self) -> Result<(), String> {
        if self.is_emergency_stopped() {
            return Err("Blocked by Emergency Kill-Switch. Reset Emergency Stop in UI to resume input.".into());
        }
        Ok(())
    }

    pub fn mouse_move(&self, x: f64, y: f64) -> Result<String, String> {
        self.ensure_allowed()?;
        cgevent::mouse_move(x, y)?;
        let msg = format!("Moved mouse to ({x:.0}, {y:.0})");
        self.logs.info("input", &msg);
        Ok(msg)
    }

    pub fn mouse_click(&self, x: f64, y: f64, button: MouseButton, clicks: u32) -> Result<String, String> {
        self.ensure_allowed()?;
        cgevent::mouse_click(x, y, button, clicks)?;
        let msg = format!("Clicked {button:?} x{clicks} at ({x:.0}, {y:.0})");
        self.logs.info("input", &msg);
        Ok(msg)
    }

    pub fn mouse_drag(&self, from_x: f64, from_y: f64, to_x: f64, to_y: f64) -> Result<String, String> {
        self.ensure_allowed()?;
        cgevent::mouse_drag(from_x, from_y, to_x, to_y)?;
        let msg = format!("Dragged from ({from_x:.0}, {from_y:.0}) to ({to_x:.0}, {to_y:.0})");
        self.logs.info("input", &msg);
        Ok(msg)
    }

    pub fn mouse_scroll(&self, x: Option<f64>, y: Option<f64>, dx: i32, dy: i32) -> Result<String, String> {
        self.ensure_allowed()?;
        if let (Some(px), Some(py)) = (x, y) {
            cgevent::mouse_move(px, py)?;
        }
        cgevent::mouse_scroll(dx, dy)?;
        let msg = format!("Scrolled (dx={dx}, dy={dy})");
        self.logs.info("input", &msg);
        Ok(msg)
    }

    pub fn keyboard_type(&self, text: &str) -> Result<String, String> {
        self.ensure_allowed()?;
        cgevent::keyboard_type_unicode(text)?;
        let msg = format!("Typed {} character(s)", text.chars().count());
        self.logs.info("input", &msg);
        Ok(msg)
    }

    pub fn keyboard_shortcut(&self, keys: &[String]) -> Result<String, String> {
        self.ensure_allowed()?;
        cgevent::keyboard_shortcut(keys)?;
        let msg = format!("Pressed shortcut [{}]", keys.join("+"));
        self.logs.info("input", &msg);
        Ok(msg)
    }
}
