//! Local `sherpa-onnx` speech engine: Silero VAD + Turkish `seda-tiny` streaming ASR.
//!
//! Used inside `--speech-worker` for:
//! 1. 100% local hands-free wake-word detection (VAD-gated streaming ASR -> `WakeVerifier`)
//! 2. Local Turkish STT for the F7 cascaded voice path.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use sherpa_onnx::{
    OnlineRecognizer, OnlineRecognizerConfig, OnlineStream, SileroVadModelConfig, VadModelConfig,
    VoiceActivityDetector,
};
use ultron_core::paths;

pub const SAMPLE_RATE: i32 = 16_000;
/// Silero VAD v4 window size at 16 kHz (32 ms).
pub const VAD_WINDOW: usize = 512;

#[derive(Debug, Clone)]
pub struct ModelPaths {
    pub root: PathBuf,
    pub vad: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
}

/// Locates the local Turkish `seda-tiny` + `silero_vad.onnx` bundle on disk.
/// Checks in order:
/// 1. `%LOCALAPPDATA%\Ultron\models\speech\seda-tiny`
/// 2. `<exe_dir>\models\speech\seda-tiny`
/// 3. Repo `.spike\s2-kws\models\seda-tiny` (for local development/testing from `build\ultron.exe`)
pub fn discover_models() -> Option<ModelPaths> {
    let mut candidates = vec![
        paths::data_dir()
            .join("models")
            .join("speech")
            .join("seda-tiny"),
    ];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("models").join("speech").join("seda-tiny"));
        if let Some(parent) = dir.parent() {
            candidates.push(
                parent
                    .join(".spike")
                    .join("s2-kws")
                    .join("models")
                    .join("seda-tiny"),
            );
            if let Some(grand) = parent.parent() {
                candidates.push(
                    grand
                        .join(".spike")
                        .join("s2-kws")
                        .join("models")
                        .join("seda-tiny"),
                );
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(
            cwd.join(".spike")
                .join("s2-kws")
                .join("models")
                .join("seda-tiny"),
        );
    }

    for root in candidates {
        if let Some(found) = validate_model_root(&root) {
            return Some(found);
        }
    }

    // Single-exe portability: if the model isn't on disk yet, unpack the embedded 8.3 MB bundle
    // into `%LOCALAPPDATA%\Ultron\models\speech\seda-tiny` on first run.
    extract_embedded_models()
}

#[cfg(embed_seda_tiny)]
fn extract_embedded_models() -> Option<ModelPaths> {
    const ENCODER: &[u8] = include_bytes!(env!("ULTRON_EMBED_SEDA_ENCODER"));
    const DECODER: &[u8] = include_bytes!(env!("ULTRON_EMBED_SEDA_DECODER"));
    const JOINER: &[u8] = include_bytes!(env!("ULTRON_EMBED_SEDA_JOINER"));
    const VAD: &[u8] = include_bytes!(env!("ULTRON_EMBED_SEDA_VAD"));
    const TOKENS: &[u8] = include_bytes!(env!("ULTRON_EMBED_SEDA_TOKENS"));

    let root = paths::data_dir()
        .join("models")
        .join("speech")
        .join("seda-tiny");
    extract_embedded_to(&root, ENCODER, DECODER, JOINER, VAD, TOKENS).ok()?;
    validate_model_root(&root)
}

#[cfg(not(embed_seda_tiny))]
fn extract_embedded_models() -> Option<ModelPaths> {
    None
}

#[cfg(embed_seda_tiny)]
fn extract_embedded_to(
    root: &Path,
    encoder: &[u8],
    decoder: &[u8],
    joiner: &[u8],
    vad: &[u8],
    tokens: &[u8],
) -> std::io::Result<()> {
    let c16 = root.join("c16");
    let vad_dir = root.join("vad");
    std::fs::create_dir_all(&c16)?;
    std::fs::create_dir_all(&vad_dir)?;

    let files: &[(PathBuf, &[u8])] = &[
        (c16.join("encoder.int8.onnx"), encoder),
        (c16.join("decoder.onnx"), decoder),
        (c16.join("joiner.int8.onnx"), joiner),
        (vad_dir.join("silero_vad.onnx"), vad),
        (root.join("tokens.txt"), tokens),
    ];
    for (dest, bytes) in files {
        let already_ok = dest
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64);
        if !already_ok {
            let tmp = dest.with_extension("tmp");
            std::fs::write(&tmp, bytes)?;
            let _ = std::fs::remove_file(dest);
            std::fs::rename(&tmp, dest)?;
        }
    }
    Ok(())
}

