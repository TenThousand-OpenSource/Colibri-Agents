use crate::graph::AgentWorkflowGraph;
use crate::roster::{Department, ORCHESTRATOR_ROLE};
use crate::types::{
    AgentSession, DiffReviewMode, ExecutionPolicy, ModifiedFileRecord, PromptAttachment,
    SpawnStrategy, TeamBoardMessage,
};
use chrono::{DateTime, Local};
use colibri_ide_core::ThinkingMode;
use colibri_ide_runtime::skills::{ChatSkillOverride, Skill, apply_chat_overrides};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastTurnMeta {
    pub turn_id: u64,
    pub lead_agent_id: String,
    pub strategy: SpawnStrategy,
    pub fixed_count: usize,
    pub thinking: ThinkingMode,
    pub policy: ExecutionPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueuedTask {
    pub id: String,
    pub prompt: String,
    pub agent_id: String,
    pub strategy: SpawnStrategy,
    pub fixed_count: usize,
    pub thinking: ThinkingMode,
    pub policy: ExecutionPolicy,
    #[serde(default)]
    pub attachments: Vec<PromptAttachment>,
    pub created_at: DateTime<Local>,
}

/// An isolated chat workspace containing its own agents, diffs, workflow state,
/// optional bound workspace, bound model, and optional per-chat skill overrides.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSession {
    pub id: String,
    pub title: String,
    pub auto_titled: bool,
    #[serde(default)]
    pub user_renamed: bool,
    pub workspace: Option<PathBuf>,
    pub model_id: String,
    pub created_at: DateTime<Local>,
    pub agents: Vec<AgentSession>,
    pub selected_agent_id: String,
    /// `None` = General Chat view (shows combined team activity & distributes new tasks across agents).
    /// `Some(agent_id)` = Focused on that specific agent (shows only its actions & directs prompts to it).
    #[serde(default)]
    pub focused_agent_id: Option<String>,
    pub modified_files: Vec<ModifiedFileRecord>,
    pub skill_overrides: HashMap<String, ChatSkillOverride>,
    #[serde(default)]
    pub workflow: AgentWorkflowGraph,
    #[serde(default)]
    pub worktree_branch: Option<String>,
    #[serde(default)]
    pub task_queue: Vec<QueuedTask>,
    #[serde(default)]
    pub last_turn: Option<LastTurnMeta>,
    /// Shared inter-agent discussion board (proposals, critiques, agreed decisions, handoffs).
    #[serde(default)]
    pub team_board: Vec<TeamBoardMessage>,
    /// File-change review policy (`Auto`, `Partial`, or `Manual`).
    #[serde(default)]
    pub diff_review_mode: DiffReviewMode,
    /// Per-department default thinking effort overrides (applied when recruiting specialists).
    #[serde(default)]
    pub department_thinking: HashMap<Department, ThinkingMode>,
}

impl ChatSession {
    pub fn new(title: impl Into<String>, workspace: Option<PathBuf>, model_id: impl Into<String>) -> Self {
        let coordinator = AgentSession::new(ORCHESTRATOR_ROLE, ThinkingMode::High, ExecutionPolicy::Auto);
        let selected_agent_id = coordinator.id.clone();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            title: title.into(),
            auto_titled: false,
            user_renamed: false,
            workspace,
            model_id: model_id.into(),
            created_at: Local::now(),
            agents: vec![coordinator],
            selected_agent_id,
            focused_agent_id: None,
            modified_files: Vec::new(),
            skill_overrides: HashMap::new(),
            workflow: AgentWorkflowGraph::default(),
            worktree_branch: None,
            task_queue: Vec::new(),
            last_turn: None,
            team_board: Vec::new(),
            diff_review_mode: DiffReviewMode::Auto,
            department_thinking: HashMap::new(),
        }
    }

    pub fn thinking_for_department(&self, dept: Department, fallback: ThinkingMode) -> ThinkingMode {
        self.department_thinking.get(&dept).copied().unwrap_or(fallback)
    }

    pub fn active_agent_count(&self) -> usize {
        self.agents.iter().filter(|a| a.status.is_active()).count()
    }

    /// Returns `(live_context_tokens, total_prompt_tokens, total_completion_tokens)` for
    /// either the focused specialist or (in General Chat) the active/heaviest context across the team.
    pub fn effective_context_usage(&self) -> (Option<u64>, u64, u64) {
        if let Some(focused) = self.focused_agent() {
            return (
                focused.live_context_tokens(),
                focused.total_prompt_tokens,
                focused.total_completion_tokens,
            );
        }
        let max_ctx = self
            .agents
            .iter()
            .filter_map(AgentSession::live_context_tokens)
            .max();
        let total_in: u64 = self.agents.iter().map(|a| a.total_prompt_tokens).sum();
        let total_out: u64 = self.agents.iter().map(|a| a.total_completion_tokens).sum();
        (max_ctx, total_in, total_out)
    }

    /// Number of activated specialist agents in this chat (starts at 0 on a brand-new chat).
    pub fn specialist_count(&self) -> usize {
        self.agents.len().saturating_sub(1)
    }

    /// Activated specialist agents (excluding the base chat host `agents[0]`).
    pub fn specialists(&self) -> &[AgentSession] {
        self.agents.get(1..).unwrap_or(&[])
    }

    pub fn has_messages(&self) -> bool {
        self.agents.iter().any(|a| !a.timeline.is_empty())
    }

    pub fn focused_agent(&self) -> Option<&AgentSession> {
        let fid = self.focused_agent_id.as_deref()?;
        self.agents.iter().find(|a| a.id == fid)
    }

    pub fn is_general_view(&self) -> bool {
        self.focused_agent_id.is_none()
    }

    pub fn selected_agent(&self) -> Option<&AgentSession> {
        if let Some(a) = self.focused_agent() {
            return Some(a);
        }
        self.agents
            .iter()
            .find(|a| a.id == self.selected_agent_id)
            .or_else(|| self.agents.first())
    }

    pub fn effective_skills(&self, global_skills: &[Skill]) -> Vec<Skill> {
        apply_chat_overrides(global_skills, &self.skill_overrides)
    }

    /// Sets a provisional title from the first prompt if not manually renamed.
    /// The async LLM title generator will subsequently refine it unless `user_renamed` is true.
    pub fn maybe_auto_title(&mut self, first_prompt: &str) {
        if self.auto_titled || self.user_renamed {
            return;
        }
        let cleaned = first_prompt
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        if cleaned.is_empty() {
            return;
        }
        let mut short: String = cleaned.chars().take(36).collect();
        if cleaned.chars().count() > 36 {
            short.push('…');
        }
        self.title = short;
        self.auto_titled = true;
    }

    pub fn workspace_label(&self) -> String {
        match &self.workspace {
            Some(ws) => ws
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("workspace")
                .to_string(),
            None => "No workspace".to_string(),
        }
    }

    pub fn workspace_or_fallback(&self) -> PathBuf {
        self.workspace
            .clone()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(std::env::temp_dir))
    }
}
