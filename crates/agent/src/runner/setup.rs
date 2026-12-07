//! Per-turn session initialization: screen capture, slash-skill expansion, memory recall,
//! scoped system prompt assembly, and transparent worker context snapshotting.

use super::stream_apply::build_user_api_message;
use crate::context::{discover_project_instructions, estimate_messages_tokens};
use crate::fleet::AgentFleet;
use crate::graph::GraphStage;
use crate::hooks::SecurityAndHooksConfig;
use crate::planner::{build_system_prompt_scoped, is_casual_or_simple_prompt};
use crate::roster::build_active_team_and_board_context;
use crate::types::{
    AgentStatus, ExecutionPolicy, RunSettings, TimelineItem, WorkerContextSnapshot,
};
use chrono::Local;
use colibri_ide_core::ThinkingMode;
use colibri_ide_memory::detect_explicit_preference_signal;
use colibri_ide_runtime::screen::ScreenFrame;
use colibri_ide_runtime::skills::{AgentSkillSelection, Skill, expand_slash_skill};
use serde_json::{Value, json};

pub(super) struct PreparedTurn {
    pub role: String,
    pub _initial_thinking: ThinkingMode,
    pub policy: ExecutionPolicy,
    pub model_id: String,
    pub plan_mode: bool,
    pub start_step: usize,
    pub has_on_demand_skills: bool,
    pub fast_casual_turn: bool,
    pub sec_hooks: SecurityAndHooksConfig,
    pub prompt_for_learning: Option<String>,
    pub skills_snap: Vec<Skill>,
    pub prompt_hint: String,
}

