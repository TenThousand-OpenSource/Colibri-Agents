pub mod anthropic;
pub mod client;
pub mod stream;
pub mod switcher;

pub use client::{ColibriClient, discover_local_models, openai_endpoint};
pub use stream::{CompletionResult, StreamEvent};
