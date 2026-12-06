//! Native Rust LangGraph-style stateful workflow graph for structured agent execution:
//! `Plan -> Research -> Implement -> Verify -> Repair -> Done`
//! with conditional edges, cyclic repair limits, durable stage history, and Plan Mode interrupts.

use crate::dag::TaskDag;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphStage {
    Idle,
    Plan,
    AwaitingPlanApproval,
    Research,
    Implement,
    Verify,
    Repair,
    Done,
}

impl GraphStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Plan => "Plan",
            Self::AwaitingPlanApproval => "Awaiting Plan Approval",
            Self::Research => "Research",
            Self::Implement => "Implement",
            Self::Verify => "Verify",
            Self::Repair => "Repair",
            Self::Done => "Done",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphTransition {
    pub from: GraphStage,
    pub to: GraphStage,
    pub reason: String,
    pub timestamp: DateTime<Local>,
}

/// Shared stateful blackboard & workflow machine attached to a chat session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentWorkflowGraph {
    pub stage: GraphStage,
    pub plan_mode: bool,
    pub active_plan_md: String,
    pub repair_attempts: usize,
    pub max_repair_attempts: usize,
    pub history: Vec<GraphTransition>,
    /// Active deterministic LangGraph/CrewAI-style Task DAG & shared GraphState for this chat.
    #[serde(default)]
    pub active_dag: Option<TaskDag>,
}

impl Default for AgentWorkflowGraph {
    fn default() -> Self {
        Self {
            stage: GraphStage::Idle,
            plan_mode: false,
            active_plan_md: String::new(),
            repair_attempts: 0,
            max_repair_attempts: 3,
            history: Vec::new(),
            active_dag: None,
        }
    }
}

impl AgentWorkflowGraph {
    pub fn transition(&mut self, next: GraphStage, reason: impl Into<String>) {
        if self.stage == next {
            return;
        }
        self.history.push(GraphTransition {
            from: self.stage,
            to: next,
            reason: reason.into(),
            timestamp: Local::now(),
        });
        if self.history.len() > 64 {
            let excess = self.history.len() - 64;
            self.history.drain(..excess);
        }
        self.stage = next;
    }

    /// Evaluates the next stage based on tool/verification outcomes (LangGraph conditional edge).
    pub fn on_verification_result(&mut self, errors_found: usize) -> GraphStage {
        if errors_found == 0 {
            self.repair_attempts = 0;
            self.transition(GraphStage::Done, "Verification passed with 0 diagnostics");
        } else if self.repair_attempts < self.max_repair_attempts {
            self.repair_attempts += 1;
            self.transition(
                GraphStage::Repair,
                format!("Verification found {errors_found} issue(s); repair cycle #{}/{}", self.repair_attempts, self.max_repair_attempts),
            );
        } else {
            self.transition(
                GraphStage::Done,
                format!("Reached max repair cycles ({}) with {errors_found} remaining issue(s)", self.max_repair_attempts),
            );
        }
        self.stage
    }

    pub fn approve_plan(&mut self) {
        if self.stage == GraphStage::AwaitingPlanApproval {
            self.transition(GraphStage::Implement, "User approved implementation plan");
        }
    }
}
