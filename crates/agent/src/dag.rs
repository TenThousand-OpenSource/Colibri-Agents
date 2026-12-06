//! Deterministic LangGraph/CrewAI-style Task DAG & Shared GraphState.
//!
//! Guarantees that multi-agent work executes in dependency order without duplicate effort:
//! - Overlapping `owned_files` or duplicate roles are automatically serialized via `depends_on`.
//! - Any cyclic edges emitted by an LLM planner are deterministically broken.
//! - Each completed node records its `output_summary` and `touched_files` into shared `GraphState`,
//!   which is injected into downstream nodes so they build on prior work instead of repeating it.

use crate::planner::PlannedAssignment;
use crate::roster::resolve_specialist;
use chrono::{DateTime, Local};
use colibri_ide_core::{ThinkingMode, truncate_str};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DagNodeStatus {
    Pending,
    Waiting,
    Running,
    Done,
    Failed,
    Skipped,
}

impl DagNodeStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Waiting => "Waiting",
            Self::Running => "Running",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Skipped => "Skipped",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Skipped)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DagNode {
    pub id: String,
    pub role: String,
    pub title: String,
    pub prompt: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub owned_files: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    pub thinking: ThinkingMode,
    pub status: DagNodeStatus,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub output_summary: String,
    #[serde(default)]
    pub touched_files: Vec<String>,
    #[serde(default)]
    pub started_at: Option<DateTime<Local>>,
    #[serde(default)]
    pub finished_at: Option<DateTime<Local>>,
}

/// Shared stateful DAG blackboard attached to `AgentWorkflowGraph`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskDag {
    pub goal: String,
    pub rationale: String,
    pub nodes: Vec<DagNode>,
    #[serde(default)]
    pub shared_artifacts: HashMap<String, String>,
}

