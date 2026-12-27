//! The local way to talk: the speech worker recognises what is said, any connected brain
//! answers, the stage reads the answer with a Windows voice.

use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::AppHandle;
use ultron_core::settings::UiLanguage;
use ultron_core::text::fold_tr;

use super::{
    Speaker, Transport, VOICE_SPEAK_LOCAL_EVENT, fail, send_levels, show_caption, stop_with, with,
    with_session,
};
use crate::overlay::stage;
use crate::{app_tools, brain, ipc, orb, settings, speech};
use ultron_core::OrbLevels;

/// The voice reports when it is done. If that never comes, listening goes on after this.
const LONGEST_SPEECH: Duration = Duration::from_secs(60);
const CAPTION_CHARS: usize = 420;
const SPOKEN_CHARS: usize = 900;

#[derive(Clone, Serialize)]
struct Speak {
    text: String,
    lang: &'static str,
    seq: u64,
}

/// Whether the worker's recognition is what the user is talking to right now.
fn listening(app: &AppHandle) -> bool {
    with(app, |s| s.transport == Transport::Local && !s.busy).unwrap_or(false)
}

pub fn on_level(app: &AppHandle, rms: f32) {
    if listening(app) {
        send_levels(
            app,
            OrbLevels {
                mic: rms,
                ..OrbLevels::default()
            },
        );
    }
}

pub fn on_partial(app: &AppHandle, text: String) {
    if text.trim().is_empty() || !listening(app) {
        return;
    }
    with(app, |s| {
        s.last_activity = Instant::now();
        s.last_words = Instant::now();
    });
    show_caption(app, Speaker::User, text.trim().to_owned(), false);
}

pub fn on_final(app: &AppHandle, text: String) {
    let text = text.trim().to_owned();
    if text.chars().count() < 2 {
        return;
    }
    let number = with(app, |s| {
        if s.transport != Transport::Local || s.busy {
            return None;
        }
        s.busy = true;
        s.last_activity = Instant::now();
        s.last_words = Instant::now();
        Some(s.number)
    })
    .flatten();
    let Some(number) = number else {
        return;
    };
    // Otherwise it would hear Ultron's own voice.
    speech::set_paused(app, true);
    show_caption(app, Speaker::User, text.clone(), true);
    if wants_to_be_alone(&text) {
        app_tools::hide(app, Duration::from_millis(300));
        return;
    }
    orb::update_activity(app, |a| {
        a.listening = false;
        a.thinking = true;
    });

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let answer = brain::answer(&app, &text, brain::Kind::Spoken).await;
        if with_session(&app, number, |_| ()).is_none() {
            return;
        }
        match answer {
            Ok(answer) => say(&app, number, &answer),
            // The brain already put it into words for the user.
            Err(problem) => stop_with(&app, problem),
        }
    });
}

fn say(app: &AppHandle, number: u64, answer: &str) {
    let shown = plain(answer, CAPTION_CHARS);
    if shown.is_empty() {
        listen_again(app, number);
        return;
    }
    let Some(speech) = with_session(app, number, |s| {
        s.speech += 1;
        s.last_activity = Instant::now();
        s.last_words = Instant::now();
        s.speech
    }) else {
        return;
    };
    orb::update_activity(app, |a| {
        a.thinking = false;
        a.speaking = true;
    });
    show_caption(app, Speaker::Assistant, shown, true);
    speak(app, answer, speech);

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(LONGEST_SPEECH).await;
        let stuck = with_session(&app, number, |s| s.busy && s.speech == speech);
        if stuck == Some(true) {
            tracing::warn!("the local voice never reported its end");
            listen_again(&app, number);
        }
    });
}

/// Has the stage read `text` aloud. `seq` 0 belongs to no conversation.
pub(super) fn speak(app: &AppHandle, text: &str, seq: u64) {
    let language = settings::language(app);
    ipc::emit_to(
        app,
        stage::LABEL,
        VOICE_SPEAK_LOCAL_EVENT,
        Speak {
            text: speakable(text, language),
            lang: match language {
                UiLanguage::Tr => "tr",
                UiLanguage::En => "en",
            },
            seq,
        },
    );
}

