//! The `--speech-worker` child-process protocol (newline-delimited JSON over stdin/stdout).
//!
//! Running wake-word detection and local STT/TTS in a child process isolates the main Tauri app
//! from native speech library crashes or aborts.

use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use ultron_core::settings::WakePhrase;

use crate::engine::{SpeechEngine, discover_models};
use crate::turkish_tts::normalize_turkish_tts;
use crate::verifier::{PreRollBuffer, WakeVerifier};
use crate::wasapi::{WasapiCapture, f32_to_pcm16_le};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum WorkerCommand {
    Configure {
        phrases: Vec<WakePhrase>,
        mic_device: Option<String>,
        muted: bool,
    },
    /// Temporarily pauses local mic capture (e.g. while a live WebRTC voice session owns the mic).
    SetPaused {
        paused: bool,
    },
    /// Switches between wake-word mode (`false`) and continuous local Turkish STT dictation (`true`).
    SetDictation {
        active: bool,
    },
    /// Feeds a 16 kHz mono 16-bit PCM chunk into the pre-roll buffer (and tests).
    FeedPcm {
        pcm16_b64: String,
    },
    /// Runs stage-2 fuzzy wake verification on an ASR hypothesis (used by tests & Settings check).
    VerifyTranscript {
        text: String,
    },
    /// Batch-transcribes a 16 kHz mono PCM16 utterance for F7 cascaded voice.
    TranscribeAudio {
        pcm16_b64: String,
    },
    /// Normalizes Turkish text for TTS engines.
    NormalizeTts {
        text: String,
    },
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum WorkerEvent {
    Ready {
        version: String,
    },
    Configured {
        phrase_count: usize,
        muted: bool,
    },
    Status {
        listening: bool,
        model_found: bool,
        model_dir: Option<String>,
        last_error: Option<String>,
    },
    WakeDetected {
        phrase: String,
        score: f32,
        preroll_b64: String,
    },
    DictationPartial {
        text: String,
    },
    DictationFinal {
        text: String,
    },
    MicLevel {
        rms: f32,
    },
    Transcript {
        text: String,
    },
    NormalizedTts {
        text: String,
    },
    Error {
        message: String,
    },
}

struct SharedState {
    verifier: Mutex<WakeVerifier>,
    preroll: Mutex<PreRollBuffer>,
    muted: AtomicBool,
    paused: AtomicBool,
    dictation: AtomicBool,
    reset_requested: AtomicBool,
    shutdown: AtomicBool,
    stdout: Mutex<io::Stdout>,
}

impl SharedState {
    fn emit(&self, event: &WorkerEvent) {
        let mut out = self.stdout.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = serde_json::to_writer(&mut *out, event);
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }
}

/// Runs the `--speech-worker` stdio JSONL loop + live local WASAPI/sherpa-onnx wake thread.
pub fn run_stdio_worker() -> io::Result<()> {
    let shared = Arc::new(SharedState {
        verifier: Mutex::new(WakeVerifier::new(Vec::new())),
        preroll: Mutex::new(PreRollBuffer::for_seconds_16k(2.0)),
        muted: AtomicBool::new(false),
        paused: AtomicBool::new(false),
        dictation: AtomicBool::new(false),
        reset_requested: AtomicBool::new(false),
        shutdown: AtomicBool::new(false),
        stdout: Mutex::new(io::stdout()),
    });

    shared.emit(&WorkerEvent::Ready {
        version: env!("CARGO_PKG_VERSION").to_owned(),
    });

    let capture_shared = shared.clone();
    let capture_thread = std::thread::spawn(move || run_capture_loop(capture_shared));

    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let cmd: WorkerCommand = match serde_json::from_str(&line) {
            Ok(c) => c,
            Err(error) => {
                shared.emit(&WorkerEvent::Error {
                    message: format!("invalid command: {error}"),
                });
                continue;
            }
        };

        match cmd {
            WorkerCommand::Configure {
                phrases,
                muted: is_muted,
                ..
            } => {
                let count = phrases.len();
                shared
                    .verifier
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .set_phrases(phrases);
                shared.muted.store(is_muted, Ordering::SeqCst);
                if is_muted {
                    shared
                        .preroll
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clear();
                }
                shared.emit(&WorkerEvent::Configured {
                    phrase_count: count,
                    muted: is_muted,
                });
            }
            WorkerCommand::SetPaused { paused } => {
                shared.paused.store(paused, Ordering::SeqCst);
                if paused {
                    shared.reset_requested.store(true, Ordering::SeqCst);
                    shared
                        .preroll
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clear();
                }
            }
            WorkerCommand::SetDictation { active } => {
                let prev = shared.dictation.swap(active, Ordering::SeqCst);
                if prev != active {
                    shared.reset_requested.store(true, Ordering::SeqCst);
                }
            }
            WorkerCommand::FeedPcm { pcm16_b64 } => {
                if !shared.muted.load(Ordering::SeqCst)
                    && let Ok(bytes) = BASE64.decode(pcm16_b64.as_bytes())
                {
                    shared
                        .preroll
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(&bytes);
                }
            }
            WorkerCommand::VerifyTranscript { text } => {
                if !shared.muted.load(Ordering::SeqCst)
                    && let Some(hit) = shared
                        .verifier
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .verify(&text, Instant::now())
                {
                    let snap = {
                        let mut pr = shared
                            .preroll
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        let s = pr.snapshot();
                        pr.clear();
                        s
                    };
                    shared.emit(&WorkerEvent::WakeDetected {
                        phrase: hit.phrase,
                        score: hit.score,
                        preroll_b64: BASE64.encode(snap),
                    });
                }
            }
            WorkerCommand::TranscribeAudio { pcm16_b64 } => {
                let text = match (BASE64.decode(pcm16_b64.as_bytes()), discover_models()) {
                    (Ok(pcm), Some(models)) => match SpeechEngine::load(models) {
                        Ok(engine) => engine.transcribe_pcm16k(&pcm),
                        Err(err) => {
                            shared.emit(&WorkerEvent::Error { message: err });
                            String::new()
                        }
                    },
                    _ => String::new(),
                };
                shared.emit(&WorkerEvent::Transcript { text });
            }
            WorkerCommand::NormalizeTts { text } => {
                shared.emit(&WorkerEvent::NormalizedTts {
                    text: normalize_turkish_tts(&text),
                });
            }
            WorkerCommand::Shutdown => {
                shared.shutdown.store(true, Ordering::SeqCst);
                break;
            }
        }
    }

    shared.shutdown.store(true, Ordering::SeqCst);
    let _ = capture_thread.join();
    Ok(())
}

