//! Interactive CDP frame refresh, click/scroll/type/key actions, and viewport resizing
//! for `TestingBrowser`.

use super::{BrowserScreenshot, TestingBrowser};
use std::sync::atomic::Ordering;
use std::time::Duration;

impl TestingBrowser {
    pub(super) async fn render_via_cdp(
        &self,
        url: &str,
        vw: u32,
        vh: u32,
        shot_id: u64,
    ) -> Result<BrowserScreenshot, String> {
        self.cdp.set_viewport(vw, vh).await?;
        self.cdp.navigate(url).await?;
        let img_bytes = self.cdp.capture_screenshot_fast(78).await?;
        decode_image_to_screenshot(img_bytes, shot_id).await
    }

    async fn ensure_cdp_synced(&self) -> Result<(), String> {
        let (target_url, vw, vh) = {
            let g = self.inner.lock().unwrap();
            (
                g.current.as_ref().map(|p| p.final_url.clone()),
                g.viewport_width,
                g.viewport_height,
            )
        };
        let Some(url) = target_url.filter(|u| u.starts_with("http://") || u.starts_with("https://")) else {
            return Ok(());
        };
        let cdp_url = self.cdp.current_url().await;
        if cdp_url.is_none() || cdp_url.as_deref() == Some("about:blank") {
            self.cdp.set_viewport(vw, vh).await?;
            self.cdp.navigate(&url).await?;
        }
        Ok(())
    }

    pub async fn refresh_cdp_frame(&self) -> Result<(), String> {
        self.ensure_cdp_synced().await?;
        let shot_id = self.next_id();
        let img_bytes = self.cdp.capture_screenshot_fast(76).await?;
        let shot = decode_image_to_screenshot(img_bytes, shot_id).await?;
        let live_url = self.cdp.eval_js("location.href").await.ok();
        let live_title = self.cdp.eval_js("document.title").await.ok();
        let mut g = self.inner.lock().unwrap();
        let mut pushed_url: Option<String> = None;
        if let Some(ref mut page) = g.current {
            page.screenshot = Some(shot);
            if let Some(u) = live_url.filter(|s| s.starts_with("http")) {
                if page.final_url != u {
                    pushed_url = Some(u.clone());
                }
                page.final_url = u;
            }
            if let Some(t) = live_title.filter(|s| !s.is_empty()) {
                page.title = t;
            }
        }
        if let Some(u) = pushed_url {
            if let Some(idx) = g.history_index {
                g.history.truncate(idx + 1);
            }
            g.history.push(u);
            g.history_index = Some(g.history.len() - 1);
        }
        Ok(())
    }

    /// Ultra-fast scroll frame refresh: skips redundant `location.href` / `document.title`
    /// JS round-trips and decodes a lightweight JPEG off the async reactor.
    async fn refresh_cdp_frame_scroll_only(&self) -> Result<(), String> {
        let shot_id = self.next_id();
        let img_bytes = self.cdp.capture_screenshot_fast(68).await?;
        let shot = decode_image_to_screenshot(img_bytes, shot_id).await?;
        let mut g = self.inner.lock().unwrap();
        if let Some(ref mut page) = g.current {
            page.screenshot = Some(shot);
        }
        Ok(())
    }

    async fn with_interaction_guard<F>(&self, op: F) -> Result<(), String>
    where
        F: std::future::Future<Output = Result<(), String>>,
    {
        {
            let mut g = self.inner.lock().unwrap();
            g.interacting = true;
            g.last_error = None;
        }
        let res = op.await;
        {
            let mut g = self.inner.lock().unwrap();
            g.interacting = false;
            if let Err(ref e) = res {
                g.last_error = Some(e.clone());
            }
        }
        res
    }

    pub async fn interact_click(&self, x: f64, y: f64) -> Result<(), String> {
        self.with_interaction_guard(async {
            self.ensure_cdp_synced().await?;
            let summary = self.cdp.click(None, Some(x), Some(y)).await?;
            {
                let mut g = self.inner.lock().unwrap();
                g.last_interaction = Some(summary.clone());
            }
            self.logs.info("browser", &summary);
            tokio::time::sleep(Duration::from_millis(85)).await;
            for _ in 0..4 {
                let state = self.cdp.eval_js("document.readyState").await.unwrap_or_default();
                if state == "complete" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
            self.refresh_cdp_frame().await
        })
        .await
    }

    pub async fn interact_scroll(&self, x: f64, y: f64, dx: f64, dy: f64) -> Result<(), String> {
        if self
            .scroll_in_flight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Ok(());
        }
        let res = async {
            self.ensure_cdp_synced().await?;
            self.cdp.scroll(x, y, dx, dy).await?;
            self.refresh_cdp_frame_scroll_only().await
        }
        .await;
        self.scroll_in_flight.store(false, Ordering::SeqCst);
        if let Err(ref e) = res {
            self.inner.lock().unwrap().last_error = Some(e.clone());
        }
        res
    }

    pub async fn interact_type(&self, text: &str, submit: bool) -> Result<(), String> {
        self.with_interaction_guard(async {
            self.ensure_cdp_synced().await?;
            let summary = self.cdp.type_text(None, text, submit).await?;
            self.inner.lock().unwrap().last_interaction = Some(summary);
            tokio::time::sleep(Duration::from_millis(120)).await;
            self.refresh_cdp_frame().await
        })
        .await
    }

    pub async fn interact_key(&self, key: &str) -> Result<(), String> {
        self.with_interaction_guard(async {
            self.ensure_cdp_synced().await?;
            let summary = self.cdp.press_key(key).await?;
            self.inner.lock().unwrap().last_interaction = Some(summary);
            tokio::time::sleep(Duration::from_millis(100)).await;
            self.refresh_cdp_frame().await
        })
        .await
    }

    /// Updates browser viewport size and immediately re-renders the active page at that viewport.
    pub async fn apply_viewport_and_refresh(&self, w: u32, h: u32) -> Result<(), String> {
        self.set_viewport(w, h);
        let cur_url = self.current_page().map(|p| p.final_url);
        if let Some(url) = cur_url {
            if self.cdp.set_viewport(w, h).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(200)).await;
                if self.refresh_cdp_frame().await.is_ok() {
                    return Ok(());
                }
            }
            let _ = self.navigate(&url, true, false).await?;
        }
        Ok(())
    }
}

async fn decode_image_to_screenshot(img_bytes: Vec<u8>, id: u64) -> Result<BrowserScreenshot, String> {
    tokio::task::spawn_blocking(move || {
        use base64::Engine;
        let img = image::load_from_memory(&img_bytes)
            .map_err(|e| format!("Failed decoding CDP screenshot: {e}"))?;
        let rgba = img.to_rgba8();
        let (width, height) = rgba.dimensions();
        Ok(BrowserScreenshot {
            id,
            width: width as usize,
            height: height as usize,
            rgba: rgba.into_raw(),
            jpeg_base64: base64::engine::general_purpose::STANDARD.encode(&img_bytes),
            saved_path: std::env::temp_dir().join(format!("colibri-cdp-shot-{id}.jpg")),
        })
    })
    .await
    .map_err(|e| format!("Screenshot decode task panicked: {e}"))?
}
