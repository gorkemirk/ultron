//! Turkish text normalizer for TTS engines (Supertonic 3, Windows SAPI "Tolga").
//!
//! Converts integers, decimals, percentages (`%30`), currencies (`150 TL`, `$25`, `€10`),
//! times (`14:30`), and dates (`26.12.2026`) into natural spoken Turkish words.

const ONES: [&str; 10] = [
    "", "bir", "iki", "üç", "dört", "beş", "altı", "yedi", "sekiz", "dokuz",
];
const TENS: [&str; 10] = [
    "", "on", "yirmi", "otuz", "kırk", "elli", "altmış", "yetmiş", "seksen", "doksan",
];
const MONTHS_TR: [&str; 12] = [
    "ocak", "şubat", "mart", "nisan", "mayıs", "haziran", "temmuz", "ağustos", "eylül", "ekim",
    "kasım", "aralık",
];

/// Converts a non-negative integer up to `999_999_999_999` into spoken Turkish words.
pub fn number_to_turkish(n: u64) -> String {
    if n == 0 {
        return "sıfır".to_owned();
    }
    let scales = [
        (1_000_000_000u64, "milyar"),
        (1_000_000u64, "milyon"),
        (1_000u64, "bin"),
    ];
    let mut rem = n;
    let mut parts: Vec<String> = Vec::new();
    for (unit, name) in scales {
        if rem >= unit {
            let q = rem / unit;
            rem %= unit;
            if unit == 1_000 && q == 1 {
                // Turkish says "bin", never "bir bin".
                parts.push(name.to_owned());
            } else {
                parts.push(below_thousand(q));
                parts.push(name.to_owned());
            }
        }
    }
    if rem > 0 {
        parts.push(below_thousand(rem));
    }
    parts.join(" ")
}

fn below_thousand(n: u64) -> String {
    let mut parts = Vec::new();
    let h = (n / 100) as usize;
    let t = ((n % 100) / 10) as usize;
    let o = (n % 10) as usize;
    if h == 1 {
        parts.push("yüz");
    } else if h > 1 {
        parts.push(ONES[h]);
        parts.push("yüz");
    }
    if t > 0 {
        parts.push(TENS[t]);
    }
    if o > 0 {
        parts.push(ONES[o]);
    }
    parts.join(" ")
}

/// Normalizes Turkish text for natural speech synthesis.
pub fn normalize_turkish_tts(input: &str) -> String {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0usize;

    while i < tokens.len() {
        let raw = tokens[i];
        let (core, punct) = split_trailing_punct(raw);

        // Currency prefix: $25, €10, ₺150
        if let Some(rest) = core.strip_prefix('$')
            && let Some(spoken) = speak_decimal(rest)
        {
            out.push(format!("{spoken} dolar{punct}"));
            i += 1;
            continue;
        }
        if let Some(rest) = core.strip_prefix('€')
            && let Some(spoken) = speak_decimal(rest)
        {
            out.push(format!("{spoken} euro{punct}"));
            i += 1;
            continue;
        }
        if let Some(rest) = core.strip_prefix('₺')
            && let Some(spoken) = speak_decimal(rest)
        {
            out.push(format!("{spoken} Türk lirası{punct}"));
            i += 1;
            continue;
        }
        // Percentage: %30 or 30%
        if let Some(rest) = core.strip_prefix('%')
            && let Some(spoken) = speak_decimal(rest)
        {
            out.push(format!("yüzde {spoken}{punct}"));
            i += 1;
            continue;
        }
        if let Some(rest) = core.strip_suffix('%')
            && let Some(spoken) = speak_decimal(rest)
        {
            out.push(format!("yüzde {spoken}{punct}"));
            i += 1;
            continue;
        }
        // Date DD.MM.YYYY
        if let Some(date_spoken) = speak_date(core) {
            out.push(format!("{date_spoken}{punct}"));
            i += 1;
            continue;
        }
        // Time HH:MM
        if let Some(time_spoken) = speak_time(core) {
            out.push(format!("{time_spoken}{punct}"));
            i += 1;
            continue;
        }
        // Number followed by TL / USD / EUR
        if let Some(spoken) = speak_decimal(core) {
            if let Some(&next_raw) = tokens.get(i + 1) {
                let (next_core, next_punct) = split_trailing_punct(next_raw);
                if next_core.eq_ignore_ascii_case("TL") {
                    out.push(format!("{spoken} Türk lirası{next_punct}"));
                    i += 2;
                    continue;
                }
                if next_core.eq_ignore_ascii_case("USD") {
                    out.push(format!("{spoken} dolar{next_punct}"));
                    i += 2;
                    continue;
                }
                if next_core.eq_ignore_ascii_case("EUR") {
                    out.push(format!("{spoken} euro{next_punct}"));
                    i += 2;
                    continue;
                }
            }
            out.push(format!("{spoken}{punct}"));
            i += 1;
            continue;
        }

        out.push(raw.to_owned());
        i += 1;
    }

    out.join(" ")
}

