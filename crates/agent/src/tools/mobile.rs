//! Agent tools for controlling iOS Simulators (`xcrun simctl`) and Android Emulators/Devices (`adb`).

use crate::tools::{ToolExecutor, ToolOutput, err_out, ok_out};
use colibri_ide_runtime::mobile::MobilePlatform;
use serde_json::Value;

impl ToolExecutor {
    pub(crate) async fn tool_mobile_list_devices(&self) -> ToolOutput {
        let devices = self.mobile.refresh_devices().await;
        if devices.is_empty() {
            return ok_out("No iOS Simulators or Android Emulators/Devices detected (check Xcode / Android SDK).");
        }
        let mut out = format!("Discovered {} mobile device(s)/simulator(s):\n", devices.len());
        for d in devices {
            out.push_str(&format!(
                "- [{} | {}] {} — id=`{}` ({})\n",
                d.platform.label(),
                d.state,
                d.name,
                d.id,
                d.runtime
            ));
        }
        ok_out(out)
    }

    pub(crate) async fn tool_mobile_boot(&self, args: &Value) -> ToolOutput {
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        let cold = args.get("cold_boot").and_then(Value::as_bool).unwrap_or(false);
        match self.mobile.boot(platform, device_id, cold).await {
            Ok(msg) => ok_out(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mobile_shutdown(&self, args: &Value) -> ToolOutput {
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        match self.mobile.shutdown(platform, device_id).await {
            Ok(msg) => ok_out(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mobile_install_and_launch(&self, args: &Value) -> ToolOutput {
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        let app_path = args
            .get("app_path")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|p| self.resolve_path(p));
        let bundle_id = args
            .get("bundle_id")
            .or_else(|| args.get("package"))
            .and_then(Value::as_str);
        match self
            .mobile
            .install_and_launch(platform, device_id, app_path.as_deref(), bundle_id)
            .await
        {
            Ok(msg) => ok_out(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mobile_screenshot(&self, args: &Value) -> ToolOutput {
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        match self.mobile.capture_screenshot(platform, device_id).await {
            Ok(shot) => ok_out(format!(
                "Captured mobile screenshot #{} from `{}` ({}x{}) saved to {}",
                shot.id,
                shot.device_id,
                shot.width,
                shot.height,
                shot.saved_path.display()
            )),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mobile_ui_tree(&self, args: &Value) -> ToolOutput {
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        match self.mobile.inspect_ui_tree(platform, device_id).await {
            Ok(nodes) if nodes.is_empty() => ok_out("Mobile UI tree returned 0 interactive elements."),
            Ok(nodes) => {
                let mut out = format!("Mobile UI Tree ({} element(s)):\n", nodes.len());
                for n in nodes {
                    let (cx, cy) = n.center();
                    let rid = if n.resource_id.is_empty() {
                        String::new()
                    } else {
                        format!(" id={}", n.resource_id)
                    };
                    out.push_str(&format!(
                        "[{}] {}{} \"{}\" center=({cx},{cy}) box=({},{},{}x{})\n",
                        n.index, n.role, rid, n.text, n.x, n.y, n.w, n.h
                    ));
                }
                ok_out(out)
            }
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mobile_tap(&self, args: &Value) -> ToolOutput {
        let Some(x) = args.get("x").and_then(Value::as_i64) else {
            return err_out("Missing integer `x`");
        };
        let Some(y) = args.get("y").and_then(Value::as_i64) else {
            return err_out("Missing integer `y`");
        };
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        match self.mobile.tap(platform, device_id, x as i32, y as i32).await {
            Ok(msg) => ok_out(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mobile_swipe(&self, args: &Value) -> ToolOutput {
        let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
            args.get("x1").and_then(Value::as_i64),
            args.get("y1").and_then(Value::as_i64),
            args.get("x2").and_then(Value::as_i64),
            args.get("y2").and_then(Value::as_i64),
        ) else {
            return err_out("Missing integer `x1`, `y1`, `x2`, `y2`");
        };
        let dur = args.get("duration_ms").and_then(Value::as_u64).unwrap_or(300) as u32;
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        match self
            .mobile
            .swipe(platform, device_id, x1 as i32, y1 as i32, x2 as i32, y2 as i32, dur)
            .await
        {
            Ok(msg) => ok_out(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mobile_type(&self, args: &Value) -> ToolOutput {
        let Some(text) = args.get("text").and_then(Value::as_str) else {
            return err_out("Missing required `text`");
        };
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        match self.mobile.type_text(platform, device_id, text).await {
            Ok(msg) => ok_out(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mobile_key(&self, args: &Value) -> ToolOutput {
        let Some(key) = args.get("key").and_then(Value::as_str) else {
            return err_out("Missing required `key` (home|back|enter|rotate|shake|recent)");
        };
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        match self.mobile.press_key(platform, device_id, key).await {
            Ok(msg) => ok_out(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mobile_open_deeplink(&self, args: &Value) -> ToolOutput {
        let Some(url) = args.get("url").and_then(Value::as_str) else {
            return err_out("Missing required `url`");
        };
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        match self.mobile.open_deeplink(platform, device_id, url).await {
            Ok(msg) => ok_out(msg),
            Err(e) => err_out(e),
        }
    }

    pub(crate) async fn tool_mobile_logs(&self, args: &Value) -> ToolOutput {
        let platform = parse_platform(args);
        let device_id = args.get("device_id").and_then(Value::as_str);
        let filter = args.get("filter").and_then(Value::as_str);
        let lines = args.get("lines").and_then(Value::as_u64).unwrap_or(80) as usize;
        match self.mobile.read_logs(platform, device_id, filter, lines).await {
            Ok(out) if out.is_empty() => ok_out("No matching mobile device logs found."),
            Ok(out) => ok_out(out.join("\n")),
            Err(e) => err_out(e),
        }
    }
}

fn parse_platform(args: &Value) -> Option<MobilePlatform> {
    args.get("platform")
        .and_then(Value::as_str)
        .and_then(MobilePlatform::from_str_loose)
}