fn run_capture_loop(shared: Arc<SharedState>) {
    let Some(models) = discover_models() else {
        shared.emit(&WorkerEvent::Status {
            listening: false,
            model_found: false,
            model_dir: None,
            last_error: Some("seda-tiny wake model not found".to_owned()),
        });
        return;
    };

    let model_dir_str = models.root.display().to_string();
    let mut engine = match SpeechEngine::load(models) {
        Ok(e) => e,
        Err(err) => {
            shared.emit(&WorkerEvent::Status {
                listening: false,
                model_found: true,
                model_dir: Some(model_dir_str),
                last_error: Some(err),
            });
            return;
        }
    };

    let mut samples_16k: Vec<f32> = Vec::with_capacity(4096);
    let mut capture: Option<WasapiCapture> = None;
    let mut reported_listening = false;
    let mut last_level_emit = Instant::now();

    while !shared.shutdown.load(Ordering::SeqCst) {
        let should_capture =
            !shared.muted.load(Ordering::SeqCst) && !shared.paused.load(Ordering::SeqCst);

        if !should_capture {
            if capture.is_some() {
                capture = None;
                engine.reset();
            }
            if reported_listening {
                reported_listening = false;
                shared.emit(&WorkerEvent::Status {
                    listening: false,
                    model_found: true,
                    model_dir: Some(model_dir_str.clone()),
                    last_error: None,
                });
            }
            std::thread::sleep(Duration::from_millis(80));
            continue;
        }

        if capture.is_none() {
            match WasapiCapture::open_default() {
                Ok(cap) => {
                    capture = Some(cap);
                    reported_listening = true;
                    shared.emit(&WorkerEvent::Status {
                        listening: true,
                        model_found: true,
                        model_dir: Some(model_dir_str.clone()),
                        last_error: None,
                    });
                }
                Err(err) => {
                    shared.emit(&WorkerEvent::Status {
                        listening: false,
                        model_found: true,
                        model_dir: Some(model_dir_str.clone()),
                        last_error: Some(err),
                    });
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
            }
        }

        samples_16k.clear();
        let read_res = capture
            .as_mut()
            .expect("capture opened")
            .read_16k(&mut samples_16k);
        if let Err(err) = read_res {
            capture = None;
            reported_listening = false;
            shared.emit(&WorkerEvent::Status {
                listening: false,
                model_found: true,
                model_dir: Some(model_dir_str.clone()),
                last_error: Some(err),
            });
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }

        if samples_16k.is_empty() {
            continue;
        }

        if shared.reset_requested.swap(false, Ordering::SeqCst) {
            engine.reset();
        }

        if shared.dictation.load(Ordering::SeqCst) {
            if last_level_emit.elapsed() >= Duration::from_millis(65) {
                last_level_emit = Instant::now();
                let sum_sq: f32 = samples_16k.iter().map(|s| s * s).sum();
                let rms = (sum_sq / samples_16k.len() as f32).sqrt().min(1.0);
                shared.emit(&WorkerEvent::MicLevel {
                    rms: (rms * 3.5).min(1.0),
                });
            }
            for decoded in engine.process_dictation(&samples_16k) {
                if decoded.is_final {
                    shared.emit(&WorkerEvent::DictationFinal { text: decoded.text });
                } else {
                    shared.emit(&WorkerEvent::DictationPartial { text: decoded.text });
                }
            }
            continue;
        }

        let pcm_bytes = f32_to_pcm16_le(&samples_16k);
        shared
            .preroll
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(&pcm_bytes);

        for hyp in engine.process_live(&samples_16k) {
            if let Some(hit) = shared
                .verifier
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .verify(&hyp, Instant::now())
            {
                let snap = {
                    let mut pr = shared
                        .preroll
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    let s = pr.snapshot();
                    pr.clear();
                    s
                };
                engine.reset();
                shared.emit(&WorkerEvent::WakeDetected {
                    phrase: hit.phrase,
                    score: hit.score,
                    preroll_b64: BASE64.encode(snap),
                });
                break;
            }
        }
    }
}
