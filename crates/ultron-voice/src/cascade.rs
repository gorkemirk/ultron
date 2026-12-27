//! Cascaded Turkish voice TTS synthesis:
//! 1. Primary: Gemini TTS (`gemini-3.8-flash-tts`) returning 24 kHz mono PCM16 bytes for WebView2 playback.
//! 2. Offline fallback: Windows SAPI (`System.Speech`) selecting Turkish voice `Tolga` when installed.

use std::process::Stdio;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use tokio::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const GEMINI_TTS_MODEL: &str = "gemini-3.8-flash-tts";

/// Synthesizes one normalized Turkish/English sentence to 24 kHz mono 16-bit PCM using Gemini TTS.
pub async fn synthesize_gemini_tts_pcm24k(
    api_key: &str,
    voice_name: &str,
    text: &str,
) -> Result<Vec<u8>, String> {
    let http = reqwest::Client::builder()
        .user_agent(concat!("Ultron/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{GEMINI_TTS_MODEL}:generateContent"
    );
    let body = build_gemini_tts_body(voice_name, text);
    let resp = http
        .post(url)
        .header("x-goog-api-key", api_key.trim())
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        let err = resp.text().await.unwrap_or_default();
        return Err(format!("Gemini TTS error: {err}"));
    }
    let json: Value = resp.json().await.map_err(|e| e.to_string())?;
    let b64 = json
        .pointer("/candidates/0/content/parts/0/inlineData/data")
        .and_then(Value::as_str)
        .ok_or_else(|| "Gemini TTS returned no inlineData audio".to_owned())?;
    BASE64.decode(b64.as_bytes()).map_err(|e| e.to_string())
}

pub fn build_gemini_tts_body(voice_name: &str, text: &str) -> Value {
    json!({
        "contents": [{ "parts": [{ "text": text }] }],
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": {
                "voiceConfig": {
                    "prebuiltVoiceConfig": {
                        "voiceName": voice_name
                    }
                }
            }
        }
    })
}

/// Offline Windows SAPI speech fallback (prefers Turkish `Tolga` voice when available).
pub async fn speak_windows_sapi(text: &str) -> Result<(), String> {
    let escaped = text.replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $tr = $s.GetInstalledVoices() | Where-Object {{ $_.VoiceInfo.Culture.Name -like 'tr*' }} | Select-Object -First 1; \
         if ($tr) {{ $s.SelectVoice($tr.VoiceInfo.Name) }}; \
         $s.Speak('{escaped}');"
    );
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = BASE64.encode(utf16);
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-EncodedCommand",
            &encoded,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .await
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Windows SAPI exited with {status}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_gemini_tts_audio_request() {
        let body = build_gemini_tts_body("Aoede", "Saat on dört otuz.");
        assert_eq!(body["generationConfig"]["responseModalities"][0], "AUDIO");
        assert_eq!(
            body["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"],
            "Aoede"
        );
    }
}
