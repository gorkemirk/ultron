//! The settings in memory: read before any window exists, then saved and applied in one place.
//!
//! `settings.json` is read once at start-up (`load`). After that the copy in [`SettingsState`]
//! is what every part of the app asks, and [`save`] is the only way it changes: write the file,
//! update the copy, apply what the change means (language, monitor, shortcuts) and tell every
//! window.

use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use ultron_core::settings::UiLanguage;
use ultron_core::{Settings, paths};
use ultron_store::{Origin, SettingsError, SettingsStore};

use crate::ipc::{self, Command, IpcError};
use crate::{hotkey, overlay, panel, settings_window, tray, win32};

/// Payload: the whole `Settings` object, as saved. Sent to every window after a save.
pub const CHANGED_EVENT: &str = "settings:changed";

/// Managed state: the settings in use and the interface language they resolve to.
pub struct SettingsState {
    store: SettingsStore,
    current: Mutex<Current>,
}

#[derive(Debug, Clone)]
struct Current {
    settings: Settings,
    /// `general.language` resolved against Windows' own language.
    language: UiLanguage,
}

impl SettingsState {
    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    /// The language the interface is shown in.
    pub fn language(&self) -> UiLanguage {
        self.lock().language
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Reads `settings.json` from the data directory. Never fails: a missing file means defaults,
/// a broken one is set aside by the store and means defaults as well.
///
/// Runs before the app is built, so the first window and even the start-up message boxes
/// already speak the right language.
pub fn load() -> SettingsState {
    let store = SettingsStore::in_dir(paths::data_dir());
    let (settings, origin) = store.load();
    let language = resolve_language(&settings);

    let path = store.path().display();
    let language_name = language.as_str();
    match origin {
        Origin::File => {
            tracing::info!(%path, language = language_name, "settings read from the file")
        }
        Origin::Defaults => {
            tracing::info!(%path, language = language_name, "no settings file yet: using the defaults");
        }
        Origin::Recovered => tracing::warn!(
            %path,
            language = language_name,
            "the settings file was unusable and has been set aside: using the defaults"
        ),
    }

    SettingsState {
        store,
        current: Mutex::new(Current { settings, language }),
    }
}

fn resolve_language(settings: &Settings) -> UiLanguage {
    let locale = win32::user_locale();
    let language = settings
        .general
        .language
        .resolve(locale.as_deref().unwrap_or_default());
    tracing::debug!(
        setting = ?settings.general.language,
        windows = locale.as_deref().unwrap_or("unknown"),
        resolved = language.as_str(),
        "interface language resolved"
    );
    language
}

/// The settings in use. (The state is managed before the app is built, so it always exists.)
pub fn current(app: &AppHandle) -> Settings {
    app.state::<SettingsState>().settings()
}

/// The language the interface is shown in.
pub fn language(app: &AppHandle) -> UiLanguage {
    app.state::<SettingsState>().language()
}

/// Saves `wanted` (repaired where it is invalid), applies it and tells every window.
/// Returns what was saved.
///
/// The settings window is the only caller today and its command runs on the main thread. A
/// second caller must not run at the same moment as the first: the two would apply their
/// changes in an undefined order.
pub fn save(app: &AppHandle, wanted: &Settings) -> Result<Settings, SettingsError> {
    let state = app.state::<SettingsState>();
    let (previous, now) = {
        // Held across the write so the file and the copy in memory cannot disagree. Nothing in
        // here calls into Tauri.
        let mut current = state.lock();
        let saved = state.store.save(wanted)?;
        let now = Current {
            language: resolve_language(&saved),
            settings: saved,
        };
        (std::mem::replace(&mut *current, now.clone()), now)
    };

    tracing::info!(
        language_changed = previous.language != now.language,
        monitor_changed = previous.settings.overlay.monitor != now.settings.overlay.monitor,
        hotkeys_changed = previous.settings.hotkeys != now.settings.hotkeys,
        fullscreen_changed =
            previous.settings.overlay.fullscreen != now.settings.overlay.fullscreen,
        "settings saved"
    );
    apply(app, &previous, &now);
    ipc::emit_all(app, CHANGED_EVENT, now.settings.clone());
    Ok(now.settings)
}

/// Makes the running app behave as the new settings say.
fn apply(app: &AppHandle, previous: &Current, now: &Current) {
    if previous.language != now.language {
        tracing::info!(
            language = now.language.as_str(),
            "interface language changed"
        );
        tray::refresh(app);
        panel::set_language(app, now.language);
        settings_window::set_language(app, now.language);
    }

    // Only when the setting itself changed: an unrelated save must not undo a move that was
    // made for a test (`ULTRON_MONITOR`, `ultron ctl monitor`).
    let monitor = &now.settings.overlay.monitor;
    if previous.settings.overlay.monitor != *monitor
        && let Err(error) = overlay::follow_settings(app, monitor.as_deref())
    {
        tracing::warn!(error = %format_args!("{error:#}"), "could not move the overlay to the chosen monitor");
    }

    if previous.settings.overlay.always_visible != now.settings.overlay.always_visible {
        overlay::sync_always_visible(app, now.settings.overlay.always_visible);
    }

    // Always: registering what is already registered does nothing, and a shortcut that another
    // program held the last time gets another try.
    hotkey::apply(app, &now.settings.hotkeys);
    crate::speech::sync_with_settings(app);
    if previous.settings.safety.autostart != now.settings.safety.autostart {
        crate::install::sync_autostart(now.settings.safety.autostart);
    }

    // Not applied here yet: `overlay.fullscreen` (the overlay's upkeep takes it over).
    // `overlay.reduce_motion` is the windows' business; they get the event.
}

/// Frontend command: the settings in use. Any window.
#[tauri::command]
pub fn settings_get(window: WebviewWindow, app: AppHandle) -> Result<Settings, IpcError> {
    ipc::guard(&window, Command::SettingsGet)?;
    Ok(current(&app))
}

/// Frontend command: saves the whole settings object and applies it at once. Returns what was
/// saved, which differs from what was sent where a value had to be repaired. Settings window
/// only. Async so `overlay::follow_settings` (which queries monitors) never deadlocks the UI thread.
#[tauri::command]
pub async fn settings_set(
    window: WebviewWindow,
    app: AppHandle,
    settings: serde_json::Value,
) -> Result<Settings, IpcError> {
    ipc::guard(&window, Command::SettingsSet)?;
    // Decoded here rather than by Tauri, so that a malformed object is answered with a proper
    // `invalid` error instead of a bare string.
    let wanted: Settings = serde_json::from_value(settings)
        .map_err(|error| IpcError::invalid(format!("the settings object is malformed: {error}")))?;
    save(&app, &wanted).map_err(|error| IpcError::internal("could not save the settings", &error))
}

/// Mirrors `AppInfo` in `src/lib/ipc/app.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppInfo {
    pub version: &'static str,
    /// True in a development build.
    pub debug: bool,
    /// The interface language in use.
    pub language: UiLanguage,
}

/// Frontend command: what a window needs to know about the app before it draws. Any window.
#[tauri::command]
pub fn app_info(window: WebviewWindow, app: AppHandle) -> Result<AppInfo, IpcError> {
    ipc::guard(&window, Command::AppInfo)?;
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        debug: cfg!(debug_assertions),
        language: language(&app),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_info_serializes_the_way_the_frontend_expects() {
        let info = AppInfo {
            version: "0.1.0",
            debug: true,
            language: UiLanguage::Tr,
        };
        assert_eq!(
            serde_json::to_value(&info).unwrap(),
            serde_json::json!({ "version": "0.1.0", "debug": true, "language": "tr" })
        );
    }

    #[test]
    fn a_malformed_settings_object_is_told_apart_from_a_repairable_one() {
        // Wrong type: cannot be decoded at all.
        let broken = serde_json::json!({ "general": { "language": 7 } });
        assert!(serde_json::from_value::<Settings>(broken).is_err());
        // Unknown values inside valid types are repaired by the store, not refused here.
        let sloppy = serde_json::json!({ "hotkeys": { "talk": "banana" } });
        let decoded: Settings = serde_json::from_value(sloppy).unwrap();
        assert_eq!(
            decoded.sanitized().hotkeys.talk,
            ultron_core::settings::DEFAULT_TALK_HOTKEY
        );
    }
}
