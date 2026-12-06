//! Low-level macOS CoreGraphics `CGEvent` bindings for mouse & Unicode keyboard input.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Center,
}

impl MouseButton {
    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "right" | "secondary" => Self::Right,
            "middle" | "center" => Self::Center,
            _ => Self::Left,
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::MouseButton;
    use std::ffi::c_void;
    use std::thread;
    use std::time::Duration;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    type CGEventRef = *mut c_void;
    type CGEventSourceRef = *const c_void;

    const K_CG_HID_EVENT_TAP: u32 = 0;
    const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
    const K_CG_EVENT_LEFT_MOUSE_UP: u32 = 2;
    const K_CG_EVENT_RIGHT_MOUSE_DOWN: u32 = 3;
    const K_CG_EVENT_RIGHT_MOUSE_UP: u32 = 4;
    const K_CG_EVENT_MOUSE_MOVED: u32 = 5;
    const K_CG_EVENT_LEFT_MOUSE_DRAGGED: u32 = 6;
    const K_CG_EVENT_OTHER_MOUSE_DOWN: u32 = 25;
    const K_CG_EVENT_OTHER_MOUSE_UP: u32 = 26;
    const K_CG_MOUSE_EVENT_CLICK_STATE: u32 = 1;
    const K_CG_SCROLL_EVENT_UNIT_LINE: u32 = 1;

    const FLAG_SHIFT: u64 = 0x0002_0000;
    const FLAG_CONTROL: u64 = 0x0004_0000;
    const FLAG_ALTERNATE: u64 = 0x0008_0000;
    const FLAG_COMMAND: u64 = 0x0010_0000;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayPixelsWide(display: u32) -> usize;
        fn CGDisplayPixelsHigh(display: u32) -> usize;
        fn CGEventCreateMouseEvent(
            source: CGEventSourceRef,
            mouse_type: u32,
            mouse_cursor_position: CGPoint,
            mouse_button: u32,
        ) -> CGEventRef;
        fn CGEventCreateKeyboardEvent(
            source: CGEventSourceRef,
            virtual_key: u16,
            key_down: bool,
        ) -> CGEventRef;
        fn CGEventKeyboardSetUnicodeString(
            event: CGEventRef,
            string_length: usize,
            unicode_string: *const u16,
        );
        fn CGEventSetFlags(event: CGEventRef, flags: u64);
        fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
        fn CGEventCreateScrollWheelEvent(
            source: CGEventSourceRef,
            units: u32,
            wheel_count: u32,
            wheel1: i32,
            wheel2: i32,
        ) -> CGEventRef;
        fn CGEventPost(tap: u32, event: CGEventRef);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    pub fn display_logical_size() -> (usize, usize) {
        unsafe {
            let id = CGMainDisplayID();
            (CGDisplayPixelsWide(id), CGDisplayPixelsHigh(id))
        }
    }

    unsafe fn post_and_release(ev: CGEventRef) -> Result<(), String> {
        if ev.is_null() {
            return Err("CoreGraphics failed to create CGEvent (check macOS Accessibility permissions)".into());
        }
        unsafe {
            CGEventPost(K_CG_HID_EVENT_TAP, ev);
            CFRelease(ev as *const c_void);
        }
        Ok(())
    }

    pub fn mouse_move(x: f64, y: f64) -> Result<(), String> {
        unsafe {
            let ev = CGEventCreateMouseEvent(std::ptr::null(), K_CG_EVENT_MOUSE_MOVED, CGPoint { x, y }, 0);
            post_and_release(ev)
        }
    }

