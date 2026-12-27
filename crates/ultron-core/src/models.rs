//! Embedded model catalog and pricing (verified 2026-12-26 against `docs/research/`).
//!
//! Model IDs and prices move quickly, so the compiled-in JSON can be overridden by placing an
//! updated `models.json` in `%LOCALAPPDATA%\Ultron\models.json`.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Provider identifiers across brain, voice, and subscription bridges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    #[default]
    Gemini,
    #[serde(rename = "openai")]
    OpenAi,
    Anthropic,
    #[serde(rename = "chatgpt_plan")]
    ChatGptPlan,
    Antigravity,
    ClaudeCode,
}

impl ProviderId {
    pub const ALL: [ProviderId; 6] = [
        ProviderId::Gemini,
        ProviderId::OpenAi,
        ProviderId::Anthropic,
        ProviderId::ChatGptPlan,
        ProviderId::Antigravity,
        ProviderId::ClaudeCode,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            ProviderId::Gemini => "gemini",
            ProviderId::OpenAi => "openai",
            ProviderId::Anthropic => "anthropic",
            ProviderId::ChatGptPlan => "chatgpt_plan",
            ProviderId::Antigravity => "antigravity",
            ProviderId::ClaudeCode => "claude_code",
        }
    }

    pub const fn uses_api_key(self) -> bool {
        matches!(
            self,
            ProviderId::Gemini | ProviderId::OpenAi | ProviderId::Anthropic
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceBackendId {
    #[default]
    GeminiLive,
    #[serde(rename = "openai_live")]
    OpenAiLive,
    Cascaded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    Voice,
    Agent,
    Hard,
    Fast,
    Tts,
}

/// Pricing in USD per 1 million tokens (or per minute for audio).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPricing {
    pub input_per_million: f64,
    pub output_per_million: f64,
    pub audio_input_per_million: f64,
    pub audio_output_per_million: f64,
    pub free_tier_available: bool,
}

impl ModelPricing {
    pub fn estimate_usd(
        self,
        input_tokens: u64,
        output_tokens: u64,
        audio_in_tokens: u64,
        audio_out_tokens: u64,
    ) -> f64 {
        (input_tokens as f64 / 1_000_000.0) * self.input_per_million
            + (output_tokens as f64 / 1_000_000.0) * self.output_per_million
            + (audio_in_tokens as f64 / 1_000_000.0) * self.audio_input_per_million
            + (audio_out_tokens as f64 / 1_000_000.0) * self.audio_output_per_million
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelSpec {
    pub id: String,
    pub provider: ProviderId,
    pub role: ModelRole,
    pub display_name: String,
    pub supports_computer_use: bool,
    pub supports_search: bool,
    pub pricing: ModelPricing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelsRegistry {
    pub updated: String,
    pub models: Vec<ModelSpec>,
}

const EMBEDDED_MODELS_JSON: &str = include_str!("models.json");

impl Default for ModelsRegistry {
    fn default() -> Self {
        Self::embedded()
    }
}

impl ModelsRegistry {
    pub fn embedded() -> Self {
        serde_json::from_str(EMBEDDED_MODELS_JSON)
            .expect("embedded models.json must always be valid JSON")
    }

    /// Loads an optional override from `dir/models.json`, falling back to the embedded registry.
    pub fn load_from_dir(dir: &Path) -> Self {
        let path = dir.join("models.json");
        if let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(parsed) = serde_json::from_str::<ModelsRegistry>(&raw)
            && !parsed.models.is_empty()
        {
            return parsed;
        }
        Self::embedded()
    }

    pub fn find(&self, id: &str) -> Option<&ModelSpec> {
        self.models.iter().find(|m| m.id == id)
    }

    pub fn default_for(&self, provider: ProviderId, role: ModelRole) -> Option<&ModelSpec> {
        self.models
            .iter()
            .find(|m| m.provider == provider && m.role == role)
    }

    pub fn for_provider(&self, provider: ProviderId) -> Vec<&ModelSpec> {
        self.models
            .iter()
            .filter(|m| m.provider == provider)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_registry_contains_plan_models() {
        let reg = ModelsRegistry::embedded();
        assert!(reg.find("gemini-helium").is_some());
        assert!(reg.find("gemini-4-neon").is_some());
        assert!(reg.find("gemini-live-1").is_some());
        assert!(reg.find("gemini-3.5-flash-lite").is_some());
        assert!(reg.find("gpt-6.1-terra").is_some());
        assert!(reg.find("gpt-live-1.2").is_some());
        assert!(reg.find("claude-sonnet-5-6").is_some());
        assert!(reg.find("claude-opus-5-6").is_some());
    }

    #[test]
    fn pricing_estimates_cost_accurately() {
        let reg = ModelsRegistry::embedded();
        let helium = reg.find("gemini-helium").unwrap();
        // 1M input ($1.50) + 1M output ($7.50) = $9.00
        let cost = helium.pricing.estimate_usd(1_000_000, 1_000_000, 0, 0);
        assert!((cost - 9.0).abs() < 1e-6);
    }
}
