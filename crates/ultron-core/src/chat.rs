//! Shared conversation, account status, tool activity, and usage types.

use serde::{Deserialize, Serialize};

use crate::models::ProviderId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    User,
    Assistant,
    System,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Citation {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolTrace {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub status: ToolTraceStatus,
    pub output_preview: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolTraceStatus {
    Running,
    WaitingConfirm,
    Done,
    Denied,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricTile {
    pub label: String,
    pub value: String,
    #[serde(default)]
    pub unit: Option<String>,
}

/// Native rich visual cards rendered directly inside the Ultron Panel (live FX/KPI tiles,
/// clickable news & web result cards).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResultCard {
    Metrics {
        title: String,
        #[serde(default)]
        subtitle: Option<String>,
        items: Vec<MetricTile>,
    },
    Article {
        title: String,
        url: String,
        source: String,
        #[serde(default)]
        snippet: Option<String>,
        #[serde(default)]
        published: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub role: MessageRole,
    pub text: String,
    #[serde(default)]
    pub citations: Vec<Citation>,
    #[serde(default)]
    pub tools: Vec<ToolTrace>,
    #[serde(default)]
    pub cards: Vec<ResultCard>,
    pub provider: Option<ProviderId>,
    pub model: Option<String>,
    /// Unix timestamp in milliseconds.
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationSummary {
    pub id: String,
    pub title: String,
    pub updated_ms: i64,
    pub message_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    /// Gemini Interactions API stateful cursor, if any.
    #[serde(default)]
    pub last_interaction_id: Option<String>,
    #[serde(default)]
    pub messages: Vec<ChatMessage>,
}

/// Safe public view of a connected account (never contains secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountStatus {
    pub provider: ProviderId,
    pub connected: bool,
    /// Human-readable hint (e.g. masked suffix `...abcd` or account email/label).
    pub label: Option<String>,
    /// Free-tier notice for Gemini keys.
    pub free_tier: bool,
    /// Optional warning or expiry notice.
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRecord {
    pub timestamp_ms: i64,
    pub provider: ProviderId,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub audio_in_tokens: u64,
    pub audio_out_tokens: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageSummary {
    pub today_usd: f64,
    pub month_usd: f64,
    pub daily_limit_usd: f64,
    pub today_requests: u64,
    pub today_input_tokens: u64,
    pub today_output_tokens: u64,
}

/// Safety tier for actions (model-external gate in Rust).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyTier {
    /// Read-only: screenshot, search, list windows.
    T0,
    /// Reversible: open app, create folder, volume change.
    T1,
    /// Side-effecting / harder to undo: move files, shell command, fill form.
    /// Escalates to confirmation if untrusted content was read in this turn.
    T2,
    /// Irreversible / sensitive: permanent delete, send email/message, payment, shutdown,
    /// registry write, elevation, password entry. Always requires physical confirmation.
    T3,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationRequest {
    pub id: String,
    pub tool_name: String,
    pub tier: SafetyTier,
    pub summary: String,
    pub details: String,
    pub tainted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub timestamp_ms: i64,
    pub tool_name: String,
    pub tier: SafetyTier,
    pub tainted: bool,
    pub decision: AuditDecision,
    pub summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditDecision {
    Allowed,
    ConfirmedByUser,
    DeniedByUser,
    BlockedByPolicy,
}
