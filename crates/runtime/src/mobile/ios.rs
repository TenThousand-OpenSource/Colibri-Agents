//! iOS Simulator driver powered by `xcrun simctl`, `Simulator.app`, and macOS Accessibility/CGEvent.

use crate::input::{cgevent, inspect_frontmost_ui_tree};
use crate::mobile::{MobileDevice, MobilePlatform, MobileScreenshot, MobileUiNode, decode_mobile_png};
use crate::terminal::runner::enriched_path;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;

/// Parses `xcrun simctl list devices available -j` output into structured `MobileDevice` entries.
pub fn parse_ios_simctl_json(raw: &str) -> Result<Vec<MobileDevice>, String> {
    let val: Value = serde_json::from_str(raw).map_err(|e| format!("Invalid simctl JSON: {e}"))?;
    let Some(by_runtime) = val.get("devices").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (runtime_key, list) in by_runtime {
        let rt_short = runtime_key
            .rsplit('.')
            .next()
            .unwrap_or(runtime_key)
            .replace('-', " ");
        let Some(arr) = list.as_array() else { continue };
        for d in arr {
            if d.get("isAvailable").and_then(Value::as_bool) == Some(false) {
                continue;
            }
            let Some(udid) = d.get("udid").and_then(Value::as_str) else { continue };
            let name = d.get("name").and_then(Value::as_str).unwrap_or("iPhone");
            let state = d.get("state").and_then(Value::as_str).unwrap_or("Shutdown");
            out.push(MobileDevice {
                id: udid.to_string(),
                name: name.to_string(),
                platform: MobilePlatform::Ios,
                runtime: rt_short.clone(),
                state: state.to_string(),
                is_emulator: true,
            });
        }
    }
    Ok(out)
}

pub async fn list_ios_simulators() -> Result<Vec<MobileDevice>, String> {
    let out = run_xcrun(&["simctl", "list", "devices", "available", "-j"], 8).await?;
    parse_ios_simctl_json(&out)
}

pub async fn boot_ios(udid: &str) -> Result<String, String> {
    let _ = run_xcrun(&["simctl", "boot", udid], 15).await;
    let _ = Command::new("open")
        .args(["-a", "Simulator", "--args", "-CurrentDeviceUDID", udid])
        .kill_on_drop(true)
        .status()
        .await;
    Ok(format!("Booted iOS Simulator `{udid}` and opened Simulator.app"))
}

pub async fn shutdown_ios(udid: &str) -> Result<String, String> {
    let _ = run_xcrun(&["simctl", "shutdown", udid], 12).await?;
    Ok(format!("Shut down iOS Simulator `{udid}`"))
}

pub async fn install_and_launch_ios(
    udid: &str,
    app_path: Option<&Path>,
    bundle_id: Option<&str>,
) -> Result<String, String> {
    let mut notes = Vec::new();
    if let Some(path) = app_path {
        let _ = run_xcrun(&["simctl", "install", udid, &path.display().to_string()], 30).await?;
        notes.push(format!("Installed {}", path.display()));
    }
    if let Some(bid) = bundle_id.filter(|s| !s.trim().is_empty()) {
        let out = run_xcrun(&["simctl", "launch", udid, bid.trim()], 15).await?;
        notes.push(format!("Launched `{bid}` ({})", out.trim()));
    }
    if notes.is_empty() {
        return Err("Provide `app_path` (.app bundle) and/or `bundle_id` for iOS".into());
    }
    Ok(notes.join("; "))
}

pub async fn screenshot_ios(udid: &str, shot_id: u64) -> Result<MobileScreenshot, String> {
    let tmp = std::env::temp_dir().join(format!("colibri-ios-shot-{shot_id}.png"));
    let _ = run_xcrun(&["simctl", "io", udid, "screenshot", &tmp.display().to_string()], 12).await?;
    let bytes = tokio::fs::read(&tmp)
        .await
        .map_err(|e| format!("Failed reading iOS screenshot: {e}"))?;
    decode_mobile_png(&bytes, shot_id, udid, tmp)
}

pub async fn open_deeplink_ios(udid: &str, url: &str) -> Result<String, String> {
    let _ = run_xcrun(&["simctl", "openurl", udid, url], 10).await?;
    Ok(format!("Opened iOS deep link `{url}` on `{udid}`"))
}