fn split_trailing_punct(token: &str) -> (&str, &str) {
    let trimmed = token.trim_end_matches(['.', ',', '!', '?', ';', ':']);
    let punct = &token[trimmed.len()..];
    (trimmed, punct)
}

fn speak_decimal(raw: &str) -> Option<String> {
    if let Ok(n) = raw.parse::<u64>() {
        return Some(number_to_turkish(n));
    }
    let sep = if raw.contains(',') {
        ','
    } else if raw.contains('.') {
        '.'
    } else {
        return None;
    };
    let (a, b) = raw.split_once(sep)?;
    if a.is_empty()
        || b.is_empty()
        || !a.chars().all(|c| c.is_ascii_digit())
        || !b.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let left: u64 = a.parse().ok()?;
    let right: u64 = b.parse().ok()?;
    Some(format!(
        "{} virgül {}",
        number_to_turkish(left),
        number_to_turkish(right)
    ))
}

fn speak_time(raw: &str) -> Option<String> {
    let (h, m) = raw.split_once(':')?;
    if h.len() > 2 || m.len() != 2 {
        return None;
    }
    let hour: u64 = h.parse().ok()?;
    let min: u64 = m.parse().ok()?;
    if hour > 23 || min > 59 {
        return None;
    }
    if min == 0 {
        Some(number_to_turkish(hour))
    } else {
        Some(format!(
            "{} {}",
            number_to_turkish(hour),
            number_to_turkish(min)
        ))
    }
}

fn speak_date(raw: &str) -> Option<String> {
    let mut parts = raw.split('.');
    let d: u64 = parts.next()?.parse().ok()?;
    let m: usize = parts.next()?.parse().ok()?;
    let y: u64 = parts.next()?.parse().ok()?;
    if parts.next().is_some()
        || !(1..=31).contains(&d)
        || !(1..=12).contains(&m)
        || !(1900..=2100).contains(&y)
    {
        return None;
    }
    Some(format!(
        "{} {} {}",
        number_to_turkish(d),
        MONTHS_TR[m - 1],
        number_to_turkish(y)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_numbers_with_turkish_hundred_and_thousand_rules() {
        assert_eq!(number_to_turkish(0), "sıfır");
        assert_eq!(number_to_turkish(100), "yüz");
        assert_eq!(number_to_turkish(1000), "bin");
        assert_eq!(number_to_turkish(1923), "bin dokuz yüz yirmi üç");
        assert_eq!(number_to_turkish(2026), "iki bin yirmi altı");
    }

    #[test]
    fn normalizes_percent_currency_time_and_date() {
        assert_eq!(
            normalize_turkish_tts("Sesi %30 yap, saat 14:30."),
            "Sesi yüzde otuz yap, saat on dört otuz."
        );
        assert_eq!(
            normalize_turkish_tts("Bugün 26.12.2026 ve dolar 35,50 TL."),
            "Bugün yirmi altı aralık iki bin yirmi altı ve dolar otuz beş virgül elli Türk lirası."
        );
        assert_eq!(
            normalize_turkish_tts("Ücret $25."),
            "Ücret yirmi beş dolar."
        );
    }
}
