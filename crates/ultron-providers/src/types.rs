//! Provider-independent request, tool call, streaming event and error types.

use serde_json::Value;
use thiserror::Error;
use ultron_core::chat::{Citation, MessageRole};
use ultron_core::models::ProviderId;

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("no connection to the provider: {0}")]
    Network(String),
    #[error("the provider answered {status}: {message}")]
    Api { status: u16, message: String },
    #[error("sign-in rejected: {0}")]
    Auth(String),
    #[error("limit reached: {0}")]
    RateLimit(String),
    #[error("unexpected answer from the provider: {0}")]
    Protocol(String),
    #[error("cancelled")]
    Cancelled,
}

impl ProviderError {
    /// The same request may succeed on another model or provider: a limit, an outage, a model
    /// this key may not use. A malformed request would fail everywhere the same way.
    pub fn worth_another_model(&self) -> bool {
        match self {
            Self::RateLimit(_) | Self::Network(_) | Self::Protocol(_) | Self::Auth(_) => true,
            Self::Api { status, .. } => *status >= 500 || matches!(status, 400 | 402 | 404 | 408),
            Self::Cancelled => false,
        }
    }
}

impl From<reqwest::Error> for ProviderError {
    fn from(err: reqwest::Error) -> Self {
        // `without_url`: an address can carry a query with user data; it has no place in a log.
        Self::Network(err.without_url().to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageAttachment {
    pub mime_type: String,
    pub base64_data: String,
}

/// A model's turn exactly as its provider sent it. Reasoning is returned encrypted or signed and
/// must be sent back untouched for the model to go on where it stopped.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeTurn {
    pub provider: ProviderId,
    pub model: String,
    pub items: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BrainMessage {
    pub role: MessageRole,
    pub text: String,
    pub images: Vec<ImageAttachment>,
    /// The calls an assistant message made.
    pub tool_calls: Vec<ToolCall>,
    pub native: Option<NativeTurn>,
    /// The call a tool message answers.
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    pub failed: bool,
}

impl BrainMessage {
    fn new(role: MessageRole, text: impl Into<String>) -> Self {
        Self {
            role,
            text: text.into(),
            images: Vec::new(),
            tool_calls: Vec::new(),
            native: None,
            tool_call_id: None,
            tool_name: None,
            failed: false,
        }
    }

    pub fn user(text: impl Into<String>, images: Vec<ImageAttachment>) -> Self {
        Self {
            images,
            ..Self::new(MessageRole::User, text)
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self::new(MessageRole::Assistant, text)
    }

    /// The assistant's half of a turn that goes on: what it said and which tools it asked for.
    pub fn from_turn(turn: &TurnOutput) -> Self {
        Self {
            tool_calls: turn.tool_calls.clone(),
            native: turn.native.clone(),
            ..Self::new(MessageRole::Assistant, turn.text.clone())
        }
    }

    pub fn tool_result(
        call: &ToolCall,
        text: impl Into<String>,
        image: Option<ImageAttachment>,
        failed: bool,
    ) -> Self {
        Self {
            images: image.into_iter().collect(),
            tool_call_id: Some(call.id.clone()),
            tool_name: Some(call.name.clone()),
            failed,
            ..Self::new(MessageRole::Tool, text)
        }
    }

    /// The untouched items of this turn, if `provider` can take them back.
    pub(crate) fn native_for(
        &self,
        provider: ProviderId,
        same_model_as: Option<&str>,
    ) -> Option<&[Value]> {
        self.native
            .as_ref()
            .filter(|n| n.provider == provider && !n.items.is_empty())
            .filter(|n| same_model_as.is_none_or(|model| model == n.model))
            .map(|n| n.items.as_slice())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolDecl {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

/// How hard the model should think. Each client maps it to what its models accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effort {
    Minimal,
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone)]
pub struct BrainRequest {
    pub model: String,
    pub system_instruction: String,
    pub messages: Vec<BrainMessage>,
    pub tools: Vec<ToolDecl>,
    /// The provider's own web search. Only used for requests without tools.
    pub enable_search: bool,
    pub effort: Option<Effort>,
    /// Gemini keeps the conversation on its side: the interaction to continue and how many of
    /// `messages` it already knows, so that old screenshots are not uploaded again every step.
    pub continues: Option<Continuation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Continuation {
    pub interaction_id: String,
    pub known_messages: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TurnUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// What reaches the screen while the model is still answering.
#[derive(Debug, Clone, PartialEq)]
pub enum ProviderEvent {
    Text(String),
    Thought(String),
    Citation(Citation),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StopReason {
    #[default]
    Finished,
    /// The provider interrupted a long turn and expects the same conversation again.
    Paused,
    Truncated,
    Refused,
}

/// A complete model turn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnOutput {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: TurnUsage,
    pub native: Option<NativeTurn>,
    pub interaction_id: Option<String>,
    pub stop: StopReason,
}

#[derive(Debug, Clone)]
pub struct KeyCheck {
    pub valid: bool,
    pub detail: Option<String>,
}

/// Arguments arrive as a JSON string built up from pieces. A model that calls a tool without
/// arguments sends an empty string.
pub(crate) fn parse_arguments(raw: &str) -> Result<Value, ProviderError> {
    if raw.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_str(raw).map_err(|e| ProviderError::Protocol(format!("tool arguments: {e}")))
}

/// A link that may be shown to the user.
pub(crate) fn citation(url: Option<&Value>, title: Option<&Value>) -> Option<Citation> {
    let url = url?.as_str()?;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let title = title
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(url);
    Some(Citation {
        title: title.to_owned(),
        url: url.to_owned(),
    })
}
