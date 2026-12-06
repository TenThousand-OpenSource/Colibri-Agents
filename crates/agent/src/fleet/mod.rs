mod chats;
mod execution;
mod routing;

use crate::chat::ChatSession;
use crate::checkpoints::CheckpointStore;
use crate::types::{AgentSession, AgentStatus, TimelineItem};
use colibri_ide_core::{LlmProvider, LogStore};
use colibri_ide_llm::ColibriClient;
use colibri_ide_memory::{MemoryHub, SqliteDb, load_json_opt, save_json_atomic};
use colibri_ide_runtime::audio::AudioEngine;
use colibri_ide_runtime::browser::TestingBrowser;
use colibri_ide_runtime::input::InputController;
use colibri_ide_runtime::mobile::MobileManager;
use colibri_ide_runtime::monitor::SystemMonitor;
use colibri_ide_runtime::process::BackgroundProcessManager;
use colibri_ide_runtime::screen::ScreenManager;
use colibri_ide_runtime::skills::Skill;
use colibri_ide_runtime::terminal::TerminalManager;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{Mutex as AsyncMutex, Semaphore, oneshot, watch};

pub(crate) type ApprovalMap = HashMap<String, (String, oneshot::Sender<bool>)>;
pub(crate) type QuestionWaiterMap = HashMap<String, (String, oneshot::Sender<String>)>;

#[derive(Clone)]
pub struct AgentFleet {
    pub(crate) chats: Arc<Mutex<Vec<ChatSession>>>,
    pub(crate) cancels: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
    /// tool_call_id -> (chat_id, approval_sender) so deleting a chat denies pending approvals cleanly.
    pub(crate) approvals: Arc<Mutex<ApprovalMap>>,
    /// question_id -> (chat_id, answer_sender) for blocking `ask_user` calls.
    pub(crate) question_waiters: Arc<Mutex<QuestionWaiterMap>>,
    /// agent_id -> queued user answers delivered mid-run to non-blocking `ask_user` agents.
    pub(crate) pending_answers: Arc<Mutex<HashMap<String, Vec<String>>>>,
    /// Per-workspace file-write locks so parallel chats in different workspaces never block each other.
    pub(crate) write_locks: Arc<Mutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>>,
    pub(crate) chat_counter: Arc<AtomicUsize>,
    pub(crate) kv_slots_capacity: Arc<AtomicUsize>,
    pub(crate) kv_slots_sem: Arc<Mutex<Arc<Semaphore>>>,
    pub(crate) auto_learn_owner: Arc<AtomicBool>,
    pub(crate) persistence_path: Arc<Mutex<Option<PathBuf>>>,
    pub(crate) client: ColibriClient,
    pub(crate) logs: LogStore,
    pub(crate) monitor: SystemMonitor,
    pub(crate) screen: ScreenManager,
    pub(crate) browser: TestingBrowser,
    pub(crate) terminal: TerminalManager,
    pub(crate) skills: Arc<Mutex<Vec<Skill>>>,
    pub(crate) memory: MemoryHub,
    pub(crate) audio: AudioEngine,
    pub(crate) input: InputController,
    pub(crate) mobile: MobileManager,
    pub(crate) processes: BackgroundProcessManager,
    pub(crate) checkpoints: CheckpointStore,
}

