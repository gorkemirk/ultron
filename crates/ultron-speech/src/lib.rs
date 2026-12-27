//! Speech worker: local WASAPI shared-mode mic capture, Silero VAD + Turkish `seda-tiny`
//! streaming ASR (`sherpa-onnx`), vocabulary-checked KWS helpers, Stage-2 Turkish fuzzy verifier,
//! pre-roll audio ring buffer, and Turkish TTS number/date/currency normalizer.

pub mod engine;
pub mod turkish_tts;
pub mod verifier;
pub mod vocab;
pub mod wasapi;
pub mod worker;

pub use engine::{ModelPaths, SpeechEngine, discover_models};
pub use turkish_tts::{normalize_turkish_tts, number_to_turkish};
pub use verifier::{PreRollBuffer, WAKE_COOLDOWN, WakeMatch, WakeVerifier};
pub use vocab::{PhraseValidation, VocabError, Vocabulary, pronunciation_aliases};
pub use worker::{WorkerCommand, WorkerEvent, run_stdio_worker};
