use crate::client::ColibriClient;
use colibri_ide_core::{LogStore, ServerLaunchConfig, find_coli_script, find_python3};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

impl ColibriClient {
    pub async fn launch_or_switch_model(&self, mut cfg: ServerLaunchConfig) -> Result<String, String> {
        let Some(python) = find_python3() else {
            return Err("Python 3.10+ not found (set COLI_PYTHON or install python3)".to_string());
        };
        let Some(coli) = find_coli_script() else {
            return Err(
                "Could not locate `c/coli` script (set COLIBRI_COLI or keep colibri in ~/apps/colibri)"
                    .to_string(),
            );
        };

        self.logs.info(
            "models",
            format!(
                "Switching Colibri server on {}:{} to {} ({})",
                cfg.host,
                cfg.port,
                cfg.model_id,
                cfg.model_path.display()
            ),
        );

        stop_gateway_cleanly(&python, &coli, cfg.port, &self.logs).await;

        match self.spawn_and_wait_colibri(&python, &coli, &cfg).await {
            Ok(id) => Ok(id),
            Err(first_err) if cfg.kv_slots > 1 => {
                // Many architectures (e.g. qwen38) currently support at most 1 KV slot;
                // automatically retry with `--kv-slots 1` instead of leaving the server offline!
                let lower = first_err.to_lowercase();
                let is_kv_cap = lower.contains("kv slot")
                    || lower.contains("max_kv_slots")
                    || lower.contains("supports at most");
                let retry_slots = if is_kv_cap {
                    parse_max_kv_slots(&first_err).unwrap_or(1)
                } else {
                    1
                };
                self.logs.warn(
                    "models",
                    format!(
                        "Initial launch with --kv-slots {} failed ({first_err}); retrying with --kv-slots {retry_slots}",
                        cfg.kv_slots
                    ),
                );
                cfg.kv_slots = retry_slots;
                self.spawn_and_wait_colibri(&python, &coli, &cfg).await
            }
            Err(err) => Err(err),
        }
    }

    async fn spawn_and_wait_colibri(
        &self,
        python: &Path,
        coli: &Path,
        cfg: &ServerLaunchConfig,
    ) -> Result<String, String> {
        let mut cmd = Command::new(python);
        cmd.arg(coli)
            .arg("serve")
            .arg("--model")
            .arg(&cfg.model_path)
            .arg("--model-id")
            .arg(&cfg.model_id)
            .arg("--host")
            .arg(&cfg.host)
            .arg("--port")
            .arg(cfg.port.to_string())
            .arg("--kv-slots")
            .arg(cfg.kv_slots.max(1).to_string());

        if let Some(ctx) = cfg.ctx_len
            && ctx > 0
        {
            cmd.arg("--ctx").arg(ctx.to_string());
        }
        if !cfg.gpu_mode.is_empty() && cfg.gpu_mode != "default" {
            cmd.arg("--gpu").arg(&cfg.gpu_mode);
        }
        if let Some(coli_dir) = coli.parent() {
            cmd.current_dir(coli_dir);
        }

        cmd.env("PYTHONUNBUFFERED", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn `coli serve`: {e}"))?;

        let recent_err: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

        if let Some(out) = child.stdout.take() {
            let logs = self.logs.clone();
            let err_buf = recent_err.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        logs.info("coli-serve", trimmed);
                        let mut b = err_buf.lock().unwrap();
                        if b.len() < 24 {
                            b.push(trimmed.to_string());
                        }
                    }
                }
            });
        }
        if let Some(err) = child.stderr.take() {
            let logs = self.logs.clone();
            let err_buf = recent_err.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        logs.warn("coli-serve", trimmed);
                        let mut b = err_buf.lock().unwrap();
                        if b.len() >= 24 {
                            b.remove(0);
                        }
                        b.push(trimmed.to_string());
                    }
                }
            });
        }

        let base_url = format!("http://{}:{}", cfg.host, cfg.port);
        let deadline = Instant::now() + Duration::from_secs(180);
        while Instant::now() < deadline {
            // Detect immediate crash (e.g. unsupported flags / KV slot limit / missing shard) instead of hanging 180s!
            if let Ok(Some(status)) = child.try_wait() {
                tokio::time::sleep(Duration::from_millis(120)).await;
                let tail = recent_err
                    .lock()
                    .unwrap()
                    .iter()
                    .rev()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join(" | ");
                let msg = if tail.is_empty() {
                    format!("`coli serve` exited early with {status}")
                } else {
                    format!("`coli serve` exited ({status}): {tail}")
                };
                return Err(msg);
            }

            tokio::time::sleep(Duration::from_millis(450)).await;
            let health = self.fetch_health(&base_url, "").await;
            if health.online {
                // Keep monitoring exit in the background once server is live
                let logs_watch = self.logs.clone();
                tokio::spawn(async move {
                    if let Ok(status) = child.wait().await {
                        logs_watch.warn("coli-serve", format!("coli serve exited with {status}"));
                    }
                });
                let live_id = health
                    .active_model
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| cfg.model_id.clone());
                self.logs.info(
                    "models",
                    format!("Model '{live_id}' is live and ready on {base_url}"),
                );
                return Ok(live_id);
            }
        }

        let _ = child.kill().await;
        Err(format!(
            "Timed out waiting for '{}' on {base_url} (check Logs tab for details)",
            cfg.model_id
        ))
    }
}

fn parse_max_kv_slots(msg: &str) -> Option<usize> {
    let idx = msg.to_lowercase().find("at most ")?;
    let rest = &msg[idx + "at most ".len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<usize>().ok().map(|n| n.max(1))
}

async fn stop_gateway_cleanly(python: &Path, coli: &Path, port: u16, logs: &LogStore) {
    // 1. First ask `coli stop --port <port>` to cleanly shut down both gateway AND child C engine
    let mut stop_cmd = Command::new(python);
    stop_cmd
        .arg(coli)
        .arg("stop")
        .arg("--port")
        .arg(port.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = coli.parent() {
        stop_cmd.current_dir(dir);
    }
    if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(12), stop_cmd.output()).await {
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !text.is_empty() && !text.contains("nothing running") {
            logs.info("models", format!("coli stop --port {port}: {}", text.lines().last().unwrap_or("")));
        }
    }

    // 2. Safety net: ensure nothing is still listening on the target port
    stop_gateway_on_port(port, logs).await;
}

async fn stop_gateway_on_port(port: u16, logs: &LogStore) {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        if let Ok(out) = Command::new("lsof")
            .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-t"])
            .output()
            .await
        {
            let text = String::from_utf8_lossy(&out.stdout);
            let pids: Vec<String> = text
                .split_whitespace()
                .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
                .map(str::to_string)
                .collect();
            if !pids.is_empty() {
                logs.info(
                    "models",
                    format!("Stopping remaining listener on port {port} (PIDs: {})", pids.join(", ")),
                );
                for pid in &pids {
                    let _ = Command::new("kill").args(["-TERM", pid]).status().await;
                }
                tokio::time::sleep(Duration::from_millis(1200)).await;
                for pid in &pids {
                    let _ = Command::new("kill").args(["-KILL", pid]).status().await;
                }
                tokio::time::sleep(Duration::from_millis(350)).await;
            }
        }
    }
}