pub async fn read_logs_ios(udid: &str, filter: Option<&str>, lines: usize) -> Result<Vec<String>, String> {
    let out = run_xcrun(
        &["simctl", "spawn", udid, "log", "show", "--last", "30s", "--style", "compact"],
        10,
    )
    .await?;
    let q = filter.unwrap_or("").trim().to_lowercase();
    let mut collected: Vec<String> = out
        .lines()
        .filter(|l| q.is_empty() || l.to_lowercase().contains(&q))
        .map(str::to_string)
        .collect();
    let keep = lines.clamp(10, 300);
    if collected.len() > keep {
        collected.drain(..collected.len() - keep);
    }
    Ok(collected)
}

pub async fn ui_tree_ios() -> Result<Vec<MobileUiNode>, String> {
    let els = inspect_frontmost_ui_tree(Some("Simulator"), 80).await?;
    Ok(els
        .into_iter()
        .map(|e| MobileUiNode {
            index: e.index,
            role: e.role,
            text: e.name,
            resource_id: String::new(),
            x: e.x,
            y: e.y,
            w: e.w,
            h: e.h,
        })
        .collect())
}

pub async fn tap_ios(x: i32, y: i32) -> Result<String, String> {
    let _ = focus_simulator().await;
    let (wx, wy) = simulator_window_origin().await.unwrap_or((0, 0));
    let (sx, sy) = (f64::from(wx + x), f64::from(wy + y));
    tokio::task::spawn_blocking(move || cgevent::mouse_click(sx, sy, cgevent::MouseButton::Left, 1))
        .await
        .map_err(|e| e.to_string())??;
    Ok(format!("Tapped iOS Simulator at ({x}, {y}) [screen ({sx:.0}, {sy:.0})]"))
}

pub async fn swipe_ios(x1: i32, y1: i32, x2: i32, y2: i32) -> Result<String, String> {
    let _ = focus_simulator().await;
    let (wx, wy) = simulator_window_origin().await.unwrap_or((0, 0));
    let (fx, fy, tx, ty) = (
        f64::from(wx + x1),
        f64::from(wy + y1),
        f64::from(wx + x2),
        f64::from(wy + y2),
    );
    tokio::task::spawn_blocking(move || cgevent::mouse_drag(fx, fy, tx, ty))
        .await
        .map_err(|e| e.to_string())??;
    Ok(format!("Swiped iOS Simulator ({x1},{y1}) -> ({x2},{y2})"))
}

pub async fn type_ios(text: &str) -> Result<String, String> {
    let _ = focus_simulator().await;
    let owned = text.to_string();
    tokio::task::spawn_blocking(move || cgevent::keyboard_type_unicode(&owned))
        .await
        .map_err(|e| e.to_string())??;
    Ok(format!("Typed {} char(s) into iOS Simulator", text.chars().count()))
}

pub async fn key_ios(key: &str) -> Result<String, String> {
    let _ = focus_simulator().await;
    let combo: Vec<String> = match key.trim().to_lowercase().as_str() {
        "home" => vec!["cmd".into(), "shift".into(), "h".into()],
        "rotate" | "rotate_left" => vec!["cmd".into(), "left".into()],
        "rotate_right" => vec!["cmd".into(), "right".into()],
        "shake" => vec!["ctrl".into(), "cmd".into(), "z".into()],
        "lock" => vec!["cmd".into(), "l".into()],
        "back" => vec!["esc".into()],
        other => vec![other.to_string()],
    };
    tokio::task::spawn_blocking(move || cgevent::keyboard_shortcut(&combo))
        .await
        .map_err(|e| e.to_string())??;
    Ok(format!("Sent iOS Simulator key `{key}`"))
}

async fn focus_simulator() -> Result<(), String> {
    let _ = Command::new("open").args(["-a", "Simulator"]).kill_on_drop(true).status().await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    Ok(())
}

async fn simulator_window_origin() -> Option<(i32, i32)> {
    let out = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "tell application \"System Events\" to tell process \"Simulator\" to get position of front window",
        ])
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.trim().split(',').filter_map(|s| s.trim().parse::<i32>().ok());
    Some((parts.next()?, parts.next()?))
}

async fn run_xcrun(args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let fut = Command::new("/usr/bin/xcrun")
        .args(args)
        .env("PATH", enriched_path())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), fut)
        .await
        .map_err(|_| format!("xcrun {} timed out", args.join(" ")))?
        .map_err(|e| format!("Failed running xcrun: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "xcrun {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}
