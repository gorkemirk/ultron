//! Keeps the overlay out of the way while a full-screen app is in front.
//!
//! A game, a presentation or a full-screen video owns the whole screen; an orb on top of it is
//! at best a nuisance. Anti-cheat software may also distrust an unknown always-on-top
//! transparent window over a game. So the overlay windows are really hidden, not just dimmed.

use std::time::Duration;

use tauri::AppHandle;
use ultron_core::settings::FullscreenBehavior;
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};

use crate::settings;

/// Set to `0` to keep the overlay visible over full-screen apps. For tests only.
pub const SWITCH_ENV: &str = "ULTRON_FULLSCREEN_HIDE";

const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Whether the watcher is switched on for this process.
pub fn enabled() -> bool {
    std::env::var(SWITCH_ENV).map_or(true, |value| value != "0")
}

/// True while Windows reports a full-screen app, a Direct3D full-screen game or presentation
/// mode. This is the same signal Windows uses to hold back its own notifications.
pub fn app_in_front() -> bool {
    // SAFETY: the call takes no input and only writes the returned state.
    match unsafe { SHQueryUserNotificationState() } {
        Ok(state) => {
            state == QUNS_BUSY
                || state == QUNS_RUNNING_D3D_FULL_SCREEN
                || state == QUNS_PRESENTATION_MODE
        }
        // If Windows cannot tell, showing the orb is the less surprising failure.
        Err(_) => false,
    }
}

/// Hides and shows the overlay as full-screen apps come and go (when `overlay.fullscreen` is
/// `Hide`). `hidden` is the state the overlay was created in.
pub fn watch(app: AppHandle, mut hidden: bool) {
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(POLL_INTERVAL);
        loop {
            tick.tick().await;
            let should_hide =
                settings::current(&app).overlay.fullscreen == FullscreenBehavior::Hide;
            let now = should_hide && app_in_front();
            if now != hidden {
                hidden = now;
                if let Err(error) = super::set_hidden_for_fullscreen(&app, hidden) {
                    tracing::warn!(%error, "could not change the overlay's visibility");
                }
            }
        }
    });
}
