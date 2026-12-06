//! macOS Accessibility UI Tree reader — returns interactive controls (buttons, inputs, menus)
//! with exact screen bounding boxes so agents click accurately without blind pixel guessing.

use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiElement {
    pub index: usize,
    pub role: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Inspects interactive UI elements of the target (or frontmost) macOS application window.
pub async fn inspect_frontmost_ui_tree(app_name: Option<&str>, max_elements: usize) -> Result<Vec<UiElement>, String> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app_name, max_elements);
        return Err("Accessibility UI tree inspection is supported on macOS".into());
    }

    #[cfg(target_os = "macos")]
    {
        let limit = max_elements.clamp(1, 120);
        let target_expr = match app_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(name) => format!("se.applicationProcesses.byName({})", serde_json::to_string(name).unwrap_or_else(|_| "\"Finder\"".into())),
            None => "se.applicationProcesses.whose({frontmost: true})[0]".to_string(),
        };
        let jxa = format!(
            r#"
const se = Application("System Events");
const proc = {target_expr};
const wins = proc.windows();
const out = [];
if (wins.length > 0) {{
  const elems = wins[0].entireContents();
  for (let i = 0; i < elems.length && out.length < {limit}; i++) {{
    try {{
      const el = elems[i];
      const role = String(el.role() || "");
      if (!/(Button|TextField|TextArea|CheckBox|RadioButton|PopUpButton|MenuItem|Tab|Link|StaticText)/.test(role)) continue;
      let name = "";
      try {{ name = String(el.name() || el.title() || el.description() || ""); }} catch (_) {{}}
      let pos = [0, 0], sz = [0, 0];
      try {{ pos = el.position(); sz = el.size(); }} catch (_) {{ continue; }}
      if (!pos || !sz || sz[0] <= 0 || sz[1] <= 0) continue;
      out.push({{ index: out.length + 1, role, name, x: Math.round(pos[0]), y: Math.round(pos[1]), w: Math.round(sz[0]), h: Math.round(sz[1]) }});
    }} catch (_) {{}}
  }}
}}
JSON.stringify(out);
"#
        );

        let fut = Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", &jxa])
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(Duration::from_secs(6), fut)
            .await
            .map_err(|_| "UI tree inspection timed out (grant Accessibility permission to terminal/IDE)".to_string())?
            .map_err(|e| format!("osascript failed: {e}"))?;

        if !output.status.success() {
            return Err(format!(
                "Accessibility query failed (check System Settings -> Privacy -> Accessibility): {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str::<Vec<UiElement>>(stdout.trim())
            .map_err(|e| format!("Failed parsing UI tree JSON: {e}"))
    }
}
