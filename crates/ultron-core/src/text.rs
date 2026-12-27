//! Turkish-aware text folding, normalization, and fuzzy matching.
//!
//! Standard Unicode `to_lowercase()` turns ASCII `I` into `i` instead of Turkish `ı`, and misses
//! diacritic-insensitive matches people expect when searching apps, history, or matching wake
//! phrases ("ultron uyan", "ıstanbul" vs "istanbul", "çalışma" vs "calisma").

/// Turkish-aware lowercase (`İ` -> `i`, `I` -> `ı`, `Ç` -> `ç`, `Ğ` -> `ğ`, `Ö` -> `ö`, `Ş` -> `ş`, `Ü` -> `ü`).
pub fn to_lower_tr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            'I' => out.push('ı'),
            'İ' => out.push('i'),
            // Combining dot above that sometimes follows `i` after NFD decomposition.
            '\u{0307}' => {}
            other => {
                for lower in other.to_lowercase() {
                    if lower != '\u{0307}' {
                        out.push(lower);
                    }
                }
            }
        }
    }
    out
}

/// Folds Turkish letters and diacritics to plain ASCII lowercase and collapses whitespace.
/// Ideal for fuzzy matching app names, wake phrases, and search queries.
pub fn fold_tr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in to_lower_tr(input).chars() {
        let mapped = match ch {
            'ç' => 'c',
            'ğ' => 'g',
            'ı' => 'i',
            'ö' => 'o',
            'ş' => 's',
            'ü' => 'u',
            'â' => 'a',
            'î' => 'i',
            'û' => 'u',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        };
        if mapped == ' ' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(mapped);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Levenshtein edit distance in Unicode scalar values.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.is_empty() {
        return b_chars.len();
    }
    if b_chars.is_empty() {
        return a_chars.len();
    }
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0; b_chars.len() + 1];
    for (i, &ca) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b_chars.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_chars.len()]
}

/// Similarity score in `0.0..=1.0` after Turkish folding (1.0 = exact folded match).
pub fn fuzzy_similarity(a: &str, b: &str) -> f32 {
    let fa = fold_tr(a);
    let fb = fold_tr(b);
    if fa.is_empty() && fb.is_empty() {
        return 1.0;
    }
    let max_len = fa.chars().count().max(fb.chars().count());
    if max_len == 0 {
        return 0.0;
    }
    let dist = edit_distance(&fa, &fb);
    (1.0 - (dist as f32 / max_len as f32)).clamp(0.0, 1.0)
}

/// Checks whether `transcript` contains `phrase` (possibly with minor ASR typos) after Turkish
/// folding, returning the best window similarity in `0.0..=1.0`.
pub fn fuzzy_contains_score(transcript: &str, phrase: &str) -> f32 {
    let hay = fold_tr(transcript);
    let needle = fold_tr(phrase);
    if needle.is_empty() || hay.is_empty() {
        return 0.0;
    }
    if hay.contains(&needle) {
        return 1.0;
    }
    let hay_words: Vec<&str> = hay.split_whitespace().collect();
    let needle_words: Vec<&str> = needle.split_whitespace().collect();
    if hay_words.is_empty() || needle_words.is_empty() {
        return 0.0;
    }

    let mut best = 0.0f32;
    let target_len = needle_words.len();
    for window_len in target_len.saturating_sub(1).max(1)..=(target_len + 1).min(hay_words.len()) {
        for window in hay_words.windows(window_len) {
            let candidate = window.join(" ");
            let score = fuzzy_similarity(&candidate, &needle);
            if score > best {
                best = score;
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turkish_lowercase_handles_dotted_and_dotless_i() {
        assert_eq!(to_lower_tr("İSTANBUL"), "istanbul");
        assert_eq!(to_lower_tr("IŞIK"), "ışık");
        assert_eq!(to_lower_tr("ÇĞÖŞÜ"), "çğöşü");
    }

    #[test]
    fn fold_tr_normalizes_diacritics_and_punctuation() {
        assert_eq!(fold_tr("  Hey, Ultron!  Uyan... "), "hey ultron uyan");
        assert_eq!(
            fold_tr("İstanbul'da Şeker Öğünü"),
            "istanbul da seker ogunu"
        );
        assert_eq!(fold_tr("IŞIK"), "isik");
    }

    #[test]
    fn fuzzy_contains_detects_wake_phrase_with_asr_typo() {
        assert_eq!(
            fuzzy_contains_score("Hey Ultron saat kaç", "Hey Ultron"),
            1.0
        );
        let typo = fuzzy_contains_score("hey ultran uyan", "Hey Ultron");
        assert!(typo >= 0.85, "got {typo}");
        let unrelated = fuzzy_contains_score("bugün hava çok güzel", "Ultron uyan");
        assert!(unrelated < 0.5, "got {unrelated}");
    }
}
