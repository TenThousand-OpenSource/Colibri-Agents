//! High-level page navigation, DOM interaction, JS evaluation, and screenshot commands
//! built on top of `CdpBrowser::call`.

use super::cdp::{CdpBrowser, SAME_TAB_INTERCEPT_JS};
use base64::Engine;
use serde_json::{Value, json};
use std::time::Duration;

impl CdpBrowser {
    pub async fn navigate(&self, url: &str) -> Result<String, String> {
        self.call("Page.navigate", json!({ "url": url })).await?;
        tokio::time::sleep(Duration::from_millis(650)).await;
        for _ in 0..8 {
            let state = self.eval_js("document.readyState").await.unwrap_or_default();
            if state == "complete" || state == "interactive" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        let _ = self.eval_js(SAME_TAB_INTERCEPT_JS).await;
        let live_href = self.eval_js("location.href").await.unwrap_or_else(|_| url.to_string());
        self.set_last_url(live_href).await;
        let title = self.eval_js("document.title").await.unwrap_or_default();
        Ok(format!("CDP navigated to {url} (title: {title})"))
    }

    pub async fn click(&self, selector: Option<&str>, x: Option<f64>, y: Option<f64>) -> Result<String, String> {
        if let Some(sel) = selector.filter(|s| !s.trim().is_empty()) {
            let js = format!(
                "(() => {{ const el = document.querySelector({}); if (!el) return 'NOT_FOUND'; el.scrollIntoView({{block:'center'}}); el.click(); return 'CLICKED:' + el.tagName; }})()",
                serde_json::to_string(sel).unwrap_or_default()
            );
            let res = self.eval_js(&js).await?;
            if res == "NOT_FOUND" {
                return Err(format!("Selector `{sel}` not found in DOM"));
            }
            return Ok(format!("CDP clicked `{sel}` ({res})"));
        }
        if let (Some(px), Some(py)) = (x, y) {
            let hit_desc = self
                .eval_js(&format!(
                    "(() => {{ const el = document.elementFromPoint({px}, {py}); if (!el) return ''; const a = el.closest && el.closest('a[target]'); if (a) a.setAttribute('target', '_self'); const t = (el.innerText || el.getAttribute('aria-label') || el.value || '').trim().replace(/\\s+/g, ' ').slice(0, 36); return '<' + el.tagName.toLowerCase() + '>' + (t ? ' \"' + t + '\"' : ''); }})()"
                ))
                .await
                .unwrap_or_default();

            self.call(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mousePressed",
                    "x": px,
                    "y": py,
                    "button": "left",
                    "buttons": 1,
                    "clickCount": 1,
                    "pointerType": "mouse"
                }),
            )
            .await?;
            tokio::time::sleep(Duration::from_millis(12)).await;
            self.call(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mouseReleased",
                    "x": px,
                    "y": py,
                    "button": "left",
                    "buttons": 0,
                    "clickCount": 1,
                    "pointerType": "mouse"
                }),
            )
            .await?;
            return Ok(if hit_desc.is_empty() {
                format!("Clicked ({px:.0}, {py:.0})")
            } else {
                format!("Clicked ({px:.0}, {py:.0}) {hit_desc}")
            });
        }
        Err("Provide either `selector` or (`x`, `y`) to click".into())
    }

    pub async fn type_text(&self, selector: Option<&str>, text: &str, submit: bool) -> Result<String, String> {
        if let Some(sel) = selector.filter(|s| !s.trim().is_empty()) {
            let js = format!(
                "(() => {{ const el = document.querySelector({}); if (!el) return 'NOT_FOUND'; el.focus(); if ('value' in el) {{ el.value = {}; el.dispatchEvent(new Event('input', {{bubbles:true}})); el.dispatchEvent(new Event('change', {{bubbles:true}})); }} return 'OK'; }})()",
                serde_json::to_string(sel).unwrap_or_default(),
                serde_json::to_string(text).unwrap_or_default()
            );
            let res = self.eval_js(&js).await?;
            if res == "NOT_FOUND" {
                return Err(format!("Input selector `{sel}` not found"));
            }
        } else {
            self.call("Input.insertText", json!({ "text": text })).await?;
        }
        if submit {
            self.call("Input.dispatchKeyEvent", json!({"type":"keyDown","key":"Enter","code":"Enter","windowsVirtualKeyCode":13})).await?;
            self.call("Input.dispatchKeyEvent", json!({"type":"keyUp","key":"Enter","code":"Enter","windowsVirtualKeyCode":13})).await?;
        }
        Ok(format!("CDP typed {} chars (submit={submit})", text.len()))
    }

    pub async fn eval_js(&self, expression: &str) -> Result<String, String> {
        let res = self
            .call(
                "Runtime.evaluate",
                json!({ "expression": expression, "returnByValue": true, "awaitPromise": true }),
            )
            .await?;
        if let Some(exc) = res.get("exceptionDetails") {
            let desc = exc
                .pointer("/exception/description")
                .and_then(Value::as_str)
                .or_else(|| exc.get("text").and_then(Value::as_str))
                .unwrap_or("Uncaught JS exception");
            let line = exc.get("lineNumber").and_then(Value::as_u64);
            let col = exc.get("columnNumber").and_then(Value::as_u64);
            return Err(match (line, col) {
                (Some(l), Some(c)) => format!("JS exception (line {}, col {}): {desc}", l + 1, c + 1),
                _ => format!("JS exception: {desc}"),
            });
        }
        let val = res.pointer("/result/value").cloned().unwrap_or(Value::Null);
        Ok(match val {
            Value::String(s) => s,
            other => other.to_string(),
        })
    }

    pub async fn a11y_dom_snapshot(&self) -> Result<String, String> {
        let js = r#"(() => {
            const els = Array.from(document.querySelectorAll('a,button,input,textarea,select,[role="button"],[role="link"],h1,h2,h3'));
            return els.slice(0, 80).map((el, i) => {
                const r = el.getBoundingClientRect();
                const txt = (el.innerText || el.value || el.getAttribute('aria-label') || el.placeholder || '').trim().slice(0, 70);
                const id = el.id ? '#' + el.id : '';
                return `[${i+1}] <${el.tagName.toLowerCase()}${id}> "${txt}" @(${Math.round(r.x)},${Math.round(r.y)},${Math.round(r.width)}x${Math.round(r.height)})`;
            }).join('\n');
        })()"#;
        self.eval_js(js).await
    }

    pub async fn set_viewport(&self, width: u32, height: u32) -> Result<String, String> {
        let mobile = width <= 500;
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": width,
                "height": height,
                "deviceScaleFactor": 1,
                "mobile": mobile,
            }),
        )
        .await?;
        Ok(format!("CDP viewport set to {width}x{height} (mobile={mobile})"))
    }

    pub async fn scroll(&self, x: f64, y: f64, delta_x: f64, delta_y: f64) -> Result<String, String> {
        self.call(
            "Input.dispatchMouseEvent",
            json!({
                "type": "mouseWheel",
                "x": x,
                "y": y,
                "deltaX": delta_x,
                "deltaY": delta_y,
            }),
        )
        .await?;
        tokio::time::sleep(Duration::from_millis(24)).await;
        Ok(format!("CDP scrolled ({delta_x:.0}, {delta_y:.0})"))
    }

    pub async fn press_key(&self, key: &str) -> Result<String, String> {
        self.call(
            "Input.dispatchKeyEvent",
            json!({ "type": "keyDown", "key": key }),
        )
        .await?;
        self.call(
            "Input.dispatchKeyEvent",
            json!({ "type": "keyUp", "key": key }),
        )
        .await?;
        Ok(format!("CDP pressed key `{key}`"))
    }

    pub async fn capture_screenshot(&self) -> Result<Vec<u8>, String> {
        let res = self.call("Page.captureScreenshot", json!({ "format": "png" })).await?;
        let b64 = res["data"]
            .as_str()
            .ok_or_else(|| "Missing screenshot base64 data".to_string())?;
        base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| format!("Screenshot base64 decode failed: {e}"))
    }

    /// Fast JPEG screenshot (~6-10x smaller & faster than PNG) for smooth interactive scrolling/clicking.
    pub async fn capture_screenshot_fast(&self, quality: u8) -> Result<Vec<u8>, String> {
        let res = self
            .call(
                "Page.captureScreenshot",
                json!({ "format": "jpeg", "quality": quality.clamp(35, 95) }),
            )
            .await?;
        let b64 = res["data"]
            .as_str()
            .ok_or_else(|| "Missing screenshot base64 data".to_string())?;
        base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| format!("Screenshot base64 decode failed: {e}"))
    }
}
