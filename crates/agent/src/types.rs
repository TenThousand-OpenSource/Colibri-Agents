use chrono::{DateTime, Local};
use colibri_ide_core::{LlmProvider, ThinkingMode, TokenUsage};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutionPolicy {
    Auto,
    Review,
    AskOnly,
}

impl ExecutionPolicy {
    pub fn label(&self) -> &'static str {
        match self {
            ExecutionPolicy::Auto => "Agent (Auto)",
            ExecutionPolicy::Review => "Agent (Review)",
            ExecutionPolicy::AskOnly => "Chat Only",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpawnStrategy {
    Single,
    AutoScale,
    FixedCount,
}

impl SpawnStrategy {
    pub fn label(&self) -> &'static str {
        match self {
            SpawnStrategy::Single => "Single Agent",
            SpawnStrategy::AutoScale => "Auto-Scale Swarm",
            SpawnStrategy::FixedCount => "Fixed Fleet",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentStatus {
    Idle,
    Queued,
    Planning,
    Thinking,
    Streaming,
    RunningTool,
    AwaitingApproval,
    Done,
    Error,
    Stopped,
}

impl AgentStatus {
    pub fn label(&self) -> &'static str {
        match self {
            AgentStatus::Idle => "Idle",
            AgentStatus::Queued => "Queued",
            AgentStatus::Planning => "Planning",
            AgentStatus::Thinking => "Thinking",
            AgentStatus::Streaming => "Writing",
            AgentStatus::RunningTool => "Running Tool",
            AgentStatus::AwaitingApproval => "Approval Needed",
            AgentStatus::Done => "Done",
            AgentStatus::Error => "Error",
            AgentStatus::Stopped => "Stopped",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self,
            AgentStatus::Queued
                | AgentStatus::Planning
                | AgentStatus::Thinking
                | AgentStatus::Streaming
                | AgentStatus::RunningTool
                | AgentStatus::AwaitingApproval
        )
    }

    /// True ONLY when this agent is actively executing right now (not waiting in a slot queue or paused for approval).
    pub fn is_executing(&self) -> bool {
        matches!(
            self,
            AgentStatus::Planning
                | AgentStatus::Thinking
                | AgentStatus::Streaming
                | AgentStatus::RunningTool
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolRunStatus {
    PendingApproval,
    Running,
    Done,
    Denied,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolExecutionCard {
    pub id: String,
    pub name: String,
    pub arguments: String,
    pub status: ToolRunStatus,
    pub output: String,
    pub diff: Option<String>,
    pub touched_file: Option<PathBuf>,
    pub collapsed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserQuestionCard {
    pub id: String,
    pub agent_id: String,
    pub question: String,
    pub recommendation: String,
    pub options: Vec<String>,
    pub allow_custom: bool,
    pub answered: Option<String>,
    pub timestamp: DateTime<Local>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TeamMessageKind {
    Proposal,
    Critique,
    Decision,
    Handoff,
    Question,
    Status,
}

impl TeamMessageKind {
    pub fn label(&self) -> &'static str {
        match self {
            TeamMessageKind::Proposal => "proposal",
            TeamMessageKind::Critique => "critique",
            TeamMessageKind::Decision => "decision",
            TeamMessageKind::Handoff => "handoff",
            TeamMessageKind::Question => "question",
            TeamMessageKind::Status => "status",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "proposal" | "plan" => Self::Proposal,
            "critique" | "review" | "feedback" => Self::Critique,
            "decision" | "agreed" => Self::Decision,
            "handoff" | "delegate" => Self::Handoff,
            "question" | "ask" => Self::Question,
            _ => Self::Status,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamBoardMessage {
    pub id: String,
    pub from_role: String,
    pub to_role: String,
    pub kind: TeamMessageKind,
    pub content: String,
    pub timestamp: DateTime<Local>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TimelineItem {
    User {
        text: String,
        screen_note: Option<String>,
        /// `Some(from_role)` when this is an internal delegated task from another agent (e.g. Orchestrator)
        /// rather than a message typed by the human user.
        #[serde(default)]
        delegated_by: Option<String>,
        timestamp: DateTime<Local>,
    },
    Assistant {
        thinking: String,
        thinking_collapsed: bool,
        thinking_secs: f32,
        content: String,
        tools: Vec<ToolExecutionCard>,
        usage: TokenUsage,
        model_id: String,
        thinking_mode: ThinkingMode,
        streaming: bool,
        /// 1-based step index within this agent's multi-step run (so step 1, step 2, ... are visually distinct).
        #[serde(default)]
        step_number: usize,
        /// Final wall-clock duration in seconds once this turn finishes/stops (live timer runs while `streaming`).
        #[serde(default)]
        duration_secs: Option<f32>,
        timestamp: DateTime<Local>,
    },
    Question(UserQuestionCard),
    TeamMessage(TeamBoardMessage),
    Notice {
        text: String,
        is_error: bool,
        timestamp: DateTime<Local>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DiffReviewMode {
    /// Agent applies and auto-accepts all file edits (fastest autonomous workflow).
    #[default]
    Auto,
    /// Small/safe edits auto-accept; large diffs (>=40 changed lines) or config/manifest files require human Keep/Undo.
    Partial,
    /// Every file edit waits for explicit human Keep or Undo File in the `± Diffs` panel.
    Manual,
}

impl DiffReviewMode {
    pub fn label(&self) -> &'static str {
        match self {
            DiffReviewMode::Auto => "Auto",
            DiffReviewMode::Partial => "Partial",
            DiffReviewMode::Manual => "Manual",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            DiffReviewMode::Auto => "Auto: agent accepts all edits automatically (Undo still available)",
            DiffReviewMode::Partial => "Partial: auto-accepts small edits (<40 lines); flags large diffs & configs for manual review",
            DiffReviewMode::Manual => "Manual: every file edit waits for your explicit ✓ Keep or ↩ Undo File",
        }
    }

    pub fn evaluate_status(&self, path: &std::path::Path, added: usize, removed: usize) -> DiffReviewStatus {
        match self {
            DiffReviewMode::Auto => DiffReviewStatus::AutoAccepted,
            DiffReviewMode::Manual => DiffReviewStatus::PendingReview,
            DiffReviewMode::Partial => {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                let is_sensitive_cfg = matches!(
                    name.as_str(),
                    "cargo.toml" | "package.json" | ".env" | "dockerfile" | "docker-compose.yml" | "hooks.json"
                ) || name.ends_with(".toml")
                    || name.ends_with(".lock")
                    || name.starts_with(".env");
                if is_sensitive_cfg || added.saturating_add(removed) >= 40 {
                    DiffReviewStatus::PendingReview
                } else {
                    DiffReviewStatus::AutoAccepted
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DiffReviewStatus {
    #[default]
    AutoAccepted,
    PendingReview,
    Accepted,
    Reverted,
}

impl DiffReviewStatus {
    pub fn label(&self) -> &'static str {
        match self {
            DiffReviewStatus::AutoAccepted => "Auto ✓",
            DiffReviewStatus::PendingReview => "Needs Review",
            DiffReviewStatus::Accepted => "Kept ✓",
            DiffReviewStatus::Reverted => "Reverted ↩",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptAttachment {
    pub path: PathBuf,
    pub name: String,
    pub is_image: bool,
    pub mime: String,
    pub data_base64: Option<String>,
    pub text_excerpt: Option<String>,
}

impl PromptAttachment {
    pub fn from_path(path: &std::path::Path) -> Result<Self, String> {
        use base64::Engine;
        let meta = std::fs::metadata(path)
            .map_err(|e| format!("Cannot stat {}: {e}", path.display()))?;
        if meta.len() > 8_000_000 {
            return Err(format!(
                "Attachment {} is too large ({:.1} MB, max 8 MB)",
                path.display(),
                meta.len() as f64 / 1_000_000.0
            ));
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("attachment")
            .to_string();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let image_mime = match ext.as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "webp" => Some("image/webp"),
            "gif" => Some("image/gif"),
            _ => None,
        };
        if let Some(mime) = image_mime {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("Failed reading image {}: {e}", path.display()))?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            Ok(Self {
                path: path.to_path_buf(),
                name,
                is_image: true,
                mime: mime.to_string(),
                data_base64: Some(b64),
                text_excerpt: None,
            })
        } else {
            let raw = std::fs::read_to_string(path)
                .map_err(|e| format!("Failed reading file {} as UTF-8 text: {e}", path.display()))?;
            let excerpt: String = raw.chars().take(12_000).collect();
            Ok(Self {
                path: path.to_path_buf(),
                name,
                is_image: false,
                mime: "text/plain".to_string(),
                data_base64: None,
                text_excerpt: Some(excerpt),
            })
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModifiedFileRecord {
    #[serde(default)]
    pub id: String,
    pub path: PathBuf,
    pub diff: String,
    pub agent_role: String,
    #[serde(default)]
    pub previous_content: Option<String>,
    #[serde(default)]
    pub review_status: DiffReviewStatus,
    #[serde(default)]
    pub added_lines: usize,
    #[serde(default)]
    pub removed_lines: usize,
    pub timestamp: DateTime<Local>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepStatus {
    Pending,
    InProgress,
    Done,
    Failed,
}

impl StepStatus {
    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "done" | "completed" | "complete" => Self::Done,
            "in_progress" | "running" | "active" => Self::InProgress,
            "failed" | "error" => Self::Failed,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentStep {
    pub title: String,
    pub status: StepStatus,
    #[serde(default)]
    pub started_at: Option<DateTime<Local>>,
    #[serde(default)]
    pub finished_at: Option<DateTime<Local>>,
}

impl AgentStep {
    pub fn new(title: impl Into<String>, status: StepStatus) -> Self {
        let now = Local::now();
        let started_at = matches!(status, StepStatus::InProgress | StepStatus::Done | StepStatus::Failed).then_some(now);
        let finished_at = matches!(status, StepStatus::Done | StepStatus::Failed).then_some(now);
        Self {
            title: title.into(),
            status,
            started_at,
            finished_at,
        }
    }
}

/// Transparent snapshot of the exact instruction, scoped skills, tools, and prompt
/// passed to a worker agent on its current turn — lets the user click any thinking/active
/// worker to verify it received ONLY its scoped task & role-relevant skills.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkerContextSnapshot {
    pub assigned_instruction: String,
    pub owned_files: Vec<String>,
    pub strict_skills: Vec<String>,
    pub pinned_skills: Vec<String>,
    pub on_demand_skills: Vec<String>,
    pub excluded_skills: Vec<String>,
    pub tool_names: Vec<String>,
    pub api_message_count: usize,
    pub est_prompt_tokens: usize,
    pub fast_casual_mode: bool,
    pub isolated_history: bool,
    pub system_prompt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSession {
    pub id: String,
    pub role: String,
    pub status: AgentStatus,
    pub model_override: Option<String>,
    pub thinking_mode: ThinkingMode,
    pub policy: ExecutionPolicy,
    pub timeline: Vec<TimelineItem>,
    pub api_messages: Vec<Value>,
    pub total_prompt_tokens: u64,
    pub total_completion_tokens: u64,
    /// Latest real total context tokens (`prompt_tokens + completion_tokens`) reported by the LLM server.
    #[serde(default)]
    pub last_turn_context_tokens: Option<u64>,
    pub last_tps: f64,
    pub step_count: usize,
    #[serde(default)]
    pub steps: Vec<AgentStep>,
    #[serde(default)]
    pub current_focus: String,
    #[serde(default)]
    pub run_started_at: Option<DateTime<Local>>,
    #[serde(default)]
    pub run_finished_at: Option<DateTime<Local>>,
    #[serde(default)]
    pub last_activity: String,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub spawned_in_turn: u64,
    #[serde(default)]
    pub owned_files: Vec<String>,
    /// Explicit skill names awarded to this specialist by the Orchestrator planner
    /// (`Some([])` = intentionally 0 skills; `None` = fall back to role-based filter).
    #[serde(default)]
    pub assigned_skills: Option<Vec<String>>,
    #[serde(default)]
    pub last_context: Option<WorkerContextSnapshot>,
    pub created_at: DateTime<Local>,
}

impl AgentSession {
    pub fn new(role: impl Into<String>, thinking_mode: ThinkingMode, policy: ExecutionPolicy) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            role: role.into(),
            status: AgentStatus::Idle,
            model_override: None,
            thinking_mode,
            policy,
            timeline: Vec::new(),
            api_messages: Vec::new(),
            total_prompt_tokens: 0,
            total_completion_tokens: 0,
            last_turn_context_tokens: None,
            last_tps: 0.0,
            step_count: 0,
            steps: Vec::new(),
            current_focus: String::new(),
            run_started_at: None,
            run_finished_at: None,
            last_activity: "Ready".to_string(),
            last_error: None,
            spawned_in_turn: 0,
            owned_files: Vec::new(),
            assigned_skills: None,
            last_context: None,
            created_at: Local::now(),
        }
    }

    /// True when the agent was interrupted (`Error` or `Stopped`) and still has conversation
    /// state that can be cleanly resumed from the exact step where it stopped.
    pub fn can_resume(&self) -> bool {
        matches!(self.status, AgentStatus::Error | AgentStatus::Stopped) && !self.api_messages.is_empty()
    }

    /// Recomputes `last_turn_context_tokens` immediately from `api_messages` whenever
    /// a user message, assistant reply, tool result, or compaction mutates the conversation.
    pub fn refresh_estimated_context_tokens(&mut self) {
        let est = crate::context::estimate_messages_tokens(&self.api_messages) as u64;
        self.last_turn_context_tokens = (est > 0).then_some(est);
        if let Some(ref mut ctx) = self.last_context {
            ctx.api_message_count = self.api_messages.len();
            ctx.est_prompt_tokens = est as usize;
        }
    }

    /// Live context tokens currently occupied by this agent, including any in-flight
    /// streaming content/reasoning so the UI context budget updates continuously.
    pub fn live_context_tokens(&self) -> Option<u64> {
        let streaming_delta: u64 = self
            .timeline
            .iter()
            .rev()
            .find_map(|it| match it {
                TimelineItem::Assistant {
                    streaming: true,
                    content,
                    thinking,
                    ..
                } => Some(((content.len() + thinking.len()) / 4) as u64),
                _ => None,
            })
            .unwrap_or(0);
        let base = self.last_turn_context_tokens.or_else(|| {
            let est = crate::context::estimate_messages_tokens(&self.api_messages) as u64;
            (est > 0).then_some(est)
        })?;
        let total = base.saturating_add(streaming_delta);
        (total > 0).then_some(total)
    }
}

#[derive(Debug, Clone)]
pub struct RunSettings {
    pub provider: LlmProvider,
    pub base_url: String,
    pub api_key: String,
    pub model_id: String,
    pub model_supports_vision: bool,
    pub workspace: PathBuf,
    pub temperature: f32,
    pub max_tokens: Option<u64>,
    pub attach_screen: bool,
    pub web_research: bool,
    pub max_auto_agents: usize,
    pub attachments: Vec<PromptAttachment>,
}
