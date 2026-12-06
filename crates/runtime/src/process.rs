//! Persistent interactive background process manager (dev servers, watchers, REPLs)
//! with live log ring buffers, interactive stdin, process-group cleanup, and strict chat scoping.

use crate::terminal::runner::{enriched_path, terminate_child_tree};
use chrono::{DateTime, Local};
use colibri_ide_core::LogStore;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

const MAX_PROC_LOG_LINES: usize = 600;

#[derive(Debug, Clone)]
pub struct BackgroundProcessInfo {
    pub id: String,
    pub chat_id: Option<String>,
    pub command: String,
    pub cwd: PathBuf,
    pub running: bool,
    pub exit_code: Option<i32>,
    pub started_at: DateTime<Local>,
    pub line_count: usize,
}

struct ManagedProcess {
    info: BackgroundProcessInfo,
    logs: VecDeque<String>,
    stdin_tx: mpsc::UnboundedSender<String>,
    kill_tx: watch::Sender<bool>,
}

#[derive(Clone)]
pub struct BackgroundProcessManager {
    procs: Arc<Mutex<HashMap<String, ManagedProcess>>>,
    logs: LogStore,
}

impl BackgroundProcessManager {
    pub fn new(logs: LogStore) -> Self {
        Self {
            procs: Arc::new(Mutex::new(HashMap::new())),
            logs,
        }
    }

    /// Starts a long-lived background process (e.g., `npm run dev`, `cargo watch`, `python -m http.server`)
    /// tied to `chat_id` so deleting the chat automatically kills its entire process tree.
    pub fn start_process(
        &self,
        rt: &tokio::runtime::Handle,
        chat_id: Option<String>,
        command: String,
        cwd: PathBuf,
    ) -> Result<BackgroundProcessInfo, String> {
        let id = format!("proc-{}", &Uuid::new_v4().to_string()[..8]);
        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<String>();
        let (kill_tx, mut kill_rx) = watch::channel(false);

        let info = BackgroundProcessInfo {
            id: id.clone(),
            chat_id: chat_id.clone(),
            command: command.clone(),
            cwd: cwd.clone(),
            running: true,
            exit_code: None,
            started_at: Local::now(),
            line_count: 0,
        };

        self.procs.lock().unwrap().insert(
            id.clone(),
            ManagedProcess {
                info: info.clone(),
                logs: VecDeque::with_capacity(256),
                stdin_tx,
                kill_tx,
            },
        );
        self.logs.info("proc", format!("Started background {id}: `{command}`"));

        let procs_arc = self.procs.clone();
        let pid_clone = id.clone();
        let logs = self.logs.clone();
        rt.spawn(async move {
            let mut cmd = Command::new("/bin/zsh");
            cmd.arg("-f")
                .arg("-c")
                .arg(&command)
                .current_dir(&cwd)
                .env("PATH", enriched_path())
                .env("GIT_PAGER", "cat")
                .env("PAGER", "cat")
                .env("TERM", "xterm-256color")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            #[cfg(unix)]
            cmd.process_group(0);

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    push_proc_line(&procs_arc, &pid_clone, format!("[spawn error] {e}"));
                    mark_proc_exited(&procs_arc, &pid_clone, -1);
                    return;
                }
            };

            let mut child_stdin = child.stdin.take();
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();

            let p_out = procs_arc.clone();
            let id_out = pid_clone.clone();
            let out_task = tokio::spawn(async move {
                if let Some(s) = stdout {
                    let mut lines = BufReader::new(s).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        push_proc_line(&p_out, &id_out, line);
                    }
                }
            });

