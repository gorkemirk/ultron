//! OpenAI GPT-Live (`gpt-live-1.2`) WebRTC session proxy (`POST /v1/live/sessions`).
//!
//! Verified against `docs/research/20-voice-transport-and-audio-ownership.md` and `09-voice.md`:
//! - Rust proxies `{session, transport: {type: "webrtc", sdp}}` with the OpenAI API key so the
//!   key never enters WebView2.
//! - Verified Turkish voices: `yaz` (feminine) and `orkun` (masculine).
//! - Uses `delegation: {type: "client"}` so Ultron's own Rust agent handles multi-step work.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

pub const OPENAI_API_BASE: &str = "https://api.openai.com";
pub const DEFAULT_MODEL: &str = "gpt-live-1.2";
pub const TURKISH_VOICES: &[&str] = &["yaz", "orkun"];

#[derive(Debug, Error)]
pub enum OpenAiLiveError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("OpenAI Live returned status {status}: {message}")]
    Api { status: u16, message: String },
    #[error("protocol error: {0}")]
    Protocol(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenAiLiveAnswer {
    pub session_id: String,
    pub answer_sdp: String,
    pub model: String,
}

pub fn build_session_request(
    model: &str,
    voice: &str,
    instructions: &str,
    offer_sdp: &str,
) -> Value {
    json!({
        "session": {
            "model": model,
            "voice": voice,
            "instructions": instructions,
            "delegation": { "type": "client" },
            "idle_timeout_s": 15
        },
        "transport": {
            "type": "webrtc",
            "sdp": offer_sdp
        }
    })
}

pub async fn negotiate_webrtc(
    api_key: &str,
    model: &str,
    voice: &str,
    instructions: &str,
    offer_sdp: &str,
) -> Result<OpenAiLiveAnswer, OpenAiLiveError> {
    let http = reqwest::Client::builder()
        .user_agent(concat!("Ultron/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let body = build_session_request(model, voice, instructions, offer_sdp);
    let resp = http
        .post(format!("{OPENAI_API_BASE}/v1/live/sessions"))
        .bearer_auth(api_key.trim())
        .json(&body)
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let message = resp.text().await.unwrap_or_default();
        return Err(OpenAiLiveError::Api { status, message });
    }
    let json: Value = resp.json().await?;
    let session_id = json
        .pointer("/session/id")
        .and_then(Value::as_str)
        .ok_or_else(|| OpenAiLiveError::Protocol("missing session.id".to_owned()))?
        .to_owned();
    let answer_sdp = json
        .pointer("/transport/sdp")
        .and_then(Value::as_str)
        .ok_or_else(|| OpenAiLiveError::Protocol("missing transport.sdp".to_owned()))?
        .to_owned();

    Ok(OpenAiLiveAnswer {
        session_id,
        answer_sdp,
        model: model.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_gpt_live_session_request_with_client_delegation() {
        let body = build_session_request(DEFAULT_MODEL, "yaz", "Türkçe konuş.", "v=0...");
        assert_eq!(body["session"]["model"], "gpt-live-1.2");
        assert_eq!(body["session"]["voice"], "yaz");
        assert_eq!(body["session"]["delegation"]["type"], "client");
        assert_eq!(body["transport"]["type"], "webrtc");
    }
}
