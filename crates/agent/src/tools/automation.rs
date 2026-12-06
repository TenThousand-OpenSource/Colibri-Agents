//! Computer Use (mouse, keyboard, shortcuts, macOS Accessibility UI tree) and Audio/TTS tools.

use crate::tools::{ToolExecutor, ToolOutput, err_out, ok_out as ok_text};
use colibri_ide_runtime::audio::Waveform;
use colibri_ide_runtime::input::{MouseButton, display_logical_size, inspect_frontmost_ui_tree};
use serde_json::Value;

impl ToolExecutor {
    pub(crate) async fn tool_mouse_move(&self, args: &Value) -> ToolOutput {
        let Some(x) = args.get("x").and_then(Value::as_f64) else {
            return err_out("Missing numeric `x`");
        };
        let Some(y) = args.get("y").and_then(Value::as_f64) else {
            return err_out("Missing numeric `y`");
        };
        let ctrl = self.input.clone();
        match tokio::task::spawn_blocking(move || ctrl.mouse_move(x, y)).await {
            Ok(Ok(msg)) => ok_text(msg),
            Ok(Err(e)) => err_out(e),
            Err(e) => err_out(e.to_string()),
        }
    }

    pub(crate) async fn tool_mouse_click(&self, args: &Value) -> ToolOutput {
        let Some(x) = args.get("x").and_then(Value::as_f64) else {
            return err_out("Missing numeric `x`");
        };
        let Some(y) = args.get("y").and_then(Value::as_f64) else {
            return err_out("Missing numeric `y`");
        };
        let btn = args
            .get("button")
            .and_then(Value::as_str)
            .map(MouseButton::from_str_loose)
            .unwrap_or(MouseButton::Left);
        let clicks = args.get("clicks").and_then(Value::as_u64).unwrap_or(1) as u32;
        let ctrl = self.input.clone();
        match tokio::task::spawn_blocking(move || ctrl.mouse_click(x, y, btn, clicks)).await {
            Ok(Ok(msg)) => ok_text(msg),
            Ok(Err(e)) => err_out(e),
            Err(e) => err_out(e.to_string()),
        }
    }

    pub(crate) async fn tool_mouse_drag(&self, args: &Value) -> ToolOutput {
        let (Some(fx), Some(fy), Some(tx), Some(ty)) = (
            args.get("from_x").and_then(Value::as_f64),
            args.get("from_y").and_then(Value::as_f64),
            args.get("to_x").and_then(Value::as_f64),
            args.get("to_y").and_then(Value::as_f64),
        ) else {
            return err_out("Missing `from_x`, `from_y`, `to_x`, `to_y`");
        };
        let ctrl = self.input.clone();
        match tokio::task::spawn_blocking(move || ctrl.mouse_drag(fx, fy, tx, ty)).await {
            Ok(Ok(msg)) => ok_text(msg),
            Ok(Err(e)) => err_out(e),
            Err(e) => err_out(e.to_string()),
        }
    }

    pub(crate) async fn tool_mouse_scroll(&self, args: &Value) -> ToolOutput {
        let x = args.get("x").and_then(Value::as_f64);
        let y = args.get("y").and_then(Value::as_f64);
        let dx = args.get("dx").and_then(Value::as_i64).unwrap_or(0) as i32;
        let dy = args.get("dy").and_then(Value::as_i64).unwrap_or(-5) as i32;
        let ctrl = self.input.clone();
        match tokio::task::spawn_blocking(move || ctrl.mouse_scroll(x, y, dx, dy)).await {
            Ok(Ok(msg)) => ok_text(msg),
            Ok(Err(e)) => err_out(e),
            Err(e) => err_out(e.to_string()),
        }
    }

    pub(crate) async fn tool_keyboard_type(&self, args: &Value) -> ToolOutput {
        let Some(text) = args.get("text").and_then(Value::as_str).map(str::to_string) else {
            return err_out("Missing required `text`");
        };
        let ctrl = self.input.clone();
        match tokio::task::spawn_blocking(move || ctrl.keyboard_type(&text)).await {
            Ok(Ok(msg)) => ok_text(msg),
            Ok(Err(e)) => err_out(e),
            Err(e) => err_out(e.to_string()),
        }
    }

    pub(crate) async fn tool_keyboard_shortcut(&self, args: &Value) -> ToolOutput {
        let keys: Vec<String> = args
            .get("keys")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        if keys.is_empty() {
            return err_out("Missing `keys` array (e.g. [\"cmd\", \"c\"])");
        }
        let ctrl = self.input.clone();
        match tokio::task::spawn_blocking(move || ctrl.keyboard_shortcut(&keys)).await {
            Ok(Ok(msg)) => ok_text(msg),
            Ok(Err(e)) => err_out(e),
            Err(e) => err_out(e.to_string()),
        }
    }

    pub(crate) async fn tool_ui_tree(&self, args: &Value) -> ToolOutput {
        let app = args.get("app").and_then(Value::as_str);
        let max_el = args.get("max_elements").and_then(Value::as_u64).unwrap_or(60) as usize;
        let (dw, dh) = display_logical_size();
        match inspect_frontmost_ui_tree(app, max_el).await {
            Ok(els) => {
                let mut out = format!("Display logical size: {dw}x{dh} | Found {} UI element(s):\n", els.len());
                for e in els {
                    let cx = e.x + e.w / 2;
                    let cy = e.y + e.h / 2;
                    out.push_str(&format!(
                        "[{}] {} \"{}\" center=({cx},{cy}) box=({},{},{}x{})\n",
                        e.index, e.role, e.name, e.x, e.y, e.w, e.h
                    ));
                }
                ok_text(out)
            }
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_play_audio(&self, args: &Value) -> ToolOutput {
        let Some(raw) = args.get("path").and_then(Value::as_str) else {
            return err_out("Missing required `path` to audio file");
        };
        let path = self.resolve_path(raw);
        let vol = args.get("volume").and_then(Value::as_f64).map(|v| v as f32);
        match self.audio.play_file(&path, vol).await {
            Ok(msg) => ok_text(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_play_tone(&self, args: &Value) -> ToolOutput {
        let freq = args.get("freq_hz").and_then(Value::as_f64).unwrap_or(440.0) as f32;
        let dur = args.get("duration_ms").and_then(Value::as_u64).unwrap_or(250) as u32;
        let wf = args
            .get("waveform")
            .and_then(Value::as_str)
            .map(Waveform::from_str_loose)
            .unwrap_or(Waveform::Sine);
        let vol = args.get("volume").and_then(Value::as_f64).map(|v| v as f32);
        match self.audio.play_tone(freq, dur, wf, vol).await {
            Ok(msg) => ok_text(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_speak_text(&self, args: &Value) -> ToolOutput {
        let Some(text) = args.get("text").and_then(Value::as_str) else {
            return err_out("Missing required `text`");
        };
        let voice = args.get("voice").and_then(Value::as_str);
        let rate = args.get("rate_wpm").and_then(Value::as_u64).map(|r| r as u32);
        match self.audio.speak_text(text, voice, rate).await {
            Ok(msg) => ok_text(msg),
            Err(e) => err_out(e),
        }
    }
}
