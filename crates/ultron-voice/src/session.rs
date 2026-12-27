//! Voice session lifecycle, corruption watchdog, silence auto-close, and WAV injection helpers.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Auto-close idle live voice sessions after 12 seconds of silence so Gemini doesn't keep billing
/// proactive input audio while nobody is talking.
pub const SILENCE_CLOSE_TIMEOUT: Duration = Duration::from_secs(12);

/// If remote audio keeps arriving for this long with zero output transcript deltas, trigger the
/// `gemini-live-1` corruption watchdog and reconnect/fallback.
pub const CORRUPTION_WATCHDOG_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoicePhase {
    #[default]
    Idle,
    Connecting,
    Listening,
    Thinking,
    Speaking,
    Reconnecting,
}

/// Detects the reported `gemini-live-1` mid-session garbled audio failure where PCM audio keeps
/// arriving while `outputTranscription` stalls completely.
#[derive(Debug, Default)]
pub struct CorruptionWatchdog {
    audio_started_at: Option<Instant>,
    last_transcript_at: Option<Instant>,
    audio_bytes_since_transcript: usize,
}

impl CorruptionWatchdog {
    pub fn reset(&mut self) {
        self.audio_started_at = None;
        self.last_transcript_at = None;
        self.audio_bytes_since_transcript = 0;
    }

    pub fn on_transcript(&mut self, now: Instant) {
        self.last_transcript_at = Some(now);
        self.audio_bytes_since_transcript = 0;
    }

    /// Returns `true` if audio has streamed continuously without transcript progress past the
    /// watchdog threshold.
    pub fn on_audio_chunk(&mut self, now: Instant, byte_len: usize) -> bool {
        if byte_len == 0 {
            return false;
        }
        if self.audio_started_at.is_none() {
            self.audio_started_at = Some(now);
        }
        self.audio_bytes_since_transcript += byte_len;
        let reference = self
            .last_transcript_at
            .or(self.audio_started_at)
            .unwrap_or(now);
        // At 24 kHz 16-bit mono, 3 seconds is 144,000 bytes; require at least 1.5s of actual audio.
        now.saturating_duration_since(reference) >= CORRUPTION_WATCHDOG_TIMEOUT
            && self.audio_bytes_since_transcript >= 72_000
    }
}

/// Checks whether a PCM16 chunk is all zeros (Gemini Live sometimes emits a leading silent frame).
pub fn is_all_zero_pcm(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == 0)
}

/// Splits assistant reply text into speakable sentences for low-latency cascaded TTS.
pub fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        buf.push(ch);
        let is_boundary = matches!(ch, '.' | '!' | '?' | '\n')
            && chars.get(i + 1).is_none_or(|next| next.is_whitespace());
        if is_boundary {
            let trimmed = buf.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_owned());
            }
            buf.clear();
        }
    }
    let tail = buf.trim();
    if !tail.is_empty() {
        out.push(tail.to_owned());
    }
    out
}

#[derive(Debug, Error)]
pub enum WavError {
    #[error("not a valid RIFF WAVE file")]
    InvalidHeader,
    #[error("WAV audio must be 16-bit PCM (got format={format}, bits={bits})")]
    UnsupportedFormat { format: u16, bits: u16 },
    #[error("missing WAV data chunk")]
    MissingData,
}

#[derive(Debug, Clone)]
pub struct WavPcm {
    pub sample_rate: u32,
    pub channels: u16,
    pub pcm16_le: Vec<u8>,
}

/// Parses a standard 16-bit PCM WAV buffer for automated voice injection tests.
pub fn parse_wav_pcm16(bytes: &[u8]) -> Result<WavPcm, WavError> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(WavError::InvalidHeader);
    }
    let mut offset = 12usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut data: Option<Vec<u8>> = None;

    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let body_start = offset + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        let body = &bytes[body_start..body_end];

        if id == b"fmt " && body.len() >= 16 {
            let format = u16::from_le_bytes([body[0], body[1]]);
            channels = u16::from_le_bytes([body[2], body[3]]);
            sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            let bits = u16::from_le_bytes([body[14], body[15]]);
            if format != 1 || bits != 16 {
                return Err(WavError::UnsupportedFormat { format, bits });
            }
        } else if id == b"data" {
            data = Some(body.to_vec());
            break;
        }
        offset = body_start + size + (size & 1);
    }

    let pcm16_le = data.ok_or(WavError::MissingData)?;
    if sample_rate == 0 || channels == 0 {
        return Err(WavError::InvalidHeader);
    }
    Ok(WavPcm {
        sample_rate,
        channels,
        pcm16_le,
    })
}

/// Computes normalized RMS energy (`0.0..=1.0`) for a 16-bit LE PCM chunk.
pub fn pcm16_rms_level(bytes: &[u8]) -> f32 {
    let mut sum_sq = 0.0f64;
    let mut count = 0usize;
    for &[lo, hi] in bytes.as_chunks::<2>().0 {
        let sample = i16::from_le_bytes([lo, hi]) as f64 / 32768.0;
        sum_sq += sample * sample;
        count += 1;
    }
    if count == 0 {
        return 0.0;
    }
    ((sum_sq / count as f64).sqrt() as f32 * 3.2).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_fires_after_3s_of_audio_without_transcript() {
        let start = Instant::now();
        let mut wd = CorruptionWatchdog::default();
        assert!(!wd.on_audio_chunk(start, 48_000));
        assert!(!wd.on_audio_chunk(start + Duration::from_secs(2), 48_000));
        assert!(wd.on_audio_chunk(start + Duration::from_secs(3), 48_000));

        wd.on_transcript(start + Duration::from_secs(3));
        assert!(!wd.on_audio_chunk(start + Duration::from_secs(4), 24_000));
    }

    #[test]
    fn splits_turkish_sentences_cleanly() {
        let s = split_sentences("Merhaba! Bugün hava 18 derece. Başka bir şey var mı?");
        assert_eq!(s.len(), 3);
        assert_eq!(s[0], "Merhaba!");
        assert_eq!(s[2], "Başka bir şey var mı?");
    }

    #[test]
    fn parses_pcm16_wav_and_computes_rms() {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&44u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&32000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&8u32.to_le_bytes());
        for s in [16000i16, -16000, 16000, -16000] {
            wav.extend_from_slice(&s.to_le_bytes());
        }
        let parsed = parse_wav_pcm16(&wav).unwrap();
        assert_eq!(parsed.sample_rate, 16000);
        assert_eq!(parsed.channels, 1);
        assert!(pcm16_rms_level(&parsed.pcm16_le) > 0.5);
    }
}
