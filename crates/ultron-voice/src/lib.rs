//! Voice sessions: Gemini Live (WebRTC Interactions & Bidi WebSocket), OpenAI GPT-Live WebRTC,
//! RFC 6455 WebSocket transport, corruption watchdog, and WAV test injection.

pub mod cascade;
pub mod gemini_live;
pub mod openai_live;
pub mod session;
pub mod ws;

pub use cascade::{speak_windows_sapi, synthesize_gemini_tts_pcm24k};

pub use gemini_live::{BidiEvent, BidiSession, LiveError, LiveSetupConfig, WebRtcAnswer};
pub use session::{
    CORRUPTION_WATCHDOG_TIMEOUT, CorruptionWatchdog, SILENCE_CLOSE_TIMEOUT, VoicePhase, WavError,
    WavPcm, is_all_zero_pcm, parse_wav_pcm16, pcm16_rms_level, split_sentences,
};
pub use ws::{WsClient, WsError, WsMessage};
