//! The preview the settings window asks for: the real orb shows one state for a few seconds,
//! with made-up sound levels and a sample caption where the state has them, and then returns
//! to what is really going on.

use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, WebviewWindow};
use tokio::time::MissedTickBehavior;
use ultron_core::settings::UiLanguage;
use ultron_core::{OrbLevels, OrbState};

use super::{CAPTION_EVENT, Caption, LEVELS_EVENT, Orb, Speaker};
use crate::i18n::{self, Text};
use crate::ipc::{self, Command, IpcError};
use crate::overlay::stage;
use crate::settings;

/// How long a preview stays up when nothing ends it earlier.
const DURATION: Duration = Duration::from_secs(6);
/// About 30 level updates a second, as the stage expects.
const LEVELS_INTERVAL: Duration = Duration::from_millis(33);

/// Frontend command: shows `state` on the orb for a few seconds; `null` ends the preview at
/// once. A newer preview replaces an older one. Settings window only.
#[tauri::command]
pub fn orb_preview(
    window: WebviewWindow,
    app: AppHandle,
    state: Option<String>,
) -> Result<(), IpcError> {
    ipc::guard(&window, Command::OrbPreview)?;
    match state {
        Some(name) => {
            let state = name
                .parse::<OrbState>()
                .map_err(|error| IpcError::invalid(error.to_string()))?;
            start(&app, state);
        }
        None => finish(&app, None),
    }
    Ok(())
}

fn start(app: &AppHandle, state: OrbState) {
    crate::overlay::summon(app);
    let caption = sample_caption(settings::language(app), state);
    let (preview, caption_changed) = super::update(app, |inner| {
        inner.preview = Some(state);
        inner.previews += 1;
        let before = std::mem::replace(&mut inner.preview_caption, caption);
        // Either there is a new caption to show or an old one to take away.
        (
            inner.previews,
            before.is_some() || inner.preview_caption.is_some(),
        )
    });
    if caption_changed {
        super::on_main_thread(app, announce_caption);
    }
    tracing::debug!(%state, "orb preview started");

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        animate(&app, state, preview).await;
        finish(&app, Some(preview));
    });
}

/// Ends any running preview at once. Called when the settings window closes.
pub fn stop(app: &AppHandle) {
    finish(app, None);
}

/// Ends the preview numbered `preview` if it is still the one that is running; `None` ends
/// whichever is running.
fn finish(app: &AppHandle, preview: Option<u64>) {
    let ended = super::update(app, |inner| {
        let running = inner.preview.is_some() && preview.is_none_or(|n| n == inner.previews);
        if !running {
            return None;
        }
        inner.preview = None;
        // The task of the preview that just ended sees another number and stops.
        inner.previews += 1;
        Some(inner.preview_caption.take().is_some())
    });
    if let Some(had_caption) = ended {
        if had_caption {
            super::on_main_thread(app, announce_caption);
        }
        crate::overlay::release(app);
        tracing::debug!("orb preview ended");
    }
}

/// Waits out the preview, sending levels meanwhile if the state has any. Returns early when the
/// preview was ended or replaced.
async fn animate(app: &AppHandle, state: OrbState, preview: u64) {
    if !has_levels(state) {
        // If the preview is replaced meanwhile, `finish` finds another number and does nothing.
        tokio::time::sleep(DURATION).await;
        return;
    }
    let started = Instant::now();
    let mut tick = tokio::time::interval(LEVELS_INTERVAL);
    // The levels are a function of time, so a late tick has nothing to catch up on.
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let elapsed = started.elapsed();
        if elapsed >= DURATION || app.state::<Orb>().lock().previews != preview {
            return;
        }
        ipc::emit_to(
            app,
            stage::LABEL,
            LEVELS_EVENT,
            preview_levels(state, elapsed.as_secs_f32()),
        );
    }
}

/// Sends the preview's caption as it is right now: the sample line, or `null` to clear it.
/// Runs on the main thread, so the stage hears these in the order the previews changed.
fn announce_caption(app: &AppHandle) {
    let caption = app.state::<Orb>().lock().preview_caption.clone();
    ipc::emit_to(app, stage::LABEL, CAPTION_EVENT, caption);
}

/// States that come with sound.
fn has_levels(state: OrbState) -> bool {
    matches!(state, OrbState::Listening | OrbState::Speaking)
}

/// The line shown under the orb during a preview: what a user might say while the orb listens,
/// what the assistant might answer while it speaks. Not final, so the stage keeps it up until
/// the preview clears it.
fn sample_caption(language: UiLanguage, state: OrbState) -> Option<Caption> {
    let (role, key) = match state {
        OrbState::Listening => (Speaker::User, Text::PreviewUserLine),
        OrbState::Speaking => (Speaker::Assistant, Text::PreviewAssistantLine),
        _ => return None,
    };
    Some(Caption {
        role,
        text: i18n::text(language, key),
        is_final: false,
    })
}

