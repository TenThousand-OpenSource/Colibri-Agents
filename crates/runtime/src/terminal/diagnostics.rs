use crate::terminal::runner::enriched_path;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListeningPort {
    pub port: u16,
    pub pid: u32,
    pub command: String,
    pub address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolchainCheck {
    pub name: String,
    pub path: String,
    pub version: String,
    pub available: bool,
}

pub async fn scan_listening_ports() -> Vec<ListeningPort> {
    let mut out = Vec::new();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        if let Ok(Ok(res)) = tokio::time::timeout(
            Duration::from_secs(3),
            Command::new("lsof")
                .args(["-nP", "-iTCP", "-sTCP:LISTEN"])
                .kill_on_drop(true)
                .stdin(Stdio::null())
                .output(),
        )
        .await
            && res.status.success()
        {
            for line in String::from_utf8_lossy(&res.stdout).lines().skip(1) {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() < 9 {
                    continue;
                }
                let pid = cols[1].parse::<u32>().unwrap_or(0);
                let addr = cols[8];
                if let Some((_, port_s)) = addr.rsplit_once(':')
                    && let Ok(port) = port_s.parse::<u16>()
                    && !out.iter().any(|p: &ListeningPort| p.port == port && p.pid == pid)
                {
                    out.push(ListeningPort {
                        port,
                        pid,
                        command: cols[0].to_string(),
                        address: addr.to_string(),
                    });
                }
            }
        }
    }
    out.sort_by_key(|p| p.port);
    out
}

pub async fn probe_toolchains() -> Vec<ToolchainCheck> {
    let tools = [
        ("git", "--version"),
        ("cargo", "--version"),
        ("rustc", "--version"),
        ("python3", "--version"),
        ("node", "--version"),
        ("cmake", "--version"),
        ("clang", "--version"),
        ("lldb", "--version"),
        ("docker", "--version"),
    ];
    let path_env = enriched_path();

    let futs = tools.into_iter().map(|(name, flag)| {
        let path_env = path_env.clone();
        async move {
            let found_path = find_in_path(name, &path_env);
            let (available, version) = if let Some(ref p) = found_path {
                probe_one(p, flag).await
            } else {
                (false, "not found".to_string())
            };
            ToolchainCheck {
                name: name.to_string(),
                path: found_path
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "—".to_string()),
                version,
                available,
            }
        }
    });

    futures_util::future::join_all(futs).await
}

async fn probe_one(bin: &Path, flag: &str) -> (bool, String) {
    let mut cmd = Command::new(bin);
    cmd.arg(flag)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return (true, "installed".to_string());
    };
    let stdout_pipe = child.stdout.take();
    match tokio::time::timeout(Duration::from_secs(2), child.wait()).await {
        Ok(Ok(st)) if st.success() => {
            let mut line = String::new();
            if let Some(out) = stdout_pipe {
                let mut r = BufReader::new(out);
                let _ = tokio::time::timeout(Duration::from_millis(200), r.read_line(&mut line)).await;
            }
            let v = line.trim().to_string();
            (true, if v.is_empty() { "installed".to_string() } else { v })
        }
        Ok(_) => (true, "installed".to_string()),
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            (true, "installed (slow)".to_string())
        }
    }
}

fn find_in_path(bin: &str, path_env: &str) -> Option<PathBuf> {
    path_env
        .split(':')
        .map(|dir| Path::new(dir).join(bin))
        .find(|cand| cand.is_file())
}
