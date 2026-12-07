//! Deterministic LangGraph/CrewAI-style DAG Executor.
//!
//! Runs validated `TaskDag` nodes strictly in dependency order, enforces `effective_agent_cap`
//! (`kv_slots` + RAM on local models, unrestricted on cloud), injects shared `GraphState` handoff
//! context into each starting node, and records `output_summary` + `touched_files` on completion.

use crate::dag::TaskDag;
use crate::fleet::AgentFleet;
use crate::graph::GraphStage;
use crate::planner::PlannedAssignment;
use crate::roster::{ORCHESTRATOR_ROLE, department_for_role};
use crate::types::{AgentStatus, ExecutionPolicy, RunSettings, TeamMessageKind, TimelineItem};
use chrono::Local;
use colibri_ide_core::ThinkingMode;
use std::collections::HashMap;
use tokio::sync::watch;
use tokio::task::JoinSet;

struct LaunchNode {
    id: String,
    role: String,
    prompt: String,
    owned_files: Vec<String>,
    skills: Vec<String>,
    thinking: ThinkingMode,
    handoff: String,
}

impl AgentFleet {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_task_dag(
        &self,
        rt: tokio::runtime::Handle,
        chat_id: String,
        lead_id: String,
        goal: String,
        rationale: String,
        planned: Vec<PlannedAssignment>,
        default_thinking: ThinkingMode,
        policy: ExecutionPolicy,
        settings: RunSettings,
        cancel_rx: watch::Receiver<bool>,
    ) {
        let dag = TaskDag::from_plan(goal, rationale.clone(), planned);
        let total_nodes = dag.nodes.len();
        if total_nodes == 0 {
            return;
        }

        let summary: Vec<String> = dag
            .nodes
            .iter()
            .map(|n| {
                let deps = if n.depends_on.is_empty() {
                    String::new()
                } else {
                    format!(" after {}", n.depends_on.join("+"))
                };
                if n.owned_files.is_empty() {
                    format!("{} {} ({}){deps}", n.id, n.role, n.thinking.label())
                } else {
                    format!("{} {} [{}]{deps}", n.id, n.role, n.owned_files.join(", "))
                }
            })
            .collect();

        // Store validated DAG inside the chat's workflow graph for live UI & GraphState handoffs
        {
            let mut chats = self.chats.lock().unwrap();
            if let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id) {
                chat.workflow.active_dag = Some(dag);
                chat.workflow
                    .transition(GraphStage::Implement, format!("Started Task DAG ({total_nodes} node(s))"));
            }
        }

        let plan_summary = if rationale.is_empty() {
            format!("Task DAG ({total_nodes}): {}", summary.join(" → "))
        } else {
            format!("{rationale} → {}", summary.join(" → "))
        };
        self.post_team_board_message(
            &chat_id,
            &lead_id,
            "all",
            TeamMessageKind::Decision,
            plan_summary,
        );
        self.find_agent_mut_with(&chat_id, &lead_id, |s| {
            s.status = AgentStatus::Done;
            s.current_focus.clear();
            s.last_activity = format!("Orchestrating DAG ({total_nodes} node(s))");
        });
        self.save_persisted_chats();

        let dept_overrides = self
            .get_chat(&chat_id)
            .map(|c| c.department_thinking)
            .unwrap_or_default();

        let mut in_flight: JoinSet<(String, String)> = JoinSet::new();
        let mut node_start_times: HashMap<String, chrono::DateTime<Local>> = HashMap::new();

        loop {
            if *cancel_rx.borrow() || self.get_chat(&chat_id).is_none() {
                in_flight.abort_all();
                return;
            }

            // Determine how many ready nodes we are allowed to launch concurrently right now
            let concurrency_cap = self.effective_agent_cap(settings.provider, settings.max_auto_agents);
            let running_now = in_flight.len();
            let slots_free = concurrency_cap.saturating_sub(running_now);

            let to_launch: Vec<LaunchNode> = {
                let mut chats = self.chats.lock().unwrap();
                let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id) else {
                    return;
                };
                let Some(ref dag) = chat.workflow.active_dag else {
                    return;
                };
                if dag.is_finished() || slots_free == 0 {
                    Vec::new()
                } else {
                    dag.ready_node_ids()
                        .into_iter()
                        .take(slots_free)
                        .filter_map(|nid| {
                            let node = dag.node(&nid)?;
                            let handoff = dag.build_handoff_context(&nid);
                            Some(LaunchNode {
                                id: nid,
                                role: node.role.clone(),
                                prompt: node.prompt.clone(),
                                owned_files: node.owned_files.clone(),
                                skills: node.skills.clone(),
                                thinking: node.thinking,
                                handoff,
                            })
                        })
                        .collect()
                }
            };