    pub fn mouse_click(x: f64, y: f64, button: MouseButton, clicks: u32) -> Result<(), String> {
        let (down_ty, up_ty, btn_code) = match button {
            MouseButton::Left => (K_CG_EVENT_LEFT_MOUSE_DOWN, K_CG_EVENT_LEFT_MOUSE_UP, 0),
            MouseButton::Right => (K_CG_EVENT_RIGHT_MOUSE_DOWN, K_CG_EVENT_RIGHT_MOUSE_UP, 1),
            MouseButton::Center => (K_CG_EVENT_OTHER_MOUSE_DOWN, K_CG_EVENT_OTHER_MOUSE_UP, 2),
        };
        let pt = CGPoint { x, y };
        let count = clicks.clamp(1, 3);
        mouse_move(x, y)?;
        thread::sleep(Duration::from_millis(12));
        for n in 1..=count {
            unsafe {
                let down = CGEventCreateMouseEvent(std::ptr::null(), down_ty, pt, btn_code);
                if !down.is_null() {
                    CGEventSetIntegerValueField(down, K_CG_MOUSE_EVENT_CLICK_STATE, i64::from(n));
                }
                post_and_release(down)?;
                thread::sleep(Duration::from_millis(18));
                let up = CGEventCreateMouseEvent(std::ptr::null(), up_ty, pt, btn_code);
                if !up.is_null() {
                    CGEventSetIntegerValueField(up, K_CG_MOUSE_EVENT_CLICK_STATE, i64::from(n));
                }
                post_and_release(up)?;
            }
            if n < count {
                thread::sleep(Duration::from_millis(35));
            }
        }
        Ok(())
    }

    pub fn mouse_drag(from_x: f64, from_y: f64, to_x: f64, to_y: f64) -> Result<(), String> {
        mouse_move(from_x, from_y)?;
        unsafe {
            let down = CGEventCreateMouseEvent(
                std::ptr::null(),
                K_CG_EVENT_LEFT_MOUSE_DOWN,
                CGPoint { x: from_x, y: from_y },
                0,
            );
            post_and_release(down)?;
            let steps = 12;
            for i in 1..=steps {
                let t = f64::from(i) / f64::from(steps);
                let pt = CGPoint {
                    x: from_x + (to_x - from_x) * t,
                    y: from_y + (to_y - from_y) * t,
                };
                let drag = CGEventCreateMouseEvent(std::ptr::null(), K_CG_EVENT_LEFT_MOUSE_DRAGGED, pt, 0);
                post_and_release(drag)?;
                thread::sleep(Duration::from_millis(12));
            }
            let up = CGEventCreateMouseEvent(
                std::ptr::null(),
                K_CG_EVENT_LEFT_MOUSE_UP,
                CGPoint { x: to_x, y: to_y },
                0,
            );
            post_and_release(up)
        }
    }

    pub fn mouse_scroll(dx: i32, dy: i32) -> Result<(), String> {
        unsafe {
            let ev = CGEventCreateScrollWheelEvent(
                std::ptr::null(),
                K_CG_SCROLL_EVENT_UNIT_LINE,
                2,
                dy,
                dx,
            );
            post_and_release(ev)
        }
    }

    pub fn keyboard_type_unicode(text: &str) -> Result<(), String> {
        for ch in text.chars() {
            if ch == '\n' {
                keyboard_shortcut(&["return".to_string()])?;
                continue;
            }
            if ch == '\t' {
                keyboard_shortcut(&["tab".to_string()])?;
                continue;
            }
            let mut buf = [0u16; 2];
            let utf16 = ch.encode_utf16(&mut buf);
            unsafe {
                let down = CGEventCreateKeyboardEvent(std::ptr::null(), 0, true);
                if !down.is_null() {
                    CGEventKeyboardSetUnicodeString(down, utf16.len(), utf16.as_ptr());
                }
                post_and_release(down)?;
                let up = CGEventCreateKeyboardEvent(std::ptr::null(), 0, false);
                if !up.is_null() {
                    CGEventKeyboardSetUnicodeString(up, utf16.len(), utf16.as_ptr());
                }
                post_and_release(up)?;
            }
            thread::sleep(Duration::from_millis(4));
        }
        Ok(())
    }