            let p_err = procs_arc.clone();
            let id_err = pid_clone.clone();
            let err_task = tokio::spawn(async move {
                if let Some(s) = stderr {
                    let mut lines = BufReader::new(s).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        push_proc_line(&p_err, &id_err, format!("[stderr] {line}"));
                    }
                }
            });

            let code = loop {
                tokio::select! {
                    status = child.wait() => {
                        break status.ok().and_then(|s| s.code()).unwrap_or(-1);
                    }
                    msg = stdin_rx.recv() => {
                        if let (Some(text), Some(stdin)) = (msg, child_stdin.as_mut()) {
                            let _ = stdin.write_all(text.as_bytes()).await;
                            let _ = stdin.flush().await;
                        }
                    }
                    _ = kill_rx.changed() => {
                        if *kill_rx.borrow() {
                            terminate_child_tree(&mut child).await;
                            break -130;
                        }
                    }
                }
            };

            let _ = out_task.await;
            let _ = err_task.await;
            mark_proc_exited(&procs_arc, &pid_clone, code);
            logs.info("proc", format!("Background {pid_clone} exited (code={code})"));
        });

        Ok(info)
    }

    pub fn send_input(&self, proc_id: &str, input: String) -> Result<(), String> {
        let guard = self.procs.lock().unwrap();
        let p = guard
            .get(proc_id)
            .ok_or_else(|| format!("Background process `{proc_id}` not found"))?;
        if !p.info.running {
            return Err(format!("Process `{proc_id}` has already exited"));
        }
        p.stdin_tx
            .send(input)
            .map_err(|_| format!("Process `{proc_id}` stdin closed"))
    }

    pub fn read_logs(&self, proc_id: &str, tail: usize) -> Result<(BackgroundProcessInfo, Vec<String>), String> {
        let guard = self.procs.lock().unwrap();
        let p = guard
            .get(proc_id)
            .ok_or_else(|| format!("Background process `{proc_id}` not found"))?;
        let n = tail.clamp(1, MAX_PROC_LOG_LINES);
        let skip = p.logs.len().saturating_sub(n);
        let lines: Vec<String> = p.logs.iter().skip(skip).cloned().collect();
        Ok((p.info.clone(), lines))
    }

    pub fn stop_process(&self, proc_id: &str) -> Result<String, String> {
        let guard = self.procs.lock().unwrap();
        let p = guard
            .get(proc_id)
            .ok_or_else(|| format!("Background process `{proc_id}` not found"))?;
        let _ = p.kill_tx.send(true);
        Ok(format!("Sent termination signal to `{proc_id}`"))
    }

    /// Stops every running background process owned by `chat_id`.
    pub fn stop_chat_processes(&self, chat_id: &str) -> usize {
        let guard = self.procs.lock().unwrap();
        let mut stopped = 0usize;
        for p in guard.values() {
            if p.info.chat_id.as_deref() == Some(chat_id) && p.info.running {
                let _ = p.kill_tx.send(true);
                stopped += 1;
            }
        }
        if stopped > 0 {
            self.logs.info("proc", format!("Terminated {stopped} background process(es) for chat {chat_id}"));
        }
        stopped
    }

    pub fn snapshot(&self) -> Vec<BackgroundProcessInfo> {
        let mut list: Vec<BackgroundProcessInfo> = self
            .procs
            .lock()
            .unwrap()
            .values()
            .map(|p| p.info.clone())
            .collect();
        list.sort_by_key(|a| std::cmp::Reverse(a.started_at));
        list
    }
}

fn push_proc_line(procs: &Arc<Mutex<HashMap<String, ManagedProcess>>>, id: &str, line: String) {
    if let Some(p) = procs.lock().unwrap().get_mut(id) {
        if p.logs.len() >= MAX_PROC_LOG_LINES {
            p.logs.pop_front();
        }
        p.logs.push_back(line);
        p.info.line_count += 1;
    }
}

fn mark_proc_exited(procs: &Arc<Mutex<HashMap<String, ManagedProcess>>>, id: &str, code: i32) {
    if let Some(p) = procs.lock().unwrap().get_mut(id) {
        p.info.running = false;
        p.info.exit_code = Some(code);
    }
}