impl TaskDag {
    /// Builds and deterministically validates a DAG from planner assignments:
    /// 1. Normalizes node IDs (`t1`, `t2`, ...) and strips invalid/self dependencies.
    /// 2. Serializes any two nodes with overlapping `owned_files` or matching specialist roles.
    /// 3. Applies natural discipline ordering (e.g. Brand -> UI/UX -> Frontend -> QA) when
    ///    otherwise unconstrained to prevent duplicate discovery/reading.
    /// 4. Breaks any cycles deterministically so execution can never deadlock.
    pub fn from_plan(
        goal: impl Into<String>,
        rationale: impl Into<String>,
        assignments: Vec<PlannedAssignment>,
    ) -> Self {
        let mut nodes: Vec<DagNode> = assignments
            .into_iter()
            .enumerate()
            .map(|(i, a)| {
                let id = if a.id.trim().is_empty() {
                    format!("t{}", i + 1)
                } else {
                    a.id.trim().to_lowercase()
                };
                let title = if a.title.trim().is_empty() {
                    truncate_str(a.prompt.lines().next().unwrap_or(&a.role).trim(), 48)
                } else {
                    a.title.trim().to_string()
                };
                DagNode {
                    id,
                    role: a.role,
                    title,
                    prompt: a.prompt,
                    depends_on: a
                        .depends_on
                        .into_iter()
                        .map(|d| d.trim().to_lowercase())
                        .filter(|d| !d.is_empty())
                        .collect(),
                    owned_files: a.owned_files,
                    skills: a.skills,
                    thinking: a.thinking,
                    status: DagNodeStatus::Pending,
                    agent_id: None,
                    output_summary: String::new(),
                    touched_files: Vec::new(),
                    started_at: None,
                    finished_at: None,
                }
            })
            .collect();

        // Ensure unique IDs
        let mut seen_ids = HashSet::new();
        for (i, n) in nodes.iter_mut().enumerate() {
            if !seen_ids.insert(n.id.clone()) {
                n.id = format!("t{}", i + 1);
                seen_ids.insert(n.id.clone());
            }
        }
        let valid_ids: HashSet<String> = nodes.iter().map(|n| n.id.clone()).collect();
        for n in &mut nodes {
            let self_id = n.id.clone();
            n.depends_on.retain(|d| *d != self_id && valid_ids.contains(d));
            dedup_preserve_order(&mut n.depends_on);
        }

        // Deterministic conflict-free serialization:
        // If two nodes share overlapping owned_files OR have the same specialist role,
        // serialize the later one behind the earlier one.
        let len = nodes.len();
        for i in 0..len {
            for j in (i + 1)..len {
                let id_i = nodes[i].id.clone();
                let id_j = nodes[j].id.clone();
                if has_edge(&nodes, &id_i, &id_j) || has_edge(&nodes, &id_j, &id_i) {
                    continue;
                }
                let same_role = canonical_role_key(&nodes[i].role) == canonical_role_key(&nodes[j].role);
                let file_overlap = files_overlap(&nodes[i].owned_files, &nodes[j].owned_files);
                if same_role || file_overlap {
                    nodes[j].depends_on.push(id_i);
                    continue;
                }
                // Natural discipline pipeline ordering when roles form an obvious producer -> consumer chain
                // (e.g. Brand & Visual Designer -> UI/UX Designer -> Frontend Engineer -> QA Engineer)
                let stage_i = discipline_stage(&nodes[i].role);
                let stage_j = discipline_stage(&nodes[j].role);
                if stage_i < stage_j && nodes[j].owned_files.is_empty() && nodes[i].owned_files.is_empty() {
                    nodes[j].depends_on.push(id_i);
                } else if stage_j < stage_i && nodes[i].owned_files.is_empty() && nodes[j].owned_files.is_empty() {
                    nodes[i].depends_on.push(id_j);
                }
            }
        }

        // Break any cycles deterministically using Kahn's algorithm
        break_cycles(&mut nodes);

        for n in &mut nodes {
            dedup_preserve_order(&mut n.depends_on);
            n.status = if n.depends_on.is_empty() {
                DagNodeStatus::Pending
            } else {
                DagNodeStatus::Waiting
            };
        }

        Self {
            goal: goal.into(),
            rationale: rationale.into(),
            nodes,
            shared_artifacts: HashMap::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        !self.nodes.is_empty() && self.nodes.iter().any(|n| !n.status.is_terminal())
    }

    pub fn is_finished(&self) -> bool {
        self.nodes.iter().all(|n| n.status.is_terminal())
    }

    pub fn running_count(&self) -> usize {
        self.nodes.iter().filter(|n| n.status == DagNodeStatus::Running).count()
    }

    /// Returns node IDs that are ready to start right now (all `depends_on` are `Done`).
    pub fn ready_node_ids(&self) -> Vec<String> {
        let done: HashSet<&str> = self
            .nodes
            .iter()
            .filter(|n| n.status == DagNodeStatus::Done)
            .map(|n| n.id.as_str())
            .collect();
        self.nodes
            .iter()
            .filter(|n| matches!(n.status, DagNodeStatus::Pending | DagNodeStatus::Waiting))
            .filter(|n| n.depends_on.iter().all(|d| done.contains(d.as_str())))
            .map(|n| n.id.clone())
            .collect()
    }

    pub fn node(&self, id: &str) -> Option<&DagNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: &str) -> Option<&mut DagNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    pub fn mark_running(&mut self, id: &str, agent_id: String) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) {
            n.status = DagNodeStatus::Running;
            n.agent_id = Some(agent_id);
            n.started_at = Some(Local::now());
            n.finished_at = None;
        }
    }

    pub fn mark_completed(&mut self, id: &str, summary: String, touched_files: Vec<String>) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) {
            n.status = DagNodeStatus::Done;
            n.output_summary = truncate_str(summary.trim(), 700);
            n.touched_files = touched_files;
            n.finished_at = Some(Local::now());
        }
        // Promote any downstream nodes whose dependencies are now satisfied
        let ready: HashSet<String> = self.ready_node_ids().into_iter().collect();
        for n in &mut self.nodes {
            if n.status == DagNodeStatus::Waiting && ready.contains(&n.id) {
                n.status = DagNodeStatus::Pending;
            }
        }
    }

    pub fn mark_failed(&mut self, id: &str, reason: String) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) {
            n.status = DagNodeStatus::Failed;
            n.output_summary = truncate_str(reason.trim(), 300);
            n.finished_at = Some(Local::now());
        }
        // Cascade `Skipped` to any downstream node that transitively depended on the failed node
        let mut failed_or_skipped: HashSet<String> = self
            .nodes
            .iter()
            .filter(|n| matches!(n.status, DagNodeStatus::Failed | DagNodeStatus::Skipped))
            .map(|n| n.id.clone())
            .collect();
        loop {
            let mut changed = false;
            for n in &mut self.nodes {
                if matches!(n.status, DagNodeStatus::Pending | DagNodeStatus::Waiting)
                    && n.depends_on.iter().any(|d| failed_or_skipped.contains(d))
                {
                    n.status = DagNodeStatus::Skipped;
                    n.output_summary = format!("Skipped because upstream dependency `{id}` failed.");
                    n.finished_at = Some(Local::now());
                    failed_or_skipped.insert(n.id.clone());
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Builds a compact (~150-300 token) shared `GraphState` handoff block for a starting node
    /// so it immediately sees upstream deliverables, running teammates, and downstream boundaries
    /// without duplicating any work.
    pub fn build_handoff_context(&self, node_id: &str) -> String {
        let Some(cur) = self.node(node_id) else {
            return String::new();
        };
        let dep_set: HashSet<&str> = cur.depends_on.iter().map(String::as_str).collect();
        let mut out = format!(
            "\n\n### WORKFLOW GRAPH STATE (Node `{}` · {})\n",
            cur.id, cur.role
        );

        let completed: Vec<&DagNode> = self
            .nodes
            .iter()
            .filter(|n| n.id != node_id && n.status == DagNodeStatus::Done)
            .collect();
        if !completed.is_empty() {
            out.push_str("**Already Completed (build on this — do NOT redo it):**\n");
            for n in completed {
                let is_direct_dep = dep_set.contains(n.id.as_str());
                let files = if n.touched_files.is_empty() {
                    String::new()
                } else {
                    format!(" [edited: {}]", n.touched_files.join(", "))
                };
                let summary_limit = if is_direct_dep { 480 } else { 180 };
                let sum = if n.output_summary.is_empty() {
                    "Completed.".to_string()
                } else {
                    truncate_str(&n.output_summary, summary_limit)
                };
                out.push_str(&format!("- `{}` ({}){files}: {sum}\n", n.id, n.role));
            }
        }

        let running: Vec<&DagNode> = self
            .nodes
            .iter()
            .filter(|n| n.id != node_id && n.status == DagNodeStatus::Running)
            .collect();
        if !running.is_empty() {
            out.push_str("**Currently Running in Parallel (do NOT touch their files):**\n");
            for n in running {
                let files = if n.owned_files.is_empty() {
                    String::new()
                } else {
                    format!(" [owned: {}]", n.owned_files.join(", "))
                };
                out.push_str(&format!("- `{}` ({}): {}{files}\n", n.id, n.role, n.title));
            }
        }

        let downstream: Vec<&DagNode> = self
            .nodes
            .iter()
            .filter(|n| n.id != node_id && matches!(n.status, DagNodeStatus::Pending | DagNodeStatus::Waiting))
            .collect();
        if !downstream.is_empty() {
            out.push_str("**Scheduled Next (leave these to downstream specialists):**\n");
            for n in downstream {
                out.push_str(&format!("- `{}` ({}): {}\n", n.id, n.role, n.title));
            }
        }

        out.push_str("Rule: Complete ONLY your node deliverable cleanly and summarize your changes/decisions at the end for downstream nodes.\n");
        out
    }
}

fn canonical_role_key(role: &str) -> String {
    resolve_specialist(role)
        .map(|p| p.role.to_lowercase())
        .unwrap_or_else(|| role.trim().to_lowercase())
}

fn has_edge(nodes: &[DagNode], from: &str, to: &str) -> bool {
    nodes
        .iter()
        .find(|n| n.id == to)
        .is_some_and(|n| n.depends_on.iter().any(|d| d == from))
}

fn dedup_preserve_order(v: &mut Vec<String>) {
    let mut seen = HashSet::new();
    v.retain(|x| seen.insert(x.clone()));
}

/// Checks whether two owned-file lists conflict (exact path match or parent/child directory prefix).
pub fn files_overlap(a: &[String], b: &[String]) -> bool {
    for fa in a {
        let na = fa.trim().trim_end_matches('/').to_lowercase();
        if na.is_empty() {
            continue;
        }
        for fb in b {
            let nb = fb.trim().trim_end_matches('/').to_lowercase();
            if nb.is_empty() {
                continue;
            }
            if na == nb
                || na.starts_with(&format!("{nb}/"))
                || nb.starts_with(&format!("{na}/"))
            {
                return true;
            }
        }
    }
    false
}

/// Canonical producer -> consumer discipline stage for automatic pipeline ordering.
fn discipline_stage(role: &str) -> u8 {
    let l = role.to_lowercase();
    if l.contains("product") || l.contains("project") || l.contains("marketing") {
        0
    } else if l.contains("brand") || l.contains("visual") || l.contains("architect") {
        1
    } else if l.contains("ui/ux") || l.contains("ux") || l.contains("designer") || l.contains("copywriter") {
        2
    } else if l.contains("frontend") || l.contains("backend") || l.contains("mobile") || l.contains("engineer") {
        3
    } else {
        4 // QA / DevOps / Verification
    }
}

/// Deterministically removes back-edges if the LLM produced a dependency cycle.
fn break_cycles(nodes: &mut [DagNode]) {
    let index_of: HashMap<String, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.clone(), i))
        .collect();
    // Keep only edges that respect topological progress; if a cycle exists, drop edges pointing
    // from a lower-index node to a higher-index node inside the cycle.
    loop {
        let mut in_deg = vec![0usize; nodes.len()];
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        for (idx, n) in nodes.iter().enumerate() {
            for dep in &n.depends_on {
                if let Some(&di) = index_of.get(dep) {
                    adj[di].push(idx);
                    in_deg[idx] += 1;
                }
            }
        }
        let mut queue: Vec<usize> = (0..nodes.len()).filter(|&i| in_deg[i] == 0).collect();
        let mut visited = 0usize;
        let mut head = 0usize;
        while head < queue.len() {
            let u = queue[head];
            head += 1;
            visited += 1;
            for &v in &adj[u] {
                in_deg[v] -= 1;
                if in_deg[v] == 0 {
                    queue.push(v);
                }
            }
        }
        if visited == nodes.len() {
            break;
        }
        // Break the cycle on the first still-blocked node by dropping its highest-index dependency
        if let Some(stuck) = (0..nodes.len()).find(|&i| in_deg[i] > 0) {
            if let Some(worst_pos) = nodes[stuck]
                .depends_on
                .iter()
                .enumerate()
                .max_by_key(|(_, d)| index_of.get(*d).copied().unwrap_or(0))
                .map(|(pos, _)| pos)
            {
                nodes[stuck].depends_on.remove(worst_pos);
            } else {
                break;
            }
        } else {
            break;
        }
    }
}