/// The stage finished reading.
pub(super) fn spoken(app: &AppHandle, seq: u64) {
    let number = with(app, |s| {
        (s.transport == Transport::Local && s.busy && seq != 0 && s.speech == seq)
            .then_some(s.number)
    })
    .flatten();
    if let Some(number) = number {
        listen_again(app, number);
    }
}

fn listen_again(app: &AppHandle, number: u64) {
    let back = with_session(app, number, |s| {
        s.busy = false;
        s.last_activity = Instant::now();
        s.last_words = Instant::now();
    });
    if back.is_none() {
        return;
    }
    orb::update_activity(app, |a| {
        a.thinking = false;
        a.speaking = false;
        a.listening = true;
    });
    speech::set_dictation(app, true);
    speech::set_paused(app, false);
}

/// The worker cannot listen (no microphone, no speech model).
pub fn on_worker_problem(app: &AppHandle, why: &str) {
    let number = with(app, |s| {
        (s.transport == Transport::Local).then_some(s.number)
    })
    .flatten();
    if let Some(number) = number {
        fail(app, number, &format!("microphone: {why}"));
    }
}

/// "Go away" has to work at once and without a brain.
pub(super) fn wants_to_be_alone(text: &str) -> bool {
    let folded = fold_tr(text);
    let folded = folded.trim_matches(|c: char| !c.is_alphanumeric());
    matches!(
        folded,
        "gizlen" | "gorusuruz" | "kapan" | "git" | "hide" | "hide yourself" | "goodbye"
    ) || ["kendini gizle", "ekrandan cekil", "arka plana gec"]
        .iter()
        .any(|phrase| folded.contains(phrase))
}

/// Text without Markdown, cut at the end of a sentence if it is too long.
fn plain(raw: &str, limit: usize) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_code = false;
    for line in raw.lines() {
        let line = line.trim();
        if line.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || line.starts_with('|') || line.starts_with("---") {
            continue;
        }
        let line = links_as_words(line)
            .trim_start_matches(['#', '-', '*', '>', '•', ' '])
            .replace("**", "")
            .replace("__", "")
            .replace('`', "");
        if line.is_empty() {
            continue;
        }
        if !out.is_empty() {
            if !out.ends_with(['.', '!', '?', ':', ',', ';']) {
                out.push('.');
            }
            out.push(' ');
        }
        out.push_str(&line);
    }
    if out.chars().count() <= limit {
        return out;
    }
    let cut: String = out.chars().take(limit).collect();
    match cut.rfind(['.', '!', '?']) {
        Some(end) if end > cut.len() / 2 => cut[..=end].to_owned(),
        _ => format!("{cut}…"),
    }
}

/// `[title](address)` becomes `title`.
fn links_as_words(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let Some((title, after)) = rest[open + 1..].split_once("](") else {
            break;
        };
        let Some((_, after)) = after.split_once(')') else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(title);
        rest = after;
    }
    out.push_str(rest);
    out
}

fn speakable(raw: &str, language: UiLanguage) -> String {
    let text: String = plain(raw, SPOKEN_CHARS)
        .split_whitespace()
        .filter(|word| !word.starts_with("http://") && !word.starts_with("https://"))
        .collect::<Vec<_>>()
        .join(" ");
    match language {
        UiLanguage::Tr => ultron_speech::normalize_turkish_tts(&text),
        UiLanguage::En => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_is_not_read_aloud() {
        let raw = "## Hava\n- **Bugün** güneşli\n- Yarın [yağmur](https://x.y)\n\n```\ncode\n```";
        assert_eq!(plain(raw, 400), "Hava. Bugün güneşli. Yarın yağmur");
    }

    #[test]
    fn long_answers_end_with_a_sentence() {
        let raw = "Bir cümle burada bitiyor. İkincisi ise çok daha uzun sürüyor ve kesiliyor";
        assert_eq!(plain(raw, 40), "Bir cümle burada bitiyor.");
    }

    #[test]
    fn saying_goodbye_is_understood() {
        for text in [
            "Kendini gizle.",
            "Görüşürüz!",
            "gizlen",
            "Arka plana geç lütfen",
        ] {
            assert!(wants_to_be_alone(text), "{text}");
        }
        for text in ["Dosyayı gizle", "git log çalıştır", "Chrome'u kapat"] {
            assert!(!wants_to_be_alone(text), "{text}");
        }
    }
}