/// Made-up sound levels `seconds` into a preview: the microphone moves while the orb listens,
/// the assistant's voice and its three bands move while it speaks. The same moment always gives
/// the same levels.
pub fn preview_levels(state: OrbState, seconds: f32) -> OrbLevels {
    let levels = match state {
        OrbState::Listening => OrbLevels {
            mic: speech(seconds, 0.0),
            ..OrbLevels::default()
        },
        OrbState::Speaking => {
            let voice = speech(seconds, 1.3);
            OrbLevels {
                mic: 0.0,
                voice,
                bands: [
                    voice * wave(seconds, 1.1, 0.0, 0.55, 1.0),
                    voice * wave(seconds, 2.3, 2.1, 0.35, 0.95),
                    voice * wave(seconds, 4.7, 4.2, 0.15, 0.8),
                ],
            }
        }
        _ => OrbLevels::default(),
    };
    levels.clamped()
}

/// A level that rises and falls like somebody talking: syllables inside phrases, never quite
/// silent.
fn speech(seconds: f32, phase: f32) -> f32 {
    let syllables = wave(seconds, 3.1, phase, 0.0, 1.0);
    let phrases = wave(seconds, 0.45, phase * 0.5, 0.35, 1.0);
    0.12 + 0.88 * syllables * phrases
}

/// A sine of `hertz` cycles a second, scaled to swing between `low` and `high`.
fn wave(seconds: f32, hertz: f32, phase: f32, low: f32, high: f32) -> f32 {
    let unit = 0.5 + 0.5 * (TAU * hertz * seconds + phase).sin();
    low + (high - low) * unit
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every moment a preview can ask for, at the rate the levels are sent.
    fn moments() -> impl Iterator<Item = f32> {
        let steps = (DURATION.as_millis() / LEVELS_INTERVAL.as_millis()) as u16 + 2;
        (0..steps).map(|step| f32::from(step) * LEVELS_INTERVAL.as_secs_f32())
    }

    fn all_levels(levels: OrbLevels) -> [f32; 5] {
        [
            levels.mic,
            levels.voice,
            levels.bands[0],
            levels.bands[1],
            levels.bands[2],
        ]
    }

    fn swing(values: impl Iterator<Item = f32>) -> f32 {
        let (low, high) = values.fold((f32::MAX, f32::MIN), |(low, high), value| {
            (low.min(value), high.max(value))
        });
        high - low
    }

    #[test]
    fn levels_stay_between_zero_and_one_in_every_state() {
        for state in OrbState::ALL {
            for seconds in moments() {
                for level in all_levels(preview_levels(state, seconds)) {
                    assert!(
                        level.is_finite() && (0.0..=1.0).contains(&level),
                        "{state} at {seconds} s gave {level}"
                    );
                }
            }
        }
    }

    #[test]
    fn levels_survive_nonsense_times() {
        for seconds in [-5.0, f32::MAX, f32::INFINITY, f32::NAN] {
            for state in OrbState::ALL {
                for level in all_levels(preview_levels(state, seconds)) {
                    assert!(
                        (0.0..=1.0).contains(&level),
                        "{state} at {seconds} s gave {level}"
                    );
                }
            }
        }
    }

    #[test]
    fn listening_moves_the_microphone_only() {
        assert!(swing(moments().map(|t| preview_levels(OrbState::Listening, t).mic)) > 0.5);
        for seconds in moments() {
            let levels = preview_levels(OrbState::Listening, seconds);
            assert_eq!((levels.voice, levels.bands), (0.0, [0.0; 3]));
        }
    }

    #[test]
    fn speaking_moves_the_voice_and_its_bands_only() {
        assert!(swing(moments().map(|t| preview_levels(OrbState::Speaking, t).voice)) > 0.5);
        for band in 0..3 {
            let values = moments().map(|t| preview_levels(OrbState::Speaking, t).bands[band]);
            assert!(swing(values) > 0.2, "band {band} hardly moves");
        }
        for seconds in moments() {
            let levels = preview_levels(OrbState::Speaking, seconds);
            assert_eq!(levels.mic, 0.0);
            // A band is a part of the voice, never louder than the whole.
            assert!(levels.bands.iter().all(|band| *band <= levels.voice));
        }
    }

    #[test]
    fn the_other_states_are_silent() {
        for state in OrbState::ALL {
            if has_levels(state) {
                continue;
            }
            for seconds in moments() {
                assert_eq!(preview_levels(state, seconds), OrbLevels::default());
            }
        }
    }

    #[test]
    fn the_same_moment_gives_the_same_levels() {
        for seconds in moments() {
            assert_eq!(
                preview_levels(OrbState::Speaking, seconds),
                preview_levels(OrbState::Speaking, seconds)
            );
        }
    }

    #[test]
    fn only_states_with_sound_get_a_sample_caption() {
        for language in [UiLanguage::Tr, UiLanguage::En] {
            for state in OrbState::ALL {
                let caption = sample_caption(language, state);
                assert_eq!(caption.is_some(), has_levels(state), "{state}");
                if let Some(caption) = caption {
                    assert!(!caption.text.is_empty());
                    assert!(!caption.is_final);
                }
            }
            assert_eq!(
                sample_caption(language, OrbState::Listening).map(|c| c.role),
                Some(Speaker::User)
            );
            assert_eq!(
                sample_caption(language, OrbState::Speaking).map(|c| c.role),
                Some(Speaker::Assistant)
            );
        }
    }
}
