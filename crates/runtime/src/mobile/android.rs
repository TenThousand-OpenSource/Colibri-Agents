//! Android Emulator & Device driver powered by `adb` and `emulator` (works fully in background!).

use crate::mobile::{MobileDevice, MobilePlatform, MobileScreenshot, MobileUiNode, decode_mobile_png};
use crate::terminal::runner::enriched_path;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::process::Command;

pub fn find_android_sdk_tool(name: &str) -> PathBuf {
    let sdk = std::env::var("ANDROID_HOME")
        .or_else(|_| std::env::var("ANDROID_SDK_ROOT"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            dirs::home_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("Library")
                .join("Android")
                .join("sdk")
        });
    for sub in ["platform-tools", "emulator", "cmdline-tools/latest/bin"] {
        let p = sdk.join(sub).join(name);
        if p.is_file() {
            return p;
        }
    }
    PathBuf::from(name)
}

/// Parses `adb devices -l` output into `MobileDevice` records.
pub fn parse_adb_devices_output(raw: &str) -> Vec<MobileDevice> {
    let mut out = Vec::new();
    for line in raw.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('*') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(serial) = parts.next() else { continue };
        let Some(status) = parts.next() else { continue };
        let mut model = serial.to_string();
        for tok in parts {
            if let Some(m) = tok.strip_prefix("model:") {
                model = m.replace('_', " ");
            }
        }
        let is_emu = serial.starts_with("emulator-");
        out.push(MobileDevice {
            id: serial.to_string(),
            name: model,
            platform: MobilePlatform::Android,
            runtime: if is_emu { "Android Emulator".into() } else { "Android Device".into() },
            state: if status == "device" { "Booted".into() } else { status.to_string() },
            is_emulator: is_emu,
        });
    }
    out
}

/// Parses `uiautomator dump` XML into structured `MobileUiNode` items with exact screen coordinates.
pub fn parse_uiautomator_xml(xml: &str) -> Vec<MobileUiNode> {
    static NODE_RE: OnceLock<Regex> = OnceLock::new();
    static BOUNDS_RE: OnceLock<Regex> = OnceLock::new();
    let node_re = NODE_RE.get_or_init(|| Regex::new(r"<node\b([^>]+?)/?>").unwrap());
    let bounds_re = BOUNDS_RE.get_or_init(|| Regex::new(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]").unwrap());

    let mut nodes = Vec::new();
    for caps in node_re.captures_iter(xml) {
        let attrs = &caps[1];
        let clickable = xml_attr(attrs, "clickable") == Some("true");
        let text = xml_attr(attrs, "text").unwrap_or("");
        let desc = xml_attr(attrs, "content-desc").unwrap_or("");
        let res_id = xml_attr(attrs, "resource-id").unwrap_or("");
        let class = xml_attr(attrs, "class").unwrap_or("View");
        if !clickable && text.is_empty() && desc.is_empty() && res_id.is_empty() {
            continue;
        }
        let Some(bounds_str) = xml_attr(attrs, "bounds") else { continue };
        let Some(bc) = bounds_re.captures(bounds_str) else { continue };
        let (Ok(x1), Ok(y1), Ok(x2), Ok(y2)) = (
            bc[1].parse::<i32>(),
            bc[2].parse::<i32>(),
            bc[3].parse::<i32>(),
            bc[4].parse::<i32>(),
        ) else {
            continue;
        };
        if x2 <= x1 || y2 <= y1 {
            continue;
        }
        let label = if !text.is_empty() { text } else { desc };
        let short_role = class.rsplit('.').next().unwrap_or(class);
        nodes.push(MobileUiNode {
            index: nodes.len() + 1,
            role: short_role.to_string(),
            text: label.to_string(),
            resource_id: res_id.rsplit('/').next().unwrap_or(res_id).to_string(),
            x: x1,
            y: y1,
            w: x2 - x1,
            h: y2 - y1,
        });
        if nodes.len() >= 100 {
            break;
        }
    }
    nodes
}

fn xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = attrs.find(&needle)? + needle.len();
    let rest = &attrs[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

pub async fn list_android_devices_and_avds() -> Result<Vec<MobileDevice>, String> {
    let mut devices = Vec::new();
    if let Ok(raw) = run_adb(&["devices", "-l"], 6).await {
        devices.extend(parse_adb_devices_output(&raw));
    }
    let emu_bin = find_android_sdk_tool("emulator");
    if let Ok(Ok(out)) = tokio::time::timeout(
        Duration::from_secs(5),
        Command::new(&emu_bin)
            .arg("-list-avds")
            .env("PATH", enriched_path())
            .kill_on_drop(true)
            .output(),
    )
    .await
        && out.status.success()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let avd = line.trim();
            if !avd.is_empty() {
                devices.push(MobileDevice {
                    id: format!("avd:{avd}"),
                    name: avd.replace('_', " "),
                    platform: MobilePlatform::Android,
                    runtime: "Android AVD".into(),
                    state: "Shutdown".into(),
                    is_emulator: true,
                });
            }
        }
    }
    Ok(devices)
}

pub async fn boot_android_avd(avd_name: &str, cold_boot: bool) -> Result<String, String> {
    let emu_bin = find_android_sdk_tool("emulator");
    let mut cmd = Command::new(&emu_bin);
    cmd.args(["-avd", avd_name, "-netdelay", "none", "-netspeed", "full"])
        .env("PATH", enriched_path())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if cold_boot {
        cmd.arg("-no-snapshot-load");
    }
    let _child = cmd
        .spawn()
        .map_err(|e| format!("Failed starting Android emulator `{avd_name}`: {e}"))?;
    Ok(format!("Launching Android AVD `{avd_name}` (cold_boot={cold_boot}). Wait ~10s and refresh devices."))
}

