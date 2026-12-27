//! What the orb shows, and the microphone switch.
//!
//! The main process is the single owner of the orb's state. It is computed from three inputs:
//!
//! - the [`Activity`] flags, which say what is really going on (each subsystem owns its flags);
//! - a preview, which the settings window shows for a few seconds (`preview.rs`);
//! - a state pinned through the control channel (`ultron ctl state <name>`), for tests.
//!
//! Every change goes through [`update`], which recomputes the state and tells the stage and the
//! panel when it differs from what they were last told. A window that has just loaded asks once
//! (`orb_state`) and follows the `orb:state` events from then on.
//!
//! Locking rule: the mutex is never held while calling into Tauri. Events are sent from the
//! main thread by tasks that read the state when they run, so whatever order threads make their
//! changes in, the last thing a window hears is the current state.

pub mod preview;

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use ultron_core::{Activity, OrbState};

use crate::ipc::{self, Command, IpcError};
use crate::overlay::stage;
use crate::{panel, tray};

/// Payload: the new `OrbState` as its snake_case name. Sent to the stage and the panel.
pub const STATE_EVENT: &str = "orb:state";
/// Payload: `true` while the mouse is over the orb's core. Sent to the stage.
pub const HOVER_EVENT: &str = "orb:hover";
/// Payload: `OrbLevels`. Sent to the stage about 30 times a second while there is sound to show.
pub const LEVELS_EVENT: &str = "orb:levels";
/// Payload: whether the microphone is switched off. Sent to every window.
pub const MUTE_EVENT: &str = "mute:changed";
/// Payload: a `Caption`, or `null` to clear it. Sent to the stage.
pub const CAPTION_EVENT: &str = "stage:caption";

/// How long the orb shows an error before it returns to what is going on.
#[allow(dead_code)]
const ERROR_FLASH: Duration = Duration::from_millis(2500);

/// Managed state.
#[derive(Default)]
pub struct Orb(Mutex<Inner>);

#[derive(Debug, Default)]
struct Inner {
    activity: Activity,
    /// What the settings window asked to see for a few seconds.
    preview: Option<OrbState>,
    /// What `ultron ctl state <name>` pinned.
    ctl: Option<OrbState>,
    /// What the windows were last told.
    shown: OrbState,
    /// Counts error flashes, so that an older flash does not end a newer one early.
    #[allow(dead_code)]
    error_flashes: u64,
    /// Counts previews started and ended, so that the task of an older one notices it is over.
    previews: u64,
    /// The sample caption the running preview put on the stage.
    preview_caption: Option<Caption>,
}

