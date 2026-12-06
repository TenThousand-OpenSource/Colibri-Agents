use crate::terminal::{TermLineKind, TerminalManager};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::watch;

#[derive(Debug, Clone)]
pub struct CommandExecutionResult {
    pub ok: bool,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
    pub timed_out: bool,
}

impl TerminalManager {
    /// Runs a shell command reliably via `zsh -f -c` (skipping blocking interactive `.zshrc`)
    /// with enriched PATH and non-interactive pager vars, streaming output live to `tab_id`.
    pub async fn execute_streaming(
        &self,
        tab_id: &str,
        command: &str,
        cwd: &Path,
        timeout_secs: u64,
    ) -> CommandExecutionResult {
        self.execute_streaming_for_chat(tab_id, None, command, cwd, timeout_secs)
            .await
    }

    /// Same as `execute_streaming`, additionally registering the process under `chat_id`
    /// so deleting or stopping that chat immediately kills this subprocess.
    pub async fn execute_streaming_for_chat(
        &self,
        tab_id: &str,
        chat_id: Option<&str>,
        command: &str,
        cwd: &Path,
        timeout_secs: u64,
    ) -> CommandExecutionResult {
        let started = Instant::now();
        let run_id = uuid::Uuid::new_v4().to_string();
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        self.cancels
            .lock()
            .unwrap()
            .insert(tab_id.to_string(), cancel_tx.clone());
        if let Some(cid) = chat_id {
            self.chat_cancels
                .lock()
                .unwrap()
                .entry(cid.to_string())
                .or_default()
                .push((run_id.clone(), cancel_tx));
        }

        if let Some(t) = self.tabs.lock().unwrap().iter_mut().find(|t| t.id == tab_id) {
            t.running = true;
        }
        self.push_line(
            tab_id,
            TermLineKind::Command,
            format!("[{}] $ {command}", cwd.display()),
        );
        self.logs.debug("terminal", format!("Exec in {}: {command}", cwd.display()));

        let mut cmd = build_safe_shell_command(command, cwd);
        cmd.kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("Failed to spawn shell: {e}");
                let ms = started.elapsed().as_millis() as u64;
                self.push_line(tab_id, TermLineKind::Stderr, &msg);
                self.mark_finished(tab_id, -1, ms);
                return CommandExecutionResult {
                    ok: false,
                    exit_code: -1,
                    stdout: String::new(),
                    stderr: msg,
                    duration_ms: ms,
                    timed_out: false,
                };
            }
        };

        let out_handle = spawn_pipe_reader(self.clone(), tab_id.to_string(), TermLineKind::Stdout, child.stdout.take());
        let err_handle = spawn_pipe_reader(self.clone(), tab_id.to_string(), TermLineKind::Stderr, child.stderr.take());

        let timeout_dur = Duration::from_secs(timeout_secs.clamp(3, 600));
        let mut timed_out = false;
        let mut cancelled = false;

        let exit_code = tokio::select! {
            res = child.wait() => res.ok().and_then(|s| s.code()).unwrap_or(-1),
            _ = tokio::time::sleep(timeout_dur) => {
                timed_out = true;
                terminate_child_tree(&mut child).await;
                -124
            }
            _ = cancel_rx.changed() => {
                cancelled = true;
                terminate_child_tree(&mut child).await;
                -130
            }
        };

        let stdout = tokio::time::timeout(Duration::from_secs(2), out_handle)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let stderr = tokio::time::timeout(Duration::from_secs(2), err_handle)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();

        let duration_ms = started.elapsed().as_millis() as u64;
        self.cancels.lock().unwrap().remove(tab_id);
        if let Some(cid) = chat_id {
            let mut map = self.chat_cancels.lock().unwrap();
            if let Some(vec) = map.get_mut(cid) {
                vec.retain(|(id, _)| id != &run_id);
                if vec.is_empty() {
                    map.remove(cid);
                }
            }
        }
        self.mark_finished(tab_id, exit_code, duration_ms);

        let meta = if timed_out {
            format!("⏱ timed out after {timeout_secs}s ({duration_ms}ms)")
        } else if cancelled {
            format!("⏹ cancelled by user ({duration_ms}ms)")
        } else {
            format!("exit {exit_code} · {duration_ms}ms")
        };
        self.push_line(tab_id, TermLineKind::Meta, meta);

        CommandExecutionResult {
            ok: exit_code == 0 && !timed_out && !cancelled,
            exit_code,
            stdout,
            stderr,
            duration_ms,
            timed_out,
        }
    }
}

pub(crate) async fn terminate_child_tree(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        let pgid = format!("-{pid}");
        let _ = Command::new("kill").args(["-TERM", &pgid]).status().await;
        if tokio::time::timeout(Duration::from_millis(250), child.wait())
            .await
            .is_ok()
        {
            return;
        }
        let _ = Command::new("kill").args(["-KILL", &pgid]).status().await;
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
}

fn spawn_pipe_reader<R>(
    mgr: TerminalManager,
    tab_id: String,
    kind: TermLineKind,
    pipe: Option<R>,
) -> tokio::task::JoinHandle<String>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut collected = String::new();
        if let Some(p) = pipe {
            let mut reader = BufReader::new(p).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                mgr.push_line(&tab_id, kind, line.clone());
                collected.push_str(&line);
                collected.push('\n');
            }
        }
        collected
    })
}

pub fn build_safe_shell_command(command: &str, cwd: &Path) -> Command {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", command]);
        c
    } else {
        let shell = if Path::new("/bin/zsh").is_file() { "/bin/zsh" } else { "/bin/sh" };
        let mut c = Command::new(shell);
        if shell.ends_with("zsh") {
            c.args(["-f", "-c", command]);
        } else {
            c.args(["-c", command]);
        }
        c
    };

    cmd.current_dir(cwd)
        .env("PATH", enriched_path())
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("TERM", "dumb")
        .env("NO_COLOR", "1")
        .env("NONINTERACTIVE", "1")
        .env("CI", "1");
    cmd
}

pub fn enriched_path() -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut add = |p: String| {
        if !p.is_empty() && !parts.contains(&p) {
            parts.push(p);
        }
    };

    if let Some(home) = dirs::home_dir() {
        add(home.join(".cargo").join("bin").display().to_string());
        add(home.join(".local").join("bin").display().to_string());
        // Android SDK tools (adb, emulator, sdkmanager)
        let android_sdk = std::env::var("ANDROID_HOME")
            .or_else(|_| std::env::var("ANDROID_SDK_ROOT"))
            .map(PathBuf::from)
            .unwrap_or_else(|_| home.join("Library").join("Android").join("sdk"));
        for sub in ["platform-tools", "emulator", "cmdline-tools/latest/bin", "tools/bin"] {
            let dir = android_sdk.join(sub);
            if dir.is_dir() {
                add(dir.display().to_string());
            }
        }
        if let Ok(rd) = std::fs::read_dir(home.join(".nvm").join("versions").join("node")) {
            let mut vers: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            vers.sort();
            if let Some(latest) = vers.last() {
                add(latest.join("bin").display().to_string());
            }
        }
    }

    for std_dir in [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ] {
        if Path::new(std_dir).is_dir() {
            add(std_dir.to_string());
        }
    }

    if let Ok(existing) = std::env::var("PATH") {
        for seg in existing.split(':') {
            add(seg.to_string());
        }
    }
    parts.join(":")
}