fn validate_model_root(root: &Path) -> Option<ModelPaths> {
    let c16 = root.join("c16");
    let encoder = if c16.join("encoder.int8.onnx").is_file() {
        c16.join("encoder.int8.onnx")
    } else {
        root.join("encoder.int8.onnx")
    };
    let decoder = if c16.join("decoder.onnx").is_file() {
        c16.join("decoder.onnx")
    } else {
        root.join("decoder.onnx")
    };
    let joiner = if c16.join("joiner.int8.onnx").is_file() {
        c16.join("joiner.int8.onnx")
    } else {
        root.join("joiner.int8.onnx")
    };
    let tokens = root.join("tokens.txt");
    let vad = if root.join("vad").join("silero_vad.onnx").is_file() {
        root.join("vad").join("silero_vad.onnx")
    } else {
        root.join("silero_vad.onnx")
    };

    if encoder.is_file()
        && decoder.is_file()
        && joiner.is_file()
        && tokens.is_file()
        && vad.is_file()
    {
        Some(ModelPaths {
            root: root.to_path_buf(),
            vad,
            encoder,
            decoder,
            joiner,
            tokens,
        })
    } else {
        None
    }
}

/// Number of 32 ms VAD windows kept before speech onset (~384 ms) so the first syllable of
/// "Ultron" or "Hey Ultron" is never clipped while Silero VAD confirms speech.
const PRE_SPEECH_WINDOWS: usize = 12;

/// One streaming ASR result emitted during local cascaded dictation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveDecode {
    pub text: String,
    pub is_final: bool,
}

pub struct SpeechEngine {
    pub models: ModelPaths,
    vad: VoiceActivityDetector,
    recognizer: OnlineRecognizer,
    stream: OnlineStream,
    vad_buf: Vec<f32>,
    pre_speech: VecDeque<Vec<f32>>,
    in_speech: bool,
    silent_windows: usize,
    last_partial: String,
}

