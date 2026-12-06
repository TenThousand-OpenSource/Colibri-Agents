use crate::tools::{ToolExecutor, ToolOutput, err_out, ok_out};
use colibri_ide_core::truncate_str;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledApp {
    pub name: String,
    pub path: PathBuf,
    pub category: String,
}

impl ToolExecutor {
    pub(crate) async fn tool_list_installed_apps(&self, args: &Value) -> ToolOutput {
        let filter = args.get("filter").and_then(Value::as_str).unwrap_or("").to_lowercase();
        let lines: Vec<String> = discover_installed_apps()
            .into_iter()
            .filter(|a| filter.is_empty() || a.name.to_lowercase().contains(&filter))
            .take(120)
            .map(|a| format!("{} [{}] — {}", a.name, a.category, a.path.display()))
            .collect();
        ok_out(if lines.is_empty() {
            "No matching applications found.".to_string()
        } else {
            lines.join("\n")
        })
    }

    pub(crate) async fn tool_open_app(&self, args: &Value) -> ToolOutput {
        let Some(app) = args.get("app").and_then(Value::as_str) else {
            return err_out("Missing required parameter `app`");
        };
        let target = args.get("target").and_then(Value::as_str);
        match launch_application(app, target).await {
            Ok(msg) => ok_out(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_capture_screen(&self, args: &Value) -> ToolOutput {
        let display = args.get("display").and_then(Value::as_u64).map(|v| v as u32);
        match self.screen.capture_once(display).await {
            Ok(frame) => ToolOutput {
                ok: true,
                output: format!(
                    "Captured screen #{} ({}x{}), active app: '{}' (window: '{}'), saved to {}",
                    frame.id, frame.width, frame.height, frame.active_app, frame.active_window, frame.saved_path.display()
                ),
                diff: None,
                touched_file: Some(frame.saved_path),
                spawn_request: None,
            },
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_clipboard_read(&self) -> ToolOutput {
        let out = if cfg!(target_os = "macos") {
            Command::new("pbpaste").output().await
        } else {
            Command::new("xclip").args(["-o", "-selection", "clipboard"]).output().await
        };
        match out {
            Ok(o) if o.status.success() => ok_out(truncate_str(&String::from_utf8_lossy(&o.stdout), 16_000)),
            Ok(o) => err_out(format!("Clipboard read failed: {}", String::from_utf8_lossy(&o.stderr))),
            Err(e) => err_out(format!("Clipboard unavailable: {e}")),
        }
    }

    pub(crate) async fn tool_clipboard_write(&self, args: &Value) -> ToolOutput {
        let Some(text) = args.get("text").and_then(Value::as_str) else {
            return err_out("Missing required parameter `text`");
        };
        #[cfg(target_os = "macos")]
        {
            use tokio::io::AsyncWriteExt;
            let mut child = match Command::new("pbcopy").stdin(Stdio::piped()).spawn() {
                Ok(c) => c,
                Err(e) => return err_out(format!("pbcopy failed: {e}")),
            };
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes()).await;
            }
            let _ = child.wait().await;
            ok_out(format!("Copied {} characters to clipboard", text.len()))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = text;
            err_out("clipboard_write implemented for macOS pbcopy")
        }
    }

    pub(crate) async fn tool_apple_script(&self, args: &Value) -> ToolOutput {
        let Some(script) = args.get("script").and_then(Value::as_str) else {
            return err_out("Missing required parameter `script`");
        };
        #[cfg(target_os = "macos")]
        {
            match Command::new("osascript").args(["-e", script]).output().await {
                Ok(o) => {
                    let stdout = String::from_utf8_lossy(&o.stdout);
                    let stderr = String::from_utf8_lossy(&o.stderr);
                    ToolOutput {
                        ok: o.status.success(),
                        output: format!("{stdout}{}", if stderr.is_empty() { String::new() } else { format!("\nstderr: {stderr}") }),
                        diff: None,
                        touched_file: None,
                        spawn_request: None,
                    }
                }
                Err(e) => err_out(format!("osascript error: {e}")),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = script;
            err_out("apple_script is macOS-only")
        }
    }
}

pub fn discover_installed_apps() -> Vec<InstalledApp> {
    let mut apps = Vec::new();
    #[cfg(target_os = "macos")]
    {
        let mut dirs_to_scan = vec![
            (PathBuf::from("/Applications"), "Applications"),
            (PathBuf::from("/System/Applications"), "System"),
            (PathBuf::from("/System/Applications/Utilities"), "Utilities"),
        ];
        if let Some(home) = dirs::home_dir() {
            dirs_to_scan.push((home.join("Applications"), "User"));
        }
        for (dir, cat) in dirs_to_scan {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("app")
                    && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                {
                    apps.push(InstalledApp { name: stem.to_string(), path: p, category: cat.to_string() });
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(rd) = std::fs::read_dir("/usr/share/applications") {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("desktop")
                    && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                {
                    apps.push(InstalledApp { name: stem.to_string(), path: p, category: "Desktop".to_string() });
                }
            }
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    apps
}

pub async fn launch_application(app: &str, target: Option<&str>) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        if Path::new(app).exists() { cmd.arg(app); } else { cmd.args(["-a", app]); }
        if let Some(t) = target && !t.trim().is_empty() { cmd.arg(t); }
        let out = cmd.output().await.map_err(|e| format!("Failed to launch `{app}`: {e}"))?;
        if out.status.success() {
            Ok(match target {
                Some(t) => format!("Opened `{app}` with `{t}`"),
                None => format!("Launched / focused `{app}`"),
            })
        } else {
            Err(format!("Failed to open `{app}`: {}", String::from_utf8_lossy(&out.stderr).trim()))
        }
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(target.unwrap_or(app)).spawn().map_err(|e| e.to_string())?;
        Ok(format!("Launched `{app}`"))
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "", app]);
        if let Some(t) = target { cmd.arg(t); }
        cmd.spawn().map_err(|e| e.to_string())?;
        Ok(format!("Launched `{app}`"))
    }
}