pub async fn shutdown_android(serial: &str) -> Result<String, String> {
    let _ = run_adb(&["-s", serial, "emu", "kill"], 10).await?;
    Ok(format!("Sent shutdown signal to Android emulator `{serial}`"))
}

pub async fn install_and_launch_android(
    serial: &str,
    apk_path: Option<&Path>,
    package_activity: Option<&str>,
) -> Result<String, String> {
    let mut notes = Vec::new();
    if let Some(apk) = apk_path {
        let out = run_adb(&["-s", serial, "install", "-r", &apk.display().to_string()], 45).await?;
        notes.push(format!("Installed {}: {}", apk.display(), out.trim()));
    }
    if let Some(pkg) = package_activity.filter(|s| !s.trim().is_empty()) {
        let out = if pkg.contains('/') {
            run_adb(&["-s", serial, "shell", "am", "start", "-n", pkg.trim()], 12).await?
        } else {
            run_adb(
                &["-s", serial, "shell", "monkey", "-p", pkg.trim(), "-c", "android.intent.category.LAUNCHER", "1"],
                12,
            )
            .await?
        };
        notes.push(format!("Launched `{pkg}` ({})", out.trim()));
    }
    if notes.is_empty() {
        return Err("Provide `app_path` (.apk) and/or `bundle_id` (Android package name)".into());
    }
    Ok(notes.join("; "))
}

pub async fn screenshot_android(serial: &str, shot_id: u64) -> Result<MobileScreenshot, String> {
    let adb = find_android_sdk_tool("adb");
    let fut = Command::new(&adb)
        .args(["-s", serial, "exec-out", "screencap", "-p"])
        .env("PATH", enriched_path())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(12), fut)
        .await
        .map_err(|_| "adb screencap timed out".to_string())?
        .map_err(|e| format!("adb screencap failed: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(format!(
            "adb screencap error: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let tmp = std::env::temp_dir().join(format!("colibri-android-shot-{shot_id}.png"));
    let _ = tokio::fs::write(&tmp, &out.stdout).await;
    decode_mobile_png(&out.stdout, shot_id, serial, tmp)
}

pub async fn ui_tree_android(serial: &str) -> Result<Vec<MobileUiNode>, String> {
    let raw = run_adb(&["-s", serial, "exec-out", "uiautomator", "dump", "/dev/tty"], 10).await?;
    Ok(parse_uiautomator_xml(&raw))
}

pub async fn tap_android(serial: &str, x: i32, y: i32) -> Result<String, String> {
    let (xs, ys) = (x.to_string(), y.to_string());
    let _ = run_adb(&["-s", serial, "shell", "input", "tap", &xs, &ys], 8).await?;
    Ok(format!("Tapped Android `{serial}` at ({x}, {y})"))
}

pub async fn swipe_android(
    serial: &str,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    duration_ms: u32,
) -> Result<String, String> {
    let (a, b, c, d, dur) = (
        x1.to_string(),
        y1.to_string(),
        x2.to_string(),
        y2.to_string(),
        duration_ms.clamp(50, 2000).to_string(),
    );
    let _ = run_adb(&["-s", serial, "shell", "input", "swipe", &a, &b, &c, &d, &dur], 8).await?;
    Ok(format!("Swiped Android `{serial}` ({x1},{y1}) -> ({x2},{y2})"))
}

pub async fn type_android(serial: &str, text: &str) -> Result<String, String> {
    let escaped = text.replace(' ', "%s");
    let _ = run_adb(&["-s", serial, "shell", "input", "text", &escaped], 8).await?;
    Ok(format!("Typed {} char(s) into Android `{serial}`", text.chars().count()))
}

pub async fn keyevent_android(serial: &str, key: &str) -> Result<String, String> {
    let lower = key.trim().to_lowercase();
    let code = match lower.as_str() {
        "home" => "KEYCODE_HOME",
        "back" => "KEYCODE_BACK",
        "enter" | "return" => "KEYCODE_ENTER",
        "recent" | "recents" | "overview" => "KEYCODE_APP_SWITCH",
        "delete" | "backspace" => "KEYCODE_DEL",
        "tab" => "KEYCODE_TAB",
        "volume_up" => "KEYCODE_VOLUME_UP",
        "volume_down" => "KEYCODE_VOLUME_DOWN",
        "power" | "lock" => "KEYCODE_POWER",
        other => other,
    };
    let _ = run_adb(&["-s", serial, "shell", "input", "keyevent", code], 8).await?;
    Ok(format!("Sent Android keyevent `{code}` to `{serial}`"))
}

pub async fn open_deeplink_android(serial: &str, url: &str) -> Result<String, String> {
    let _ = run_adb(
        &["-s", serial, "shell", "am", "start", "-a", "android.intent.action.VIEW", "-d", url],
        10,
    )
    .await?;
    Ok(format!("Opened Android deep link `{url}` on `{serial}`"))
}

pub async fn read_logs_android(serial: &str, filter: Option<&str>, lines: usize) -> Result<Vec<String>, String> {
    let n = lines.clamp(10, 300).to_string();
    let out = run_adb(&["-s", serial, "logcat", "-d", "-t", &n], 8).await?;
    let q = filter.unwrap_or("").trim().to_lowercase();
    Ok(out
        .lines()
        .filter(|l| q.is_empty() || l.to_lowercase().contains(&q))
        .map(str::to_string)
        .collect())
}

async fn run_adb(args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let adb = find_android_sdk_tool("adb");
    let fut = Command::new(&adb)
        .args(args)
        .env("PATH", enriched_path())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), fut)
        .await
        .map_err(|_| format!("adb {} timed out", args.join(" ")))?
        .map_err(|e| format!("Failed running adb: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "adb {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}
