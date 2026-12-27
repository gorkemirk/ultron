//! Vocabulary validator and tokenizer for open-vocabulary keyword spotting (`sherpa-onnx`).
//!
//! `sherpa-onnx` calls `abort()` if a keyword contains any token not present in `tokens.txt`.
//! Every user-entered phrase MUST pass [`Vocabulary::tokenize_phrase`] in Rust before it ever
//! reaches the native KWS engine.

use std::collections::HashSet;

use thiserror::Error;
use ultron_core::text::to_lower_tr;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum VocabError {
    #[error("phrase is empty")]
    EmptyPhrase,
    #[error("token `{0}` is not in the model vocabulary")]
    OutOfVocabulary(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhraseValidation {
    pub tokens: Vec<String>,
    /// True when the phrase is very short (higher false-alarm risk).
    pub short_warning: bool,
}

#[derive(Debug, Clone)]
pub struct Vocabulary {
    tokens: HashSet<String>,
    max_token_chars: usize,
}

impl Vocabulary {
    /// Parses a sherpa-onnx `tokens.txt` file (each line: `<token> <id>`).
    pub fn from_tokens_txt(contents: &str) -> Self {
        let mut tokens = HashSet::new();
        let mut max_token_chars = 1usize;
        for line in contents.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((tok, _)) = trimmed.split_once(char::is_whitespace) {
                let len = tok.chars().count();
                if len > max_token_chars {
                    max_token_chars = len;
                }
                tokens.insert(tok.to_owned());
            }
        }
        Self {
            tokens,
            max_token_chars,
        }
    }

    pub fn contains(&self, token: &str) -> bool {
        self.tokens.contains(token)
    }

    /// Greedy longest-match SentencePiece (`▁`-prefixed) or character tokenization validated
    /// strictly against `self.tokens`. Never emits an out-of-vocabulary token.
    pub fn tokenize_phrase(&self, phrase: &str) -> Result<PhraseValidation, VocabError> {
        let lowered = to_lower_tr(phrase);
        let words: Vec<&str> = lowered
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        if words.is_empty() {
            return Err(VocabError::EmptyPhrase);
        }

        let uses_sp_prefix = self.tokens.iter().any(|t| t.starts_with('▁'));
        let mut out = Vec::new();
        let mut total_chars = 0usize;

        for word in words {
            total_chars += word.chars().count();
            let piece = if uses_sp_prefix {
                format!("▁{word}")
            } else {
                word.to_owned()
            };
            let chars: Vec<char> = piece.chars().collect();
            let mut idx = 0usize;
            while idx < chars.len() {
                let max_end = (idx + self.max_token_chars).min(chars.len());
                let mut matched = None;
                for end in (idx + 1..=max_end).rev() {
                    let cand: String = chars[idx..end].iter().collect();
                    if self.tokens.contains(&cand) {
                        matched = Some((cand, end));
                        break;
                    }
                }
                match matched {
                    Some((tok, next)) => {
                        out.push(tok);
                        idx = next;
                    }
                    None => {
                        let bad: String = chars[idx..idx + 1].iter().collect();
                        return Err(VocabError::OutOfVocabulary(bad));
                    }
                }
            }
        }

        Ok(PhraseValidation {
            tokens: out,
            short_warning: total_chars < 6,
        })
    }

    /// Formats a sherpa-onnx `keywords.txt` line (`<tokens...> :boost #threshold @phrase`).
    pub fn format_keyword_line(
        &self,
        phrase: &str,
        boost: f32,
        threshold: f32,
    ) -> Result<String, VocabError> {
        let valid = self.tokenize_phrase(phrase)?;
        Ok(format!(
            "{} :{boost:.2} #{threshold:.2} @{}",
            valid.tokens.join(" "),
            phrase.trim()
        ))
    }
}

/// Pronunciation aliases automatically added alongside default Turkish/English phrases.
/// Turkish ASR (`seda-tiny`) frequently transcribes "Ultron" phonetically as `altron`, `ultran`,
/// `oltron`, `ultıron`, `ultro`, `ulton`, etc.
pub fn pronunciation_aliases(phrase: &str) -> Vec<String> {
    let folded = ultron_core::text::fold_tr(phrase);
    let mut out = vec![phrase.trim().to_owned()];
    if folded.contains("ultron") {
        for variant in [
            "altron", "ultran", "altran", "oltron", "oltran", "ultiron", "altiron", "ulturan",
            "ultro", "ulton", "utron",
        ] {
            let alt = folded.replace("ultron", variant);
            if alt != folded && !out.contains(&alt) {
                out.push(alt);
            }
        }
    }
    if folded.starts_with("hey ") {
        let alt = folded.replacen("hey ", "ey ", 1);
        if !out.contains(&alt) {
            out.push(alt);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_TOKENS: &str = "\
<blk> 0
▁ul 1
tron 2
▁hey 3
▁uyan 4
a 5
l 6
▁a 7
";

    #[test]
    fn tokenizes_valid_phrases_and_flags_short_ones() {
        let vocab = Vocabulary::from_tokens_txt(SAMPLE_TOKENS);
        let res = vocab.tokenize_phrase("Hey Ultron").unwrap();
        assert_eq!(res.tokens, vec!["▁hey", "▁ul", "tron"]);
        assert!(!res.short_warning);

        let short = vocab.tokenize_phrase("al").unwrap();
        assert!(short.short_warning);
    }

    #[test]
    fn rejects_out_of_vocabulary_characters_before_sherpa() {
        let vocab = Vocabulary::from_tokens_txt(SAMPLE_TOKENS);
        assert_eq!(
            vocab.tokenize_phrase("Ultron 🚀"),
            Ok(PhraseValidation {
                tokens: vec!["▁ul".to_owned(), "tron".to_owned()],
                short_warning: false,
            })
        );
        assert_eq!(
            vocab.tokenize_phrase("xyz"),
            Err(VocabError::OutOfVocabulary("▁".to_owned()))
        );
    }

    #[test]
    fn generates_pronunciation_aliases_for_ultron() {
        let aliases = pronunciation_aliases("Hey Ultron");
        assert!(aliases.iter().any(|a| a == "hey altron"));
    }
}