impl SpeechEngine {
    pub fn load(models: ModelPaths) -> Result<Self, String> {
        let vad_config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(path_str(&models.vad)?),
                threshold: 0.30,
                min_silence_duration: 0.35,
                min_speech_duration: 0.06,
                window_size: VAD_WINDOW as i32,
                max_speech_duration: 12.0,
            },
            sample_rate: SAMPLE_RATE,
            num_threads: 1,
            provider: Some("cpu".into()),
            ..Default::default()
        };
        let vad = VoiceActivityDetector::create(&vad_config, 30.0)
            .ok_or("failed to create Silero VAD")?;

        let mut rec_cfg = OnlineRecognizerConfig::default();
        rec_cfg.model_config.transducer.encoder = Some(path_str(&models.encoder)?);
        rec_cfg.model_config.transducer.decoder = Some(path_str(&models.decoder)?);
        rec_cfg.model_config.transducer.joiner = Some(path_str(&models.joiner)?);
        rec_cfg.model_config.tokens = Some(path_str(&models.tokens)?);
        rec_cfg.model_config.num_threads = 1;
        rec_cfg.model_config.provider = Some("cpu".into());
        rec_cfg.decoding_method = Some("greedy_search".into());
        rec_cfg.enable_endpoint = true;
        rec_cfg.rule1_min_trailing_silence = 1.4;
        rec_cfg.rule2_min_trailing_silence = 0.7;
        rec_cfg.rule3_min_utterance_length = 8.0;

        let recognizer = OnlineRecognizer::create(&rec_cfg)
            .ok_or("failed to create sherpa-onnx OnlineRecognizer")?;
        let stream = recognizer.create_stream();

        Ok(Self {
            models,
            vad,
            recognizer,
            stream,
            vad_buf: Vec::with_capacity(VAD_WINDOW * 4),
            pre_speech: VecDeque::with_capacity(PRE_SPEECH_WINDOWS + 1),
            in_speech: false,
            silent_windows: 0,
            last_partial: String::new(),
        })
    }

    pub fn reset(&mut self) {
        self.vad.clear();
        self.recognizer.reset(&self.stream);
        self.vad_buf.clear();
        self.pre_speech.clear();
        self.in_speech = false;
        self.silent_windows = 0;
        self.last_partial.clear();
    }

    /// Feeds live 16 kHz mono f32 samples through Silero VAD -> `seda-tiny` streaming ASR.
    /// Returns any newly decoded Turkish hypothesis strings (partial or endpointed) for immediate
    /// wake-word verification.
    pub fn process_live(&mut self, samples_16k: &[f32]) -> Vec<String> {
        let mut hypotheses = Vec::new();
        self.vad_buf.extend_from_slice(samples_16k);

        while self.vad_buf.len() >= VAD_WINDOW {
            let window: Vec<f32> = self.vad_buf.drain(..VAD_WINDOW).collect();
            self.vad.accept_waveform(&window);
            let speaking = self.vad.detected();

            // Drain finished VAD segments so the internal ring doesn't grow.
            while !self.vad.is_empty() {
                self.vad.pop();
            }

            if speaking {
                if !self.in_speech {
                    self.in_speech = true;
                    // Flush ~384 ms of pre-speech audio so the opening syllable isn't clipped!
                    for prev in self.pre_speech.drain(..) {
                        self.stream.accept_waveform(SAMPLE_RATE, &prev);
                    }
                }
                self.silent_windows = 0;
                self.stream.accept_waveform(SAMPLE_RATE, &window);
                self.decode_stream(&mut hypotheses, false);
            } else if self.in_speech {
                self.silent_windows += 1;
                self.stream.accept_waveform(SAMPLE_RATE, &window);
                self.decode_stream(&mut hypotheses, false);

                // ~450 ms of silence after speech: flush tail frames and reset stream.
                if self.silent_windows >= 14 {
                    self.stream.accept_waveform(SAMPLE_RATE, &[0.0; 4800]);
                    self.decode_stream(&mut hypotheses, true);
                    self.recognizer.reset(&self.stream);
                    self.in_speech = false;
                    self.silent_windows = 0;
                    self.last_partial.clear();
                }
            } else {
                if self.pre_speech.len() >= PRE_SPEECH_WINDOWS {
                    self.pre_speech.pop_front();
                }
                self.pre_speech.push_back(window);
            }
        }

        hypotheses
    }

    /// Feeds live 16 kHz mono f32 samples for full-utterance local dictation (F7 cascaded voice).
    /// Waits for a natural trailing pause (~860 ms) or recognizer endpoint before finalizing.
    pub fn process_dictation(&mut self, samples_16k: &[f32]) -> Vec<LiveDecode> {
        let mut results = Vec::new();
        self.vad_buf.extend_from_slice(samples_16k);

        while self.vad_buf.len() >= VAD_WINDOW {
            let window: Vec<f32> = self.vad_buf.drain(..VAD_WINDOW).collect();
            self.vad.accept_waveform(&window);
            let speaking = self.vad.detected();

            while !self.vad.is_empty() {
                self.vad.pop();
            }

            if speaking {
                if !self.in_speech {
                    self.in_speech = true;
                    for prev in self.pre_speech.drain(..) {
                        self.stream.accept_waveform(SAMPLE_RATE, &prev);
                    }
                }
                self.silent_windows = 0;
                self.stream.accept_waveform(SAMPLE_RATE, &window);
                self.decode_dictation_stream(&mut results, false);
            } else if self.in_speech {
                self.silent_windows += 1;
                self.stream.accept_waveform(SAMPLE_RATE, &window);
                self.decode_dictation_stream(&mut results, false);

                // ~860 ms of trailing silence after speech: flush tail frames and finalize turn.
                if self.silent_windows >= 27 {
                    self.stream.accept_waveform(SAMPLE_RATE, &[0.0; 4800]);
                    self.decode_dictation_stream(&mut results, true);
                    self.recognizer.reset(&self.stream);
                    self.in_speech = false;
                    self.silent_windows = 0;
                    self.last_partial.clear();
                }
            } else {
                if self.pre_speech.len() >= PRE_SPEECH_WINDOWS {
                    self.pre_speech.pop_front();
                }
                self.pre_speech.push_back(window);
            }
        }

        results
    }

    fn decode_dictation_stream(&mut self, out: &mut Vec<LiveDecode>, force_final: bool) {
        while self.recognizer.is_ready(&self.stream) {
            self.recognizer.decode(&self.stream);
        }
        let endpointed = self.recognizer.is_endpoint(&self.stream);
        if let Some(res) = self.recognizer.get_result(&self.stream) {
            let trimmed = res.text.trim();
            if !trimmed.is_empty() {
                if force_final || endpointed {
                    out.push(LiveDecode {
                        text: trimmed.to_owned(),
                        is_final: true,
                    });
                    self.recognizer.reset(&self.stream);
                    self.in_speech = false;
                    self.silent_windows = 0;
                    self.last_partial.clear();
                    return;
                } else if trimmed != self.last_partial {
                    self.last_partial = trimmed.to_owned();
                    out.push(LiveDecode {
                        text: trimmed.to_owned(),
                        is_final: false,
                    });
                }
            }
        }
        if endpointed {
            self.recognizer.reset(&self.stream);
            self.in_speech = false;
            self.silent_windows = 0;
            self.last_partial.clear();
        }
    }

    /// Batch-transcribes a 16 kHz mono 16-bit PCM utterance (used by F7 cascaded voice).
    pub fn transcribe_pcm16k(&self, pcm16_le: &[u8]) -> String {
        let samples: Vec<f32> = pcm16_le
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| f32::from(i16::from_le_bytes(c)) / 32768.0)
            .collect();
        let stream = self.recognizer.create_stream();
        stream.accept_waveform(SAMPLE_RATE, &samples);
        stream.accept_waveform(SAMPLE_RATE, &[0.0; 8000]);
        stream.input_finished();
        while self.recognizer.is_ready(&stream) {
            self.recognizer.decode(&stream);
        }
        self.recognizer
            .get_result(&stream)
            .map(|r| r.text.trim().to_owned())
            .unwrap_or_default()
    }

    fn decode_stream(&mut self, out: &mut Vec<String>, force_emit: bool) {
        while self.recognizer.is_ready(&self.stream) {
            self.recognizer.decode(&self.stream);
        }
        if let Some(res) = self.recognizer.get_result(&self.stream) {
            let trimmed = res.text.trim();
            if !trimmed.is_empty() && (force_emit || trimmed != self.last_partial) {
                self.last_partial = trimmed.to_owned();
                out.push(trimmed.to_owned());
            }
        }
        if self.recognizer.is_endpoint(&self.stream) {
            self.recognizer.reset(&self.stream);
            self.last_partial.clear();
        }
    }
}

fn path_str(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("non-UTF8 path: {}", path.display()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn sherpa_onnx_static_library_is_linked() {
        assert!(sherpa_onnx::version().starts_with("2."));
        assert!(!sherpa_onnx::onnxruntime_version().is_empty());
    }

    #[cfg(embed_seda_tiny)]
    #[test]
    fn embedded_speech_models_extract_cleanly() {
        let dir = std::env::temp_dir().join(format!("ultron-embed-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        super::extract_embedded_to(
            &dir,
            include_bytes!(env!("ULTRON_EMBED_SEDA_ENCODER")),
            include_bytes!(env!("ULTRON_EMBED_SEDA_DECODER")),
            include_bytes!(env!("ULTRON_EMBED_SEDA_JOINER")),
            include_bytes!(env!("ULTRON_EMBED_SEDA_VAD")),
            include_bytes!(env!("ULTRON_EMBED_SEDA_TOKENS")),
        )
        .expect("extract embedded models");
        let found = super::validate_model_root(&dir);
        assert!(found.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