impl AgentFleet {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        initial_workspace: Option<PathBuf>,
        initial_model_id: impl Into<String>,
        client: ColibriClient,
        logs: LogStore,
        monitor: SystemMonitor,
        screen: ScreenManager,
        browser: TestingBrowser,
        terminal: TerminalManager,
        skills: Arc<Mutex<Vec<Skill>>>,
    ) -> Self {
        let initial_chat = ChatSession::new("Chat #1", initial_workspace, initial_model_id);
        let memory = MemoryHub::default_hub(logs.clone());
        let audio = AudioEngine::new(logs.clone());
        let input = InputController::new(logs.clone());
        let mobile = MobileManager::new(logs.clone());
        let processes = BackgroundProcessManager::new(logs.clone());
        Self {
            chats: Arc::new(Mutex::new(vec![initial_chat])),
            cancels: Arc::new(Mutex::new(HashMap::new())),
            approvals: Arc::new(Mutex::new(HashMap::new())),
            question_waiters: Arc::new(Mutex::new(HashMap::new())),
            pending_answers: Arc::new(Mutex::new(HashMap::new())),
            write_locks: Arc::new(Mutex::new(HashMap::new())),
            chat_counter: Arc::new(AtomicUsize::new(2)),
            kv_slots_capacity: Arc::new(AtomicUsize::new(1)),
            kv_slots_sem: Arc::new(Mutex::new(Arc::new(Semaphore::new(1)))),
            auto_learn_owner: Arc::new(AtomicBool::new(true)),
            persistence_path: Arc::new(Mutex::new(None)),
            client,
            logs,
            monitor,
            screen,
            browser,
            terminal,
            skills,
            memory,
            audio,
            input,
            mobile,
            processes,
            checkpoints: CheckpointStore::new(),
        }
    }

    pub fn memory(&self) -> &MemoryHub { &self.memory }
    pub fn audio(&self) -> &AudioEngine { &self.audio }
    pub fn input(&self) -> &InputController { &self.input }
    pub fn mobile(&self) -> &MobileManager { &self.mobile }
    pub fn processes(&self) -> &BackgroundProcessManager { &self.processes }
    pub fn checkpoints(&self) -> &CheckpointStore { &self.checkpoints }

    pub fn is_auto_learn_enabled(&self) -> bool {
        self.auto_learn_owner.load(Ordering::Relaxed)
    }

    pub fn set_auto_learn_enabled(&self, on: bool) {
        self.auto_learn_owner.store(on, Ordering::Relaxed);
        self.logs.info("memory", format!("Owner Auto-Learning Memory {}", if on { "ENABLED" } else { "PAUSED" }));
    }

    /// Enables durable disk persistence at `path` (native SQLite 3 WAL for `.db`/`.sqlite` files,
    /// or atomic JSON for `.json` paths) and restores previously saved chats if present.
    /// Automatically migrates legacy `chats_v1.json` into SQLite on first run.
    pub fn enable_persistence(&self, path: PathBuf) -> usize {
        *self.persistence_path.lock().unwrap() = Some(path.clone());
        let is_sqlite = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "db" | "sqlite" | "sqlite3"));

        let mut restored: Vec<ChatSession> = if is_sqlite {
            let loaded = SqliteDb::open(&path)
                .ok()
                .and_then(|db| db.load_all_chats().ok())
                .map(|rows| {
                    rows.into_iter()
                        .filter_map(|raw| serde_json::from_str::<ChatSession>(&raw).ok())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if loaded.is_empty()
                && let Some(dir) = path.parent()
                && let Some(legacy) = load_json_opt::<Vec<ChatSession>>(&dir.join("chats_v1.json"))
                && !legacy.is_empty()
            {
                self.logs.info("memory", format!("Migrating {} legacy chat(s) into SQLite {}", legacy.len(), path.display()));
                legacy
            } else {
                loaded
            }
        } else {
            load_json_opt::<Vec<ChatSession>>(&path).unwrap_or_default()
        };

        if restored.is_empty() {
            return 0;
        }
        // Normalize any active/streaming states left over from a prior crash/exit
        for c in &mut restored {
            for a in &mut c.agents {
                if a.status.is_active() {
                    a.status = AgentStatus::Idle;
                }
                for item in &mut a.timeline {
                    if let TimelineItem::Assistant { streaming, .. } = item {
                        *streaming = false;
                    }
                }
            }
        }
        let count = restored.len();
        self.chat_counter.store(count + 1, Ordering::SeqCst);
        *self.chats.lock().unwrap() = restored;
        self.logs.info("memory", format!("Restored {count} persisted chat(s) from {}", path.display()));
        if is_sqlite {
            self.save_persisted_chats();
        }
        count
    }

    pub fn save_persisted_chats(&self) {
        let Some(path) = self.persistence_path.lock().unwrap().clone() else {
            return;
        };
        let snap = self.snapshot_chats();
        let is_sqlite = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "db" | "sqlite" | "sqlite3"));

        if is_sqlite {
            let rows: Vec<(String, String, String, String, String)> = snap
                .iter()
                .filter_map(|c| {
                    let payload = serde_json::to_string(c).ok()?;
                    let ws = c
                        .workspace
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    Some((c.id.clone(), c.title.clone(), ws, c.model_id.clone(), payload))
                })
                .collect();
            match SqliteDb::open(&path).and_then(|db| db.replace_all_chats(&rows)) {
                Ok(()) => {}
                Err(e) => self.logs.warn("memory", format!("Failed saving chats to SQLite: {e}")),
            }
        } else if let Err(e) = save_json_atomic(&path, &snap) {
            self.logs.warn("memory", format!("Failed saving chats: {e}"));
        }
    }

    /// Syncs the client-side Colibri inference queue concurrency with the server's real `kv_slots`
    /// (only recreates the semaphore when the capacity actually changes).
    pub fn set_kv_slot_concurrency(&self, slots: usize) {
        let permits = slots.clamp(1, 16);
        let prev = self.kv_slots_capacity.swap(permits, Ordering::SeqCst);
        if prev != permits {
            *self.kv_slots_sem.lock().unwrap() = Arc::new(Semaphore::new(permits));
            self.logs.info("agent", format!("Synced Colibri inference queue concurrency to {permits} slot(s)"));
        }
    }

    pub(crate) fn kv_semaphore(&self) -> Arc<Semaphore> {
        self.kv_slots_sem.lock().unwrap().clone()
    }

    /// Returns `(in_use_slots, total_kv_slots)` for live top-bar telemetry.
    pub fn kv_slot_status(&self) -> (usize, usize) {
        let total = self.kv_slots_capacity.load(Ordering::Relaxed).max(1);
        let avail = self.kv_semaphore().available_permits().min(total);
        (total.saturating_sub(avail), total)
    }

    /// Computes the safe parallel agent cap for local LLM providers, strictly bound to
    /// `kv_slots` and live host RAM/swap pressure. Cloud providers return `None` (unrestricted).
    pub fn local_resource_cap(&self, provider: LlmProvider) -> Option<(usize, String)> {
        if !provider.is_local() {
            return None;
        }
        let kv_slots = self.kv_slots_capacity.load(Ordering::Relaxed).max(1);
        let sys = self.monitor.snapshot();
        let (ram_cap, ram_note) = if sys.ram_total_gb > 0.0 {
            let free_gb = (sys.ram_total_gb - sys.ram_used_gb).max(0.0);
            let used_pct = (sys.ram_used_gb / sys.ram_total_gb) * 100.0;
            if free_gb < 5.0 || used_pct >= 88.0 || (sys.swap_used_gb >= 4.0 && used_pct >= 78.0) {
                (
                    1usize,
                    format!(
                        "RAM {:.1}/{:.0} GB (swap {:.1} GB)",
                        sys.ram_used_gb, sys.ram_total_gb, sys.swap_used_gb
                    ),
                )
            } else if free_gb < 10.0 || used_pct >= 80.0 {
                (
                    2usize,
                    format!("RAM {:.1}/{:.0} GB", sys.ram_used_gb, sys.ram_total_gb),
                )
            } else {
                (8usize, String::new())
            }
        } else {
            (8usize, String::new())
        };
        let cap = kv_slots.min(ram_cap).max(1);
        let reason = if ram_cap < kv_slots && !ram_note.is_empty() {
            format!("max {cap} ({ram_note}, {kv_slots} kv_slots)")
        } else {
            format!("{cap} kv_slot{}", if cap == 1 { "" } else { "s" })
        };
        Some((cap, reason))
    }

    /// Clamps requested parallelism to `1..=8` and — for local LLM models — to `local_resource_cap`.
    pub fn effective_agent_cap(&self, provider: LlmProvider, requested: usize) -> usize {
        let req = requested.clamp(1, 8);
        match self.local_resource_cap(provider) {
            Some((cap, _)) => req.min(cap),
            None => req,
        }
    }

    pub(crate) fn workspace_write_lock(&self, workspace: &Path) -> Arc<AsyncMutex<()>> {
        let key = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
        self.write_locks
            .lock()
            .unwrap()
            .entry(key)
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    pub(crate) fn find_agent_mut_with<F, R>(&self, chat_id: &str, agent_id: &str, f: F) -> Option<R>
    where
        F: FnOnce(&mut AgentSession) -> R,
    {
        let mut chats = self.chats.lock().unwrap();
        let chat = chats.iter_mut().find(|c| c.id == chat_id)?;
        let agent = chat.agents.iter_mut().find(|a| a.id == agent_id)?;
        Some(f(agent))
    }

    pub(crate) fn cancel_chat_questions(&self, chat_id: &str) {
        let mut map = self.question_waiters.lock().unwrap();
        let keys: Vec<String> = map
            .iter()
            .filter(|(_, (cid, _))| cid == chat_id)
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            map.remove(&k);
        }
    }

    pub(crate) fn deny_chat_approvals(&self, chat_id: &str) {
        let mut map = self.approvals.lock().unwrap();
        let keys: Vec<String> = map
            .iter()
            .filter(|(_, (cid, _))| cid == chat_id)
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            if let Some((_, tx)) = map.remove(&k) {
                let _ = tx.send(false);
            }
        }
    }
}
