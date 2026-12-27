//! Stage-2 wake-word verifier + 2-second pre-roll PCM ring buffer.
//!
//! Combines KWS candidate hits with Turkish-folded fuzzy transcript verification and a cooldown
//! window to keep false accepts near zero without cutting off the user's words after "Ultron".

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ultron_core::settings::WakePhrase;
use ultron_core::text::fuzzy_contains_score;

use crate::vocab::pronunciation_aliases;

/// Minimum time between two wake triggers.
pub const WAKE_COOLDOWN: Duration = Duration::from_secs(3);

/// Keeps the last `max_bytes` of 16 kHz mono 16-bit PCM audio (~2 seconds = 64,000 bytes).
#[derive(Debug, Clone)]
pub struct PreRollBuffer {
    buf: VecDeque<u8>,
    max_bytes: usize,
}

impl PreRollBuffer {
    pub fn for_seconds_16k(seconds: f32) -> Self {
        let max_bytes = ((seconds * 16_000.0 * 2.0) as usize).max(3200);
        Self {
            buf: VecDeque::with_capacity(max_bytes),
            max_bytes,
        }
    }

    pub fn push(&mut self, pcm16_le: &[u8]) {
        if pcm16_le.len() >= self.max_bytes {
            self.buf.clear();
            let start = pcm16_le.len() - self.max_bytes;
            self.buf.extend(&pcm16_le[start..]);
            return;
        }
        let overflow = (self.buf.len() + pcm16_le.len()).saturating_sub(self.max_bytes);
        if overflow > 0 {
            self.buf.drain(..overflow);
        }
        self.buf.extend(pcm16_le);
    }

    pub fn snapshot(&self) -> Vec<u8> {
        let (a, b) = self.buf.as_slices();
        let mut out = Vec::with_capacity(a.len() + b.len());
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        out
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WakeMatch {
    pub phrase: String,
    pub score: f32,
}

#[derive(Debug)]
pub struct WakeVerifier {
    phrases: Vec<WakePhrase>,
    last_trigger: Option<Instant>,
}

impl WakeVerifier {
    pub fn new(phrases: Vec<WakePhrase>) -> Self {
        Self {
            phrases,
            last_trigger: None,
        }
    }

    pub fn set_phrases(&mut self, phrases: Vec<WakePhrase>) {
        self.phrases = phrases;
    }

    /// Evaluates a short-window ASR transcript against every enabled wake phrase (and its
    /// pronunciation aliases). Maps sensitivity `0.1..=1.0` to required fuzzy score `0.95..=0.68`.
    pub fn verify(&mut self, transcript: &str, now: Instant) -> Option<WakeMatch> {
        if let Some(prev) = self.last_trigger
            && now.saturating_duration_since(prev) < WAKE_COOLDOWN
        {
            return None;
        }

        let mut best: Option<WakeMatch> = None;
        for phrase in self.phrases.iter().filter(|p| p.enabled) {
            let threshold = (0.92 - phrase.sensitivity.clamp(0.1, 1.0) * 0.28).clamp(0.62, 0.90);
            for alias in pronunciation_aliases(&phrase.text) {
                let score = fuzzy_contains_score(transcript, &alias);
                let is_better = match &best {
                    None => true,
                    Some(b) => {
                        score > b.score + 0.001
                            || ((score - b.score).abs() <= 0.001
                                && phrase.text.len() > b.phrase.len())
                    }
                };
                if score >= threshold && is_better {
                    best = Some(WakeMatch {
                        phrase: phrase.text.clone(),
                        score,
                    });
                }
            }
        }

        if best.is_some() {
            self.last_trigger = Some(now);
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultron_core::settings::WakePrefs;

    #[test]
    fn preroll_retains_latest_bytes_up_to_cap() {
        let mut ring = PreRollBuffer::for_seconds_16k(0.1); // 3200 bytes
        ring.push(&vec![1u8; 2000]);
        ring.push(&vec![2u8; 2000]);
        let snap = ring.snapshot();
        assert_eq!(snap.len(), 3200);
        assert_eq!(snap[0], 1);
        assert_eq!(snap[3199], 2);
    }

    #[test]
    fn verifier_matches_turkish_wake_phrases_and_enforces_cooldown() {
        let mut verifier = WakeVerifier::new(WakePrefs::default().phrases);
        let t0 = Instant::now();
        let hit = verifier.verify("hey altron saat kaç", t0).unwrap();
        assert_eq!(hit.phrase, "Hey Ultron");
        // Within cooldown: ignored.
        assert!(
            verifier
                .verify("Ultron uyan", t0 + Duration::from_secs(1))
                .is_none()
        );
        // After cooldown: triggers again.
        let hit2 = verifier
            .verify("ultron uyan bugün hava nasıl", t0 + Duration::from_secs(4))
            .unwrap();
        assert_eq!(hit2.phrase, "Ultron uyan");
    }

    #[test]
    fn verifier_rejects_unrelated_turkish_speech() {
        let mut verifier = WakeVerifier::new(WakePrefs::default().phrases);
        assert!(
            verifier
                .verify("yarın sabah erken kalkmam lazım", Instant::now())
                .is_none()
        );
    }
}
