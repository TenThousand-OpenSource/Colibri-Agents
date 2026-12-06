use base64::Engine;
use image::imageops::FilterType;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

#[derive(Clone)]
pub struct BrowserScreenshot {
    pub id: u64,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub jpeg_base64: String,
    pub saved_path: PathBuf,
}

pub fn find_headless_chrome() -> Option<PathBuf> {
    [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
    ]
    .into_iter()
    .map(Path::new)
    .find(|p| p.is_file())
    .map(Path::to_path_buf)
}

pub async fn render_chrome_screenshot(
    chrome: &Path,
    url: &str,
    vw: u32,
    vh: u32,
    id: u64,
) -> Result<(BrowserScreenshot, Vec<String>), String> {
    let dir = std::env::temp_dir().join("colibri-ide-browser");
    let _ = std::fs::create_dir_all(&dir);
    let out_png = dir.join(format!("page-{id}.png"));

    let mut cmd = Command::new(chrome);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--no-sandbox",
        "--hide-scrollbars",
        "--force-device-scale-factor=1",
        &format!("--window-size={vw},{vh}"),
        "--virtual-time-budget=3500",
        &format!("--screenshot={}", out_png.display()),
        url,
    ])
    .kill_on_drop(true)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let output = tokio::time::timeout(Duration::from_secs(18), cmd.output())
        .await
        .map_err(|_| "Headless visual render timed out".to_string())?
        .map_err(|e| format!("Failed to invoke Chrome: {e}"))?;

    let notes: Vec<String> = String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|l| l.contains("CONSOLE") || l.contains("Uncaught") || l.contains("ERROR:"))
        .map(|l| l.trim().to_string())
        .collect();

    if !out_png.is_file() {
        return Err("Headless Chrome produced no screenshot".to_string());
    }

    let png_path = out_png.clone();
    let (width, height, rgba, jpeg_base64) = tokio::task::spawn_blocking(move || {
        let img = image::open(&png_path).map_err(|e| format!("PNG decode error: {e}"))?;
        let resized = if img.width() > 1440 || img.height() > 1080 {
            img.resize(1440, 1080, FilterType::Triangle)
        } else {
            img
        };
        let rgba_img = resized.to_rgba8();
        let (w, h) = rgba_img.dimensions();
        let mut buf = Cursor::new(Vec::new());
        resized
            .to_rgb8()
            .write_to(&mut buf, image::ImageFormat::Jpeg)
            .map_err(|e| format!("JPEG encode error: {e}"))?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());
        Ok::<_, String>((w as usize, h as usize, rgba_img.into_raw(), b64))
    })
    .await
    .map_err(|e| format!("Image worker error: {e}"))??;

    Ok((
        BrowserScreenshot {
            id,
            width,
            height,
            rgba,
            jpeg_base64,
            saved_path: out_png,
        },
        notes,
    ))
}