            for LaunchNode {
                id: nid,
                role,
                prompt,
                owned_files,
                skills,
                thinking: planned_thinking,
                handoff,
            } in to_launch
            {
                let eff_thinking = if default_thinking == ThinkingMode::Off {
                    ThinkingMode::Off
                } else {
                    let dept = department_for_role(&role);
                    dept_overrides.get(&dept).copied().unwrap_or(planned_thinking)
                };
                let target_id = if role.eq_ignore_ascii_case(ORCHESTRATOR_ROLE) {
                    self.set_agent_thinking(&chat_id, &lead_id, eff_thinking);
                    self.set_agent_policy(&chat_id, &lead_id, policy);
                    lead_id.clone()
                } else if let Some((wid, resolved_role, created)) = self.ensure_specialist_in_chat(
                    &chat_id,
                    Some(&lead_id),
                    &role,
                    eff_thinking,
                    policy,
                ) {
                    self.set_agent_thinking(&chat_id, &wid, eff_thinking);
                    self.set_agent_policy(&chat_id, &wid, policy);
                    self.find_agent_mut_with(&chat_id, &wid, |a| {
                        // When planner leaves `skills: []`, use `None` so role+task auto-matching
                        // attaches genuinely relevant skills that exist in the system (plus Strict rules).
                        a.assigned_skills = (!skills.is_empty()).then(|| skills.clone());
                    });
                    if !owned_files.is_empty() {
                        self.record_agent_owned_files(&chat_id, &wid, &owned_files);
                    }
                    if created {
                        self.logs.info("dag", format!("Recruited DAG specialist `{resolved_role}` for node `{nid}`"));
                    }
                    wid
                } else {
                    continue;
                };

                let mut task_prompt = prompt;
                if !owned_files.is_empty() {
                    task_prompt.push_str(&format!(
                        "\n\nOWNED FILES (edit ONLY these files to stay conflict-free with teammates): {}",
                        owned_files.join(", ")
                    ));
                }
                task_prompt.push_str(&handoff);

                let started_at = Local::now();
                node_start_times.insert(nid.clone(), started_at);
                {
                    let mut chats = self.chats.lock().unwrap();
                    if let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id)
                        && let Some(ref mut dag) = chat.workflow.active_dag
                    {
                        dag.mark_running(&nid, target_id.clone());
                    }
                }

                let fleet = self.clone();
                let rt_clone = rt.clone();
                let cid_clone = chat_id.clone();
                let wid_clone = target_id.clone();
                let nid_clone = nid.clone();
                let settings_clone = settings.clone();
                in_flight.spawn(async move {
                    fleet
                        .run_agent_loop(
                            rt_clone,
                            cid_clone,
                            wid_clone.clone(),
                            Some(task_prompt),
                            Some(ORCHESTRATOR_ROLE.to_string()),
                            settings_clone,
                        )
                        .await;
                    (nid_clone, wid_clone)
                });
            }

            if in_flight.is_empty() {
                break;
            }

            // Wait for any running DAG node to finish, then record its artifact into shared GraphState
            match in_flight.join_next().await {
                Some(Ok((finished_nid, worker_id))) => {
                    let started_at = node_start_times.remove(&finished_nid);
                    let mut chats = self.chats.lock().unwrap();
                    if let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id) {
                        let (status, summary) = chat
                            .agents
                            .iter()
                            .find(|a| a.id == worker_id)
                            .map(|a| {
                                let last_reply = a
                                    .timeline
                                    .iter()
                                    .rev()
                                    .find_map(|it| match it {
                                        TimelineItem::Assistant { content, .. } if !content.trim().is_empty() => {
                                            Some(content.clone())
                                        }
                                        _ => None,
                                    })
                                    .unwrap_or_else(|| a.last_activity.clone());
                                (a.status, last_reply)
                            })
                            .unwrap_or((AgentStatus::Done, String::new()));

                        let touched: Vec<String> = chat
                            .modified_files
                            .iter()
                            .filter(|m| started_at.is_none_or(|t0| m.timestamp >= t0))
                            .map(|m| {
                                m.path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("file")
                                    .to_string()
                            })
                            .collect();

                        if let Some(ref mut dag) = chat.workflow.active_dag {
                            if matches!(status, AgentStatus::Error | AgentStatus::Stopped) {
                                dag.mark_failed(&finished_nid, summary);
                            } else {
                                dag.mark_completed(&finished_nid, summary, touched);
                            }
                        }
                    }
                    drop(chats);
                    self.save_persisted_chats();
                }
                Some(Err(_)) => {}
                None => break,
            }
        }

        // Mark workflow complete once the entire DAG finishes
        {
            let mut chats = self.chats.lock().unwrap();
            if let Some(chat) = chats.iter_mut().find(|c| c.id == chat_id) {
                let done_cnt = chat
                    .workflow
                    .active_dag
                    .as_ref()
                    .map(|d| d.nodes.iter().filter(|n| n.status == crate::dag::DagNodeStatus::Done).count())
                    .unwrap_or(0);
                chat.workflow.transition(
                    GraphStage::Done,
                    format!("Completed Task DAG ({done_cnt}/{total_nodes} node(s))"),
                );
                if let Some(lead) = chat.agents.iter_mut().find(|a| a.id == lead_id) {
                    lead.last_activity = format!("Completed DAG ({done_cnt}/{total_nodes} node(s))");
                }
            }
        }
        self.save_persisted_chats();
    }
}