impl Orb {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A line of the conversation under the orb. Mirrors `Caption` in `src/lib/ipc/stage.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Caption {
    pub role: Speaker,
    /// Everything said in this turn so far.
    pub text: String,
    /// False while the turn is still being spoken or recognised.
    #[serde(rename = "final")]
    pub is_final: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    User,
    Assistant,
}

/// What the orb shows: a state pinned through the control channel, else a preview from the
/// settings window, else what is really going on.
fn resolve(activity: Activity, preview: Option<OrbState>, ctl: Option<OrbState>) -> OrbState {
    ctl.or(preview).unwrap_or_else(|| activity.orb_state())
}

/// The one way the orb's inputs change: applies `change`, recomputes what the orb shows and,
/// when that differs from what the windows were last told, tells them.
fn update<R>(app: &AppHandle, change: impl FnOnce(&mut Inner) -> R) -> R {
    let orb = app.state::<Orb>();
    let (result, changed) = {
        let mut inner = orb.lock();
        let result = change(&mut inner);
        let next = resolve(inner.activity, inner.preview, inner.ctl);
        let previous = std::mem::replace(&mut inner.shown, next);
        (result, (previous != next).then_some((previous, next)))
    };
    if let Some((previous, next)) = changed {
        tracing::debug!(%previous, %next, "orb state changed");
        on_main_thread(app, announce_state);
    }
    result
}

/// Runs `task` on the main thread: at once when already there, otherwise as soon as the event
/// loop gets to it. Never waits.
fn on_main_thread(app: &AppHandle, task: fn(&AppHandle)) {
    let handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || task(&handle)) {
        tracing::warn!(%error, "could not reach the main thread to send an event");
    }
}

fn announce_state(app: &AppHandle) {
    let state = state(app);
    ipc::emit_to(app, stage::LABEL, STATE_EVENT, state);
    ipc::emit_to(app, panel::LABEL, STATE_EVENT, state);
}

fn announce_mute(app: &AppHandle) {
    ipc::emit_all(app, MUTE_EVENT, muted(app));
    tray::refresh(app);
    if muted(app) {
        // "Microphone off" has to hold for a conversation too.
        crate::voice::stop(app);
    }
    crate::speech::sync_with_settings(app);
}

/// The state the windows draw right now.
pub fn state(app: &AppHandle) -> OrbState {
    app.state::<Orb>().lock().shown
}

/// Changes what the assistant is doing. Each subsystem sets and clears only its own flags.
pub fn update_activity(app: &AppHandle, change: impl FnOnce(&mut Activity)) {
    update(app, |inner| change(&mut inner.activity));
}

/// Whether the microphone is switched off on purpose.
pub fn muted(app: &AppHandle) -> bool {
    app.state::<Orb>().lock().activity.muted
}

/// Whether a conversation is currently open (listening, thinking, or speaking).
pub fn is_listening(app: &AppHandle) -> bool {
    let activity = app.state::<Orb>().lock().activity;
    activity.listening || activity.thinking || activity.speaking
}

/// Switches the microphone off or on, from wherever the user did it (a window, the tray). Every
/// window hears about a change, and the tray's check mark follows. Returns the new value.
///
/// The switch is not saved: the app starts with the microphone on.
pub fn set_muted(app: &AppHandle, muted: bool) -> bool {
    let mut changed = false;
    update_activity(app, |activity| {
        changed = activity.muted != muted;
        activity.muted = muted;
    });
    if changed {
        tracing::info!(muted, "microphone switch changed");
        on_main_thread(app, announce_mute);
    }
    muted
}

/// Shows the error state for a moment. For failures the user should notice but that have no
/// better place to be reported.
#[allow(dead_code)]
pub fn flash_error(app: &AppHandle) {
    let flash = update(app, |inner| {
        inner.activity.error = true;
        inner.error_flashes += 1;
        inner.error_flashes
    });
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(ERROR_FLASH).await;
        update(&app, |inner| {
            // A newer flash keeps the error up until its own time is over.
            if inner.error_flashes == flash {
                inner.activity.error = false;
            }
        });
    });
}

/// Pins the orb to a state (`ultron ctl state <name>`), or lets it follow the app again (`None`).
pub fn set_ctl_override(app: &AppHandle, state: Option<OrbState>) {
    update(app, |inner| inner.ctl = state);
    match state {
        Some(state) => tracing::info!(%state, "orb state pinned through the control channel"),
        None => tracing::info!("orb state follows the app again"),
    }
}

/// The state pinned through the control channel, if any.
pub fn ctl_override(app: &AppHandle) -> Option<OrbState> {
    app.state::<Orb>().lock().ctl
}

/// Tells the stage whether the mouse is over the orb's core.
pub fn set_hover(app: &AppHandle, hovering: bool) {
    ipc::emit_to(app, stage::LABEL, HOVER_EVENT, hovering);
}

/// Frontend command: the state to draw right now. Any window.
#[tauri::command]
pub fn orb_state(window: WebviewWindow, app: AppHandle) -> Result<OrbState, IpcError> {
    ipc::guard(&window, Command::OrbState)?;
    Ok(state(&app))
}

/// Frontend command: whether the microphone is switched off on purpose. Any window.
#[tauri::command]
pub fn mute_get(window: WebviewWindow, app: AppHandle) -> Result<bool, IpcError> {
    ipc::guard(&window, Command::MuteGet)?;
    Ok(muted(&app))
}

/// Frontend command: switches the microphone off or on and returns the new value. Panel and
/// settings windows.
#[tauri::command]
pub fn mute_set(window: WebviewWindow, app: AppHandle, muted: bool) -> Result<bool, IpcError> {
    ipc::guard(&window, Command::MuteSet)?;
    Ok(set_muted(&app, muted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_overrides_the_orb_shows_what_is_going_on() {
        assert_eq!(resolve(Activity::default(), None, None), OrbState::Idle);
        let thinking = Activity {
            thinking: true,
            ..Activity::default()
        };
        assert_eq!(resolve(thinking, None, None), OrbState::Thinking);
    }

    #[test]
    fn a_preview_hides_what_is_going_on() {
        let muted = Activity {
            muted: true,
            ..Activity::default()
        };
        assert_eq!(
            resolve(muted, Some(OrbState::Speaking), None),
            OrbState::Speaking
        );
        // Even an idle preview: the settings window asked to see exactly that.
        let listening = Activity {
            listening: true,
            ..Activity::default()
        };
        assert_eq!(
            resolve(listening, Some(OrbState::Idle), None),
            OrbState::Idle
        );
    }

    #[test]
    fn a_pinned_state_beats_everything() {
        let failing = Activity {
            error: true,
            ..Activity::default()
        };
        for pinned in OrbState::ALL {
            assert_eq!(
                resolve(failing, Some(OrbState::Speaking), Some(pinned)),
                pinned
            );
        }
    }

    #[test]
    fn nothing_is_shown_before_anything_happened() {
        let inner = Inner::default();
        assert_eq!(inner.shown, OrbState::Idle);
        assert_eq!(
            resolve(inner.activity, inner.preview, inner.ctl),
            inner.shown
        );
    }

    #[test]
    fn a_caption_serializes_the_way_the_stage_expects() {
        let caption = Caption {
            role: Speaker::Assistant,
            text: "Merhaba".to_owned(),
            is_final: false,
        };
        assert_eq!(
            serde_json::to_value(&caption).unwrap(),
            serde_json::json!({ "role": "assistant", "text": "Merhaba", "final": false })
        );
        assert_eq!(
            serde_json::to_value(Speaker::User).unwrap(),
            serde_json::json!("user")
        );
        // Clearing the caption is a plain `null`.
        assert_eq!(
            serde_json::to_value(None::<Caption>).unwrap(),
            serde_json::Value::Null
        );
    }
}
