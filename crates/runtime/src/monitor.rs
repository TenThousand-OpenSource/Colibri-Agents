use colibri_ide_core::ColibriHealth;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use sysinfo::{Disks, ProcessesToUpdate, System};

const HISTORY_LEN: usize = 120;

#[derive(Debug, Clone)]
pub struct ProcessSummary {
    pub pid: u32,
    pub name: String,
    pub cpu_percent: f32,
    pub memory_mb: f64,
    pub is_colibri: bool,
}

#[derive(Debug, Clone)]
pub struct DiskSummary {
    pub name: String,
    pub mount_point: String,
    pub available_gb: f64,
    pub total_gb: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SystemSnapshot {
    pub cpu_usage: f32,
    pub cpu_cores: usize,
    pub per_core_usage: Vec<f32>,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub swap_used_gb: f64,
    pub swap_total_gb: f64,
    pub cpu_history: VecDeque<f32>,
    pub ram_history: VecDeque<f32>,
    pub tps_history: VecDeque<f32>,
    pub top_processes: Vec<ProcessSummary>,
    pub colibri_processes: Vec<ProcessSummary>,
    pub disks: Vec<DiskSummary>,
    pub health: ColibriHealth,
    pub active_tps: f64,
}

#[derive(Clone)]
pub struct SystemMonitor {
    state: Arc<Mutex<SystemSnapshot>>,
}

impl SystemMonitor {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(SystemSnapshot {
                cpu_history: VecDeque::with_capacity(HISTORY_LEN),
                ram_history: VecDeque::with_capacity(HISTORY_LEN),
                tps_history: VecDeque::with_capacity(HISTORY_LEN),
                ..Default::default()
            })),
        }
    }

    pub fn snapshot(&self) -> SystemSnapshot {
        self.state.lock().unwrap().clone()
    }

    pub fn record_live_tps(&self, tps: f64) {
        self.state.lock().unwrap().active_tps = tps;
    }

    pub fn update_health(&self, health: ColibriHealth) {
        let mut s = self.state.lock().unwrap();
        if let Some(tps) = health.last_tps
            && tps > 0.0
        {
            s.active_tps = tps;
        }
        s.health = health;
    }

    pub fn start_background_loop(&self, rt: &tokio::runtime::Handle) {
        let state = self.state.clone();
        rt.spawn(async move {
            let mut sys = System::new_all();
            let mut disks = Disks::new_with_refreshed_list();
            let mut tick = 0u64;

            loop {
                sys.refresh_cpu_usage();
                sys.refresh_memory();
                sys.refresh_processes(ProcessesToUpdate::All, true);
                if tick.is_multiple_of(10) {
                    disks.refresh(true);
                }
                tick = tick.wrapping_add(1);

                let cpu_usage = sys.global_cpu_usage();
                let per_core_usage: Vec<f32> = sys.cpus().iter().map(|c| c.cpu_usage()).collect();
                let ram_used_gb = sys.used_memory() as f64 / 1_073_741_824.0;
                let ram_total_gb = sys.total_memory() as f64 / 1_073_741_824.0;
                let ram_pct = if ram_total_gb > 0.0 {
                    (ram_used_gb / ram_total_gb * 100.0) as f32
                } else {
                    0.0
                };

                let mut procs: Vec<ProcessSummary> = sys
                    .processes()
                    .values()
                    .map(|p| {
                        let name = p.name().to_string_lossy().into_owned();
                        let cmd = p
                            .cmd()
                            .iter()
                            .map(|s| s.to_string_lossy())
                            .collect::<Vec<_>>()
                            .join(" ")
                            .to_lowercase();
                        let ln = name.to_lowercase();
                        let is_colibri = ln.contains("colibri")
                            || matches!(ln.as_str(), "glm" | "qwen36" | "qwen38")
                            || cmd.contains("openai_server.py")
                            || cmd.contains("c/coli");
                        ProcessSummary {
                            pid: p.pid().as_u32(),
                            name,
                            cpu_percent: p.cpu_usage(),
                            memory_mb: p.memory() as f64 / 1_048_576.0,
                            is_colibri,
                        }
                    })
                    .collect();

                let colibri_procs: Vec<ProcessSummary> =
                    procs.iter().filter(|p| p.is_colibri).cloned().collect();
                procs.sort_by(|a, b| {
                    b.cpu_percent
                        .total_cmp(&a.cpu_percent)
                        .then_with(|| b.memory_mb.total_cmp(&a.memory_mb))
                });
                procs.truncate(24);

                let disk_list: Vec<DiskSummary> = disks
                    .list()
                    .iter()
                    .filter(|d| d.total_space() > 1_000_000_000)
                    .map(|d| DiskSummary {
                        name: d.name().to_string_lossy().into_owned(),
                        mount_point: d.mount_point().to_string_lossy().into_owned(),
                        available_gb: d.available_space() as f64 / 1_073_741_824.0,
                        total_gb: d.total_space() as f64 / 1_073_741_824.0,
                    })
                    .collect();

                {
                    let mut snap = state.lock().unwrap();
                    snap.cpu_usage = cpu_usage;
                    snap.cpu_cores = per_core_usage.len();
                    snap.per_core_usage = per_core_usage;
                    snap.ram_used_gb = ram_used_gb;
                    snap.ram_total_gb = ram_total_gb;
                    snap.swap_used_gb = sys.used_swap() as f64 / 1_073_741_824.0;
                    snap.swap_total_gb = sys.total_swap() as f64 / 1_073_741_824.0;
                    snap.top_processes = procs;
                    snap.colibri_processes = colibri_procs;
                    snap.disks = disk_list;
                    push_capped(&mut snap.cpu_history, cpu_usage);
                    push_capped(&mut snap.ram_history, ram_pct);
                    let tps = snap.active_tps as f32;
                    push_capped(&mut snap.tps_history, tps);
                }
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        });
    }
}

fn push_capped(q: &mut VecDeque<f32>, val: f32) {
    if q.len() >= HISTORY_LEN {
        q.pop_front();
    }
    q.push_back(val);
}

impl Default for SystemMonitor {
    fn default() -> Self {
        Self::new()
    }
}
