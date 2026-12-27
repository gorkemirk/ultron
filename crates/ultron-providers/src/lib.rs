//! Clients for the models that think for Ultron: Gemini, OpenAI (key or ChatGPT plan), Claude.
//!
//! They run only here in Rust, so keys and tokens never reach a WebView.

mod anthropic;
pub mod chatgpt_oauth;
mod gemini;
mod http;
mod openai;
mod sse;
mod types;

pub use anthropic::AnthropicClient;
pub use gemini::GeminiClient;
pub use openai::{OpenAiAccess, OpenAiClient};
pub use tokio_util::sync::CancellationToken;
pub use types::{
    BrainMessage, BrainRequest, Continuation, Effort, ImageAttachment, KeyCheck, NativeTurn,
    ProviderError, ProviderEvent, StopReason, ToolCall, ToolDecl, TurnOutput, TurnUsage,
};
