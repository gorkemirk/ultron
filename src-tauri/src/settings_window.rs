//! The settings window: pre-created hidden during start-up (avoiding Windows WebView2
//! re-entrancy deadlocks when opened from an IPC command) and hidden on close.
//!
//! Hiding the window automatically restores global shortcuts (in case a chord capture was
//! interrupted) and ends any running orb preview.

use std::sync::{Mutex, PoisonError};

use tauri::window::Color;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use ultron_core::paths;
use ultron_core::settings::UiLanguage;

use crate::i18n::{self, Text};
use crate::ipc::{self, Command, IpcError};
use crate::{hotkey, orb, settings};

/// Tauri window label; the frontend entry is `settings.html`.
pub const LABEL: &str = "settings";
/// Event sent to the settings window to switch its active page and refresh live data.
pub const NAVIGATE_EVENT: &str = "settings:navigate";

const WIDTH: f64 = 860.0;
const HEIGHT: f64 = 620.0;
const MIN_WIDTH: f64 = 680.0;
const MIN_HEIGHT: f64 = 480.0;

/// Matches `--color-ink-900` (`#0b0d14`) so the window never flashes white before paint.
const BG_INK_900: Color = Color(11, 13, 20, 255);

/// Valid section identifiers (mirrors `SETTINGS_SECTIONS` in `src/lib/ipc/settings.ts`).
const SECTIONS: &[&str] = &[
    "general",
    "accounts",
    "voice",
    "appearance",
    "shortcuts",
    "usage",
    "about",
];

#[derive(Default)]
pub struct SettingsWindowState {
    initial_section: Mutex<Option<String>>,
}

impl SettingsWindowState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.initial_section
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Pre-creates the settings window hidden during `setup()`. Must run on the main thread before
/// the event loop starts, just like the panel window.
pub fn init(app: &AppHandle) -> anyhow::Result<()> {
    app.manage(SettingsWindowState::default());

    let language = settings::language(app);
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("settings.html".into()))
        .title(i18n::text(language, Text::SettingsTitle))
        .background_color(BG_INK_900)
        .decorations(true)
        .resizable(true)
        .center()
        .visible(false)
        .focused(false)
        .inner_size(WIDTH, HEIGHT)
        .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .on_new_window(|url, _| crate::links::open_outside(&url))
        .on_navigation(crate::links::is_ours)
        .data_directory(paths::webview_dir())
        .build()?;

    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            hide(&handle);
        }
    });

    tracing::info!("settings window created (hidden)");
    Ok(())
}

/// Shows and focuses the settings window, optionally switching to `section`.
/// Hides the always-on-top panel first so it never covers the settings window.
/// Safe to call from any thread (never blocks or creates a WebView2 controller re-entrantly).
pub fn open(app: &AppHandle, section: Option<String>) {
    crate::panel::hide(app);
    let section = section.filter(|s| SECTIONS.contains(&s.as_str()));
    if let Some(state) = app.try_state::<SettingsWindowState>() {
        *state.lock() = section.clone();
    }

    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        if let Some(target) = section {
            ipc::emit_to(app, LABEL, NAVIGATE_EVENT, target);
        }
        tracing::info!("settings window shown");
    } else {
        tracing::error!("settings window is missing");
    }
}

/// Hides the settings window and cleans up capture/preview states.
pub fn hide(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
    hotkey::set_capturing(app, false);
    orb::preview::stop(app);
    tracing::debug!("settings window hidden");
}

pub fn set_language(app: &AppHandle, language: UiLanguage) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.set_title(&i18n::text(language, Text::SettingsTitle));
    }
}

/// Frontend command: opens the settings window on an optional section. Panel window only.
#[tauri::command]
pub async fn settings_open(
    window: WebviewWindow,
    app: AppHandle,
    section: Option<String>,
) -> Result<(), IpcError> {
    ipc::guard(&window, Command::SettingsOpen)?;
    if let Some(ref s) = section
        && !SECTIONS.contains(&s.as_str())
    {
        return Err(IpcError::invalid(format!("unknown settings section `{s}`")));
    }
    open(&app, section);
    Ok(())
}

/// Frontend command: returns (and clears) the section the settings window was opened for.
/// Settings window only.
#[tauri::command]
pub async fn settings_initial_section(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<Option<String>, IpcError> {
    ipc::guard(&window, Command::SettingsInitialSection)?;
    Ok(app
        .try_state::<SettingsWindowState>()
        .and_then(|state| state.lock().take()))
}