impl AgentFleet {
    pub(super) async fn prepare_agent_turn(
        &self,
        chat_id: &str,
        agent_id: &str,
        new_user_prompt: Option<String>,
        delegated_by: Option<String>,
        settings: &RunSettings,
    ) -> Option<PreparedTurn> {
        let attached_frame: Option<ScreenFrame> = if new_user_prompt.is_some() && settings.attach_screen {
            match self.screen.latest() {
                Some(f) => Some(f),
                None => self.screen.capture_once(None).await.ok(),
            }
        } else {
            None
        };

        let skills_snap = self.effective_skills_for_chat(chat_id);
        let (expanded_opt, activated_skill) = match &new_user_prompt {
            Some(p) => {
                let (exp, act) = expand_slash_skill(p, &skills_snap);
                if let Some(ref sk) = act {
                    self.logs.info("skills", format!("Activated Claude skill `/{sk}` in chat {chat_id}"));
                }
                (Some(exp), act)
            }
            None => (None, None),
        };

        let is_delegated = delegated_by.is_some();
        let prompt_hint = new_user_prompt.clone().unwrap_or_default();
        let candidate_fast_casual = !is_delegated
            && new_user_prompt
                .as_deref()
                .is_some_and(is_casual_or_simple_prompt)
            && settings.attachments.is_empty()
            && !settings.attach_screen
            && !settings.web_research;

        // Never strip tools from a recruited specialist or an agent already mid-project!
        let fast_casual_turn = candidate_fast_casual && {
            let chats_guard = self.chats.lock().unwrap();
            chats_guard
                .iter()
                .find(|c| c.id == chat_id)
                .is_some_and(|c| {
                    c.agents.len() <= 1
                        && c.agents
                            .iter()
                            .find(|a| a.id == agent_id)
                            .is_some_and(|a| {
                                crate::roster::is_coordinator_role(&a.role) && a.step_count == 0
                            })
                })
        };

        let sec_hooks = SecurityAndHooksConfig::load_for_workspace(&settings.workspace);
        let project_rules = if fast_casual_turn {
            String::new()
        } else {
            discover_project_instructions(&settings.workspace)
        };
        let memory_digest = if fast_casual_turn {
            String::new()
        } else {
            self.memory.build_prompt_memory_digest(&settings.workspace, 6)
        };
        let owner_profile_digest = if fast_casual_turn {
            String::new()
        } else {
            self.memory.build_owner_profile_digest(8)
        };
        let prompt_for_learning = (!fast_casual_turn && !is_delegated)
            .then(|| new_user_prompt.clone())
            .flatten();

        if !fast_casual_turn
            && !is_delegated
            && self.is_auto_learn_enabled()
            && let Some(ref raw_p) = new_user_prompt
            && let Some((kind, title, rule, tags)) = detect_explicit_preference_signal(raw_p)
        {
            let _ = self.memory.learn_owner_memory(kind, title, rule, tags);
        }

        let recalled_owner_ctx = if fast_casual_turn {
            String::new()
        } else {
            new_user_prompt
                .as_deref()
                .map(|p| self.memory.build_relevant_owner_recall(p, 4))
                .unwrap_or_default()
        };

        let mut chats = self.chats.lock().unwrap();
        let chat = chats.iter_mut().find(|c| c.id == chat_id)?;
        if !is_delegated && let Some(ref p) = new_user_prompt {
            chat.maybe_auto_title(p);
        }
        let plan_mode = chat.workflow.plan_mode;
        chat.workflow.transition(
            if plan_mode { GraphStage::Plan } else { GraphStage::Implement },
            if new_user_prompt.is_some() { "Started agent turn" } else { "Resumed interrupted agent" },
        );
        let team_and_board_ctx = build_active_team_and_board_context(&chat.agents, agent_id, &chat.team_board);
        let is_multi_agent_chat = chat.agents.len() > 1;
        let new_prompt_started = new_user_prompt.is_some();
        let s = chat.agents.iter_mut().find(|a| a.id == agent_id)?;
        s.last_error = None;

        if let (Some(raw_prompt), Some(expanded_prompt)) = (new_user_prompt, expanded_opt) {
            let mut note = attached_frame.as_ref().map(|f| {
                format!("Screen #{} ({}x{}, {})", f.id, f.width, f.height, f.active_app)
            });
            if !settings.attachments.is_empty() {
                let names: Vec<&str> = settings.attachments.iter().map(|a| a.name.as_str()).collect();
                let tag = format!("📎 {}", names.join(", "));
                note = Some(match note { Some(p) => format!("{tag} · {p}"), None => tag });
            }
            if let Some(ref sk) = activated_skill {
                let tag = format!("✨ Skill /{sk}");
                note = Some(match note { Some(p) => format!("{tag} · {p}"), None => tag });
            }
            s.timeline.push(TimelineItem::User {
                text: raw_prompt.clone(),
                screen_note: note,
                delegated_by,
                timestamp: Local::now(),
            });
            let (sys_prompt, skill_sel) = if fast_casual_turn {
                let excluded = skills_snap
                    .iter()
                    .filter(|sk| sk.enabled)
                    .map(|sk| sk.name.clone())
                    .collect();
                (
                    "You are a helpful, concise assistant. Reply directly in the user's language.".to_string(),
                    AgentSkillSelection {
                        excluded_names: excluded,
                        ..Default::default()
                    },
                )
            } else {
                let (mut p, sel) = build_system_prompt_scoped(
                    &s.role,
                    &settings.workspace,
                    s.policy,
                    &skills_snap,
                    &prompt_hint,
                    activated_skill.as_deref(),
                    s.assigned_skills.as_deref(),
                );
                if plan_mode {
                    p.push_str("\n\n### PLAN MODE ACTIVE (READ-ONLY)\nExplore the codebase with read-only tools and output a clear, actionable Markdown Implementation Plan. Do NOT edit files until the user approves the plan.");
                }
                if settings.web_research {
                    p.push_str("\n\n### WEB RESEARCH MODE ENABLED\nUse `web_search` to gather up-to-date facts, docs, examples, or references from the live web and `browser_navigate` to inspect key URLs. Cite concrete source URLs in your final answer.");
                }
                p.push_str(&project_rules);
                p.push_str(&owner_profile_digest);
                p.push_str(&memory_digest);
                (p, sel)
            };
            if s.api_messages.is_empty() {
                s.api_messages.push(json!({ "role": "system", "content": sys_prompt.clone() }));
            } else if s.api_messages[0].get("role").and_then(Value::as_str) == Some("system") {
                s.api_messages[0]["content"] = json!(sys_prompt.clone());
            }
            let final_user_text = format!("{expanded_prompt}{recalled_owner_ctx}{team_and_board_ctx}");
            s.api_messages.push(build_user_api_message(
                &final_user_text,
                attached_frame.as_ref(),
                &settings.attachments,
                settings.model_supports_vision,
            ));
            s.refresh_estimated_context_tokens();

            s.last_context = Some(WorkerContextSnapshot {
                assigned_instruction: raw_prompt,
                owned_files: s.owned_files.clone(),
                strict_skills: skill_sel.strict_names,
                pinned_skills: skill_sel.pinned_names,
                on_demand_skills: skill_sel.on_demand_names,
                excluded_skills: skill_sel.excluded_names,
                tool_names: Vec::new(),
                api_message_count: s.api_messages.len(),
                est_prompt_tokens: estimate_messages_tokens(&s.api_messages),
                fast_casual_mode: fast_casual_turn,
                isolated_history: is_multi_agent_chat,
                system_prompt: sys_prompt,
            });
        } else {
            if matches!(
                s.timeline.last(),
                Some(TimelineItem::Assistant { content, thinking, tools, .. })
                    if content.is_empty() && thinking.is_empty() && tools.is_empty()
            ) {
                s.timeline.pop();
            }
            let resume_step = s.step_count.max(1);
            s.timeline.push(TimelineItem::Notice {
                text: format!("▶ Resuming agent `{}` from step {resume_step}...", s.role),
                is_error: false,
                timestamp: Local::now(),
            });
            if s.api_messages.last().and_then(|m| m["role"].as_str()) == Some("assistant") {
                s.api_messages.push(json!({
                    "role": "user",
                    "content": "Continue from where you were interrupted and complete the remaining steps."
                }));
            }
        }

        s.status = AgentStatus::Queued;
        // Start the execution timer ONLY once the agent actually leaves the slot queue!
        if new_prompt_started {
            s.run_started_at = None;
        }
        s.run_finished_at = None;
        s.current_focus = "Waiting for Colibri inference slot".to_string();
        s.last_activity = "Queued for Colibri inference slot...".to_string();
        let model_id = s.model_override.clone().unwrap_or_else(|| settings.model_id.clone());
        let has_on_demand_skills = s
            .last_context
            .as_ref()
            .is_some_and(|c| !c.on_demand_skills.is_empty());

        Some(PreparedTurn {
            role: s.role.clone(),
            _initial_thinking: s.thinking_mode,
            policy: s.policy,
            model_id,
            plan_mode,
            start_step: s.step_count,
            has_on_demand_skills,
            fast_casual_turn,
            sec_hooks,
            prompt_for_learning,
            skills_snap,
            prompt_hint,
        })
    }
}
