pub mod anthropic;
pub mod claude_cli;
pub mod client;
pub mod protocol;
pub mod stream;
pub mod switcher;

pub use claude_cli::{
    ClaudeCliAuthStatus, check_claude_cli_auth, curated_claude_subscription_models,
    find_claude_cli_binary, run_claude_cli_login, run_claude_cli_logout,
};
pub use client::{ColibriClient, discover_local_models, openai_endpoint};
pub use stream::{CompletionResult, StreamEvent};
