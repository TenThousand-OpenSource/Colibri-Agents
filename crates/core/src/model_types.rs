use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Thinking / reasoning effort levels supported across Colibri engines
/// (Qwen4, Qwen3.8, Qwen3.6, GLM-5.2/5.3, DeepSeek V4, Kimi K3, Muse).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThinkingMode {
    Off,
    Low,
    Medium,
    High,
    XHigh,
}

impl ThinkingMode {
    pub fn all() -> &'static [ThinkingMode] {
        &[
            ThinkingMode::Off,
            ThinkingMode::Low,
            ThinkingMode::Medium,
            ThinkingMode::High,
            ThinkingMode::XHigh,
        ]
    }

    pub fn label(&self) -> &'static str {
        match self {
            ThinkingMode::Off => "Off",
            ThinkingMode::Low => "Low",
            ThinkingMode::Medium => "Medium",
            ThinkingMode::High => "High",
            ThinkingMode::XHigh => "XHigh",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            ThinkingMode::Off => "No thinking block — fastest direct response",
            ThinkingMode::Low => "Brief focused reasoning before answering",
            ThinkingMode::Medium => "Balanced reasoning depth for coding tasks",
            ThinkingMode::High => "Deep multi-step reasoning and verification",
            ThinkingMode::XHigh => "Maximum reasoning effort for complex architecture",
        }
    }

    pub fn enable_thinking(&self) -> bool {
        !matches!(self, ThinkingMode::Off)
    }

    pub fn reasoning_effort(&self) -> &'static str {
        match self {
            ThinkingMode::Off => "none",
            ThinkingMode::Low => "low",
            ThinkingMode::Medium => "medium",
            ThinkingMode::High => "high",
            ThinkingMode::XHigh => "xhigh",
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "off" | "none" => Some(ThinkingMode::Off),
            "low" | "minimal" => Some(ThinkingMode::Low),
            "medium" | "med" => Some(ThinkingMode::Medium),
            "high" => Some(ThinkingMode::High),
            "xhigh" | "max" => Some(ThinkingMode::XHigh),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColibriModel {
    pub id: String,
    pub display_name: String,
    pub local_path: Option<PathBuf>,
    pub family: String,
    pub size_bytes: u64,
    pub context_length: Option<u64>,
    pub supports_vision: bool,
    pub supports_tools: bool,
    pub is_loaded: bool,
    pub is_gguf: bool,
}

impl ColibriModel {
    pub fn size_gb_string(&self) -> String {
        if self.size_bytes == 0 {
            return "—".to_string();
        }
        format!("{:.1} GB", self.size_bytes as f64 / 1_000_000_000.0)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ColibriHealth {
    pub online: bool,
    pub status: String,
    pub active_model: Option<String>,
    pub context_tokens: Option<u64>,
    pub live_prompt_tokens: Option<u64>,
    pub max_tokens: Option<u64>,
    pub kv_slots: usize,
    pub active_requests: usize,
    pub queued_requests: usize,
    pub context_compaction: bool,
    pub last_tps: Option<f64>,
    pub engine_rss_gb: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
    /// Optional provider-specific metadata (e.g., Gemini `extra_content.google.thought_signature`)
    /// that must be echoed back verbatim on multi-turn tool calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_content: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub tokens_per_sec: f64,
}

#[derive(Debug, Clone)]
pub struct ServerLaunchConfig {
    pub model_path: PathBuf,
    pub model_id: String,
    pub host: String,
    pub port: u16,
    pub kv_slots: usize,
    pub ctx_len: Option<u64>,
    pub gpu_mode: String,
}
