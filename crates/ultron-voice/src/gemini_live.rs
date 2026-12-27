//! Gemini Live voice transport:
//! 1. **Live Interactions WebRTC signalling proxy** (recommended primary path per
//!    `docs/research/20-voice-transport-and-audio-ownership.md`): Rust creates the interaction and
//!    exchanges SDP with `x-goog-api-key`, so the API key never touches WebView2.
//! 2. **`BidiGenerateContent` raw WebSocket client** (fallback for `gemini-4-live`,
//!    `gemini-3.8-live`, and WAV injection automation tests).

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::session::is_all_zero_pcm;
use crate::ws::{WsClient, WsError, WsMessage, WsReader, WsWriter};

pub const API_BASE: &str = "https://generativelanguage.googleapis.com";
pub const BIDI_WS_URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

pub const FALLBACK_MODELS: &[&str] = &["gemini-live-1", "gemini-4-live", "gemini-3.8-live"];

#[derive(Debug, Error)]
pub enum LiveError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("WebSocket error: {0}")]
    Ws(#[from] WsError),
    #[error("Gemini Live returned status {status}: {message}")]
    Api { status: u16, message: String },
    #[error("protocol error: {0}")]
    Protocol(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebRtcAnswer {
    pub interaction_id: String,
    pub answer_sdp: String,
    pub model: String,
}

#[derive(Debug, Clone)]
pub struct LiveSetupConfig {
    pub model: String,
    pub system_instruction: String,
    pub voice_name: String,
    pub language_code: String,
    pub enable_search: bool,
    pub tools: Vec<Value>,
    pub resumption_handle: Option<String>,
}

/// Rust-proxied Gemini Live Interactions WebRTC handshake: creates the interaction with
/// `store: false` and exchanges the SDP offer for an SDP answer using `x-goog-api-key`.
pub async fn negotiate_webrtc(
    api_key: &str,
    config: &LiveSetupConfig,
    offer_sdp: &str,
) -> Result<WebRtcAnswer, LiveError> {
    let http = reqwest::Client::builder()
        .user_agent(concat!("Ultron/", env!("CARGO_PKG_VERSION")))
        .build()?;

    let mut tools = config.tools.clone();
    if config.enable_search {
        tools.push(json!({ "type": "google_search" }));
    }

    let create_body = json!({
        "model": config.model,
        "store": false,
        "system_instruction": config.system_instruction,
        "tools": tools,
        "generation_config": {
            "thinking_level": "minimal",
            "speech_config": [{
                "voice": config.voice_name,
                "language": config.language_code,
            }]
        }
    });

    let create_resp = http
        .post(format!("{API_BASE}/v1beta/interactions"))
        .header("x-goog-api-key", api_key.trim())
        .json(&create_body)
        .send()
        .await?;

    if !create_resp.status().is_success() {
        let status = create_resp.status().as_u16();
        let message = create_resp.text().await.unwrap_or_default();
        return Err(LiveError::Api { status, message });
    }
    let created: Value = create_resp.json().await?;
    let interaction_id = created
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| LiveError::Protocol("missing interaction id".to_owned()))?
        .to_owned();

    let sdp_resp = http
        .post(format!(
            "{API_BASE}/v1beta/interactions/{interaction_id}:webrtc"
        ))
        .header("x-goog-api-key", api_key.trim())
        .json(&json!({ "offer_sdp": offer_sdp }))
        .send()
        .await?;

    if !sdp_resp.status().is_success() {
        let status = sdp_resp.status().as_u16();
        let message = sdp_resp.text().await.unwrap_or_default();
        return Err(LiveError::Api { status, message });
    }
    let sdp_json: Value = sdp_resp.json().await?;
    let answer_sdp = sdp_json
        .get("answer_sdp")
        .and_then(Value::as_str)
        .ok_or_else(|| LiveError::Protocol("missing answer_sdp".to_owned()))?
        .to_owned();

    Ok(WebRtcAnswer {
        interaction_id,
        answer_sdp,
        model: config.model.clone(),
    })
}

/// Events decoded from a `BidiGenerateContent` WebSocket session.
#[derive(Debug, Clone)]
pub enum BidiEvent {
    SetupComplete,
    AudioOut {
        pcm24k_le: Vec<u8>,
    },
    InputTranscript {
        text: String,
        is_final: bool,
    },
    OutputTranscript {
        text: String,
        is_final: bool,
    },
    Interrupted,
    TurnComplete,
    ToolCall {
        id: String,
        name: String,
        args: Value,
    },
    SessionResumption {
        handle: String,
        resumable: bool,
    },
    GoAway {
        time_left: Option<String>,
    },
}

/// Builds the initial `BidiGenerateContent` `setup` JSON payload with verified Dec 2026 fields:
/// `MINIMAL` thinking, `tr` language, compression, resumption, and input/output transcription.
pub fn build_bidi_setup(config: &LiveSetupConfig) -> Value {
    let model_path = if config.model.starts_with("models/") {
        config.model.clone()
    } else {
        format!("models/{}", config.model)
    };

    let mut tool_entries = Vec::new();
    if config.enable_search {
        tool_entries.push(json!({ "googleSearch": {} }));
    }
    if !config.tools.is_empty() {
        tool_entries.push(json!({ "functionDeclarations": config.tools }));
    }

    let mut gen_cfg = json!({
        "responseModalities": ["AUDIO"],
        "speechConfig": {
            "languageCode": config.language_code,
            "voiceConfig": {
                "prebuiltVoiceConfig": {
                    "voiceName": config.voice_name
                }
            }
        }
    });
    if !config.model.contains("3.8") {
        gen_cfg["thinkingConfig"] = json!({ "thinkingLevel": "MINIMAL" });
    }

    let mut setup = json!({
        "model": model_path,
        "systemInstruction": {
            "parts": [{ "text": config.system_instruction }]
        },
        "generationConfig": gen_cfg,
        "realtimeInputConfig": {
            "automaticActivityDetection": {
                "disabled": false,
                "silenceDurationMs": 650
            },
            "activityHandling": "START_OF_ACTIVITY_INTERRUPTS"
        },
        "contextWindowCompression": {
            "triggerTokens": 25000,
            "slidingWindow": { "targetTokens": 8000 }
        },
        "inputAudioTranscription": {},
        "outputAudioTranscription": {},
        "sessionResumption": {}
    });

    if let Some(handle) = &config.resumption_handle {
        setup["sessionResumption"] = json!({ "handle": handle });
    }
    if !tool_entries.is_empty() {
        setup["tools"] = Value::Array(tool_entries);
    }

    json!({ "setup": setup })
}

/// Parses one JSON server message from `BidiGenerateContent`.
pub fn parse_bidi_server_message(raw: &str) -> Result<Vec<BidiEvent>, LiveError> {
    let v: Value =
        serde_json::from_str(raw).map_err(|e| LiveError::Protocol(format!("{e}: {raw}")))?;
    let mut events = Vec::new();

    if v.get("setupComplete").is_some() {
        events.push(BidiEvent::SetupComplete);
    }

    if let Some(sc) = v.get("serverContent") {
        if sc.get("interrupted").and_then(Value::as_bool) == Some(true) {
            events.push(BidiEvent::Interrupted);
        }
        if let Some(parts) = sc.pointer("/modelTurn/parts").and_then(Value::as_array) {
            for part in parts {
                if let Some(b64) = part.pointer("/inlineData/data").and_then(Value::as_str)
                    && let Ok(pcm) = BASE64.decode(b64)
                    && !pcm.is_empty()
                    && !is_all_zero_pcm(&pcm)
                {
                    events.push(BidiEvent::AudioOut { pcm24k_le: pcm });
                }
            }
        }
        if let Some(it) = sc.get("inputTranscription")
            && let Some(text) = it.get("text").and_then(Value::as_str)
            && !text.is_empty()
        {
            events.push(BidiEvent::InputTranscript {
                text: text.to_owned(),
                is_final: it.get("finished").and_then(Value::as_bool).unwrap_or(false),
            });
        }
        if let Some(ot) = sc.get("outputTranscription")
            && let Some(text) = ot.get("text").and_then(Value::as_str)
            && !text.is_empty()
        {
            events.push(BidiEvent::OutputTranscript {
                text: text.to_owned(),
                is_final: ot.get("finished").and_then(Value::as_bool).unwrap_or(false),
            });
        }
        if sc.get("turnComplete").and_then(Value::as_bool) == Some(true) {
            events.push(BidiEvent::TurnComplete);
        }
    }

    if let Some(calls) = v
        .pointer("/toolCall/functionCalls")
        .and_then(Value::as_array)
    {
        for call in calls {
            if let Some(name) = call.get("name").and_then(Value::as_str) {
                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let args = call.get("args").cloned().unwrap_or(json!({}));
                events.push(BidiEvent::ToolCall {
                    id,
                    name: name.to_owned(),
                    args,
                });
            }
        }
    }

    if let Some(res) = v.get("sessionResumptionUpdate")
        && let Some(handle) = res.get("newHandle").and_then(Value::as_str)
    {
        events.push(BidiEvent::SessionResumption {
            handle: handle.to_owned(),
            resumable: res
                .get("resumable")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        });
    }

    if let Some(go_away) = v.get("goAway") {
        events.push(BidiEvent::GoAway {
            time_left: go_away
                .get("timeLeft")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
    }

    Ok(events)
}

/// Active `BidiGenerateContent` WebSocket session.
pub struct BidiSession {
    ws: WsClient,
}

pub struct BidiReader {
    ws: WsReader,
}

pub struct BidiWriter {
    ws: WsWriter,
}

impl BidiSession {
    pub async fn connect(api_key: &str, config: &LiveSetupConfig) -> Result<Self, LiveError> {
        let url = format!("{BIDI_WS_URL}?key={}", api_key.trim());
        let mut ws = WsClient::connect(&url, &[]).await?;
        let setup = build_bidi_setup(config);
        ws.send_text(&setup.to_string()).await?;
        Ok(Self { ws })
    }

    /// A half that reads and one that writes, for two tasks.
    pub fn split(self) -> (BidiReader, BidiWriter) {
        let (r, w) = self.ws.split();
        (BidiReader { ws: r }, BidiWriter { ws: w })
    }
}

impl BidiWriter {
    pub async fn send_pcm16k(&mut self, pcm16_le: &[u8]) -> Result<(), LiveError> {
        let payload = json!({
            "realtimeInput": {
                "audio": {
                    "mimeType": "audio/pcm;rate=16000",
                    "data": BASE64.encode(pcm16_le)
                }
            }
        });
        self.ws.send_text(&payload.to_string()).await?;
        Ok(())
    }

    /// A still picture; the model sees it as the latest frame of a video.
    pub async fn send_image(&mut self, mime: &str, base64: &str) -> Result<(), LiveError> {
        let payload = json!({
            "realtimeInput": {
                "video": {
                    "mimeType": mime,
                    "data": base64
                }
            }
        });
        self.ws.send_text(&payload.to_string()).await?;
        Ok(())
    }

    pub async fn send_text_turn(&mut self, text: &str) -> Result<(), LiveError> {
        let payload = json!({
            "clientContent": {
                "turns": [{
                    "role": "user",
                    "parts": [{ "text": text }]
                }],
                "turnComplete": true
            }
        });
        self.ws.send_text(&payload.to_string()).await?;
        Ok(())
    }

    pub async fn send_tool_response(
        &mut self,
        id: &str,
        name: &str,
        response: Value,
        scheduling: &str,
    ) -> Result<(), LiveError> {
        let payload = json!({
            "toolResponse": {
                "functionResponses": [{
                    "id": id,
                    "name": name,
                    "response": response,
                    "scheduling": scheduling
                }]
            }
        });
        self.ws.send_text(&payload.to_string()).await?;
        Ok(())
    }

    pub async fn close(&mut self) {
        let _ = self.ws.close().await;
    }
}

impl BidiReader {
    /// The events of the next message; `None` when the server ended the session normally.
    /// May be cancelled without losing anything.
    pub async fn next_events(&mut self) -> Result<Option<Vec<BidiEvent>>, LiveError> {
        match self.ws.recv().await? {
            WsMessage::Text(text) => Ok(Some(parse_bidi_server_message(&text)?)),
            WsMessage::Binary(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                Ok(Some(parse_bidi_server_message(&text)?))
            }
            WsMessage::Close(code, reason) => {
                if matches!(code, None | Some(1000)) && reason.is_empty() {
                    return Ok(None);
                }
                Err(LiveError::Api {
                    status: code.unwrap_or(1006),
                    message: if reason.is_empty() {
                        "WebSocket closed by server".to_owned()
                    } else {
                        reason
                    },
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_bidi_setup_with_turkish_minimal_thinking_and_compression() {
        let cfg = LiveSetupConfig {
            model: "gemini-live-1".to_owned(),
            system_instruction: "RESPOND IN TURKISH.".to_owned(),
            voice_name: "Aoede".to_owned(),
            language_code: "tr".to_owned(),
            enable_search: true,
            tools: vec![],
            resumption_handle: None,
        };
        let msg = build_bidi_setup(&cfg);
        assert_eq!(msg["setup"]["model"], "models/gemini-live-1");
        assert_eq!(
            msg["setup"]["generationConfig"]["speechConfig"]["languageCode"],
            "tr"
        );
        assert_eq!(
            msg["setup"]["generationConfig"]["thinkingConfig"]["thinkingLevel"],
            "MINIMAL"
        );
        assert_eq!(
            msg["setup"]["contextWindowCompression"]["triggerTokens"],
            25000
        );
    }

    #[test]
    fn parses_bidi_audio_transcript_interrupted_and_drops_all_zero_chunk() {
        let zero = BASE64.encode([0u8; 64]);
        let audio = BASE64.encode([1u8, 2, 3, 4]);
        let msg = json!({
            "serverContent": {
                "interrupted": true,
                "modelTurn": {
                    "parts": [
                        { "inlineData": { "mimeType": "audio/pcm;rate=24000", "data": zero } },
                        { "inlineData": { "mimeType": "audio/pcm;rate=24000", "data": audio } }
                    ]
                },
                "outputTranscription": { "text": "Merhaba!", "finished": true }
            }
        });
        let events = parse_bidi_server_message(&msg.to_string()).unwrap();
        assert!(events.iter().any(|e| matches!(e, BidiEvent::Interrupted)));
        let audio_chunks: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                BidiEvent::AudioOut { pcm24k_le } => Some(pcm24k_le.as_slice()),
                _ => None,
            })
            .collect();
        assert_eq!(audio_chunks, vec![&[1u8, 2, 3, 4][..]]);
        assert!(events.iter().any(|e| matches!(
            e,
            BidiEvent::OutputTranscript { text, is_final: true } if text == "Merhaba!"
        )));
    }
}