    pub fn keyboard_shortcut(keys: &[String]) -> Result<(), String> {
        if keys.is_empty() {
            return Err("Shortcut keys array cannot be empty".into());
        }
        let mut flags = 0u64;
        let mut main_code: Option<u16> = None;

        for raw in keys {
            let k = raw.trim().to_lowercase();
            match k.as_str() {
                "cmd" | "command" | "meta" | "super" => flags |= FLAG_COMMAND,
                "ctrl" | "control" => flags |= FLAG_CONTROL,
                "alt" | "option" | "opt" => flags |= FLAG_ALTERNATE,
                "shift" => flags |= FLAG_SHIFT,
                other => {
                    main_code = Some(
                        macos_keycode(other)
                            .ok_or_else(|| format!("Unknown key name `{raw}`"))?,
                    );
                }
            }
        }
        let code = main_code.ok_or_else(|| "Shortcut requires a non-modifier key".to_string())?;
        unsafe {
            let down = CGEventCreateKeyboardEvent(std::ptr::null(), code, true);
            if !down.is_null() && flags != 0 {
                CGEventSetFlags(down, flags);
            }
            post_and_release(down)?;
            thread::sleep(Duration::from_millis(16));
            let up = CGEventCreateKeyboardEvent(std::ptr::null(), code, false);
            if !up.is_null() && flags != 0 {
                CGEventSetFlags(up, flags);
            }
            post_and_release(up)
        }
    }

    fn macos_keycode(key: &str) -> Option<u16> {
        Some(match key {
            "a" => 0x00, "s" => 0x01, "d" => 0x02, "f" => 0x03, "h" => 0x04, "g" => 0x05,
            "z" => 0x06, "x" => 0x07, "c" => 0x08, "v" => 0x09, "b" => 0x0B, "q" => 0x0C,
            "w" => 0x0D, "e" => 0x0E, "r" => 0x0F, "y" => 0x10, "t" => 0x11, "1" => 0x12,
            "2" => 0x13, "3" => 0x14, "4" => 0x15, "6" => 0x16, "5" => 0x17, "=" => 0x18,
            "9" => 0x19, "7" => 0x1A, "-" => 0x1B, "8" => 0x1C, "0" => 0x1D, "]" => 0x1E,
            "o" => 0x1F, "u" => 0x20, "[" => 0x21, "i" => 0x22, "p" => 0x23, "l" => 0x25,
            "j" => 0x26, "'" => 0x27, "k" => 0x28, ";" => 0x29, "\\" => 0x2A, "," => 0x2B,
            "/" => 0x2C, "n" => 0x2D, "m" => 0x2E, "." => 0x2F, "`" => 0x32,
            "return" | "enter" => 0x24,
            "tab" => 0x30,
            "space" => 0x31,
            "backspace" | "delete" => 0x33,
            "esc" | "escape" => 0x35,
            "left" | "arrowleft" => 0x7B,
            "right" | "arrowright" => 0x7C,
            "down" | "arrowdown" => 0x7D,
            "up" | "arrowup" => 0x7E,
            "home" => 0x73,
            "end" => 0x77,
            "pageup" => 0x74,
            "pagedown" => 0x79,
            "f1" => 0x7A, "f2" => 0x78, "f3" => 0x63, "f4" => 0x76, "f5" => 0x60,
            "f6" => 0x61, "f7" => 0x62, "f8" => 0x64, "f9" => 0x65, "f10" => 0x6D,
            "f11" => 0x67, "f12" => 0x6F,
            _ => return None,
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod mac {
    use super::MouseButton;
    pub fn display_logical_size() -> (usize, usize) { (1440, 900) }
    pub fn mouse_move(_x: f64, _y: f64) -> Result<(), String> { Err("macOS only".into()) }
    pub fn mouse_click(_x: f64, _y: f64, _b: MouseButton, _c: u32) -> Result<(), String> { Err("macOS only".into()) }
    pub fn mouse_drag(_fx: f64, _fy: f64, _tx: f64, _ty: f64) -> Result<(), String> { Err("macOS only".into()) }
    pub fn mouse_scroll(_dx: i32, _dy: i32) -> Result<(), String> { Err("macOS only".into()) }
    pub fn keyboard_type_unicode(_t: &str) -> Result<(), String> { Err("macOS only".into()) }
    pub fn keyboard_shortcut(_k: &[String]) -> Result<(), String> { Err("macOS only".into()) }
}

pub use mac::*;
