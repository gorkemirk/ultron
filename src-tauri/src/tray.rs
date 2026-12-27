//! System tray icon and menu: always available even when the overlay is hidden behind a
//! full-screen app or the panel is closed.

use tauri::AppHandle;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use ultron_core::app::APP_NAME;

use crate::i18n::{self, Text};
use crate::{orb, panel, settings, settings_window};

const TRAY_ID: &str = "ultron-tray";
const ITEM_PANEL: &str = "tray-panel";
const ITEM_MUTE: &str = "tray-mute";
const ITEM_SETTINGS: &str = "tray-settings";
const ITEM_QUIT: &str = "tray-quit";

/// Creates the tray icon and attaches its menu. Must run on the main thread.
pub fn create(app: &AppHandle) -> anyhow::Result<()> {
    let menu = build_menu(app)?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(tooltip_text(app))
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            ITEM_PANEL => panel::toggle(app),
            ITEM_MUTE => {
                let next = !orb::muted(app);
                orb::set_muted(app, next);
            }
            ITEM_SETTINGS => settings_window::open(app, None),
            ITEM_QUIT => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                panel::toggle(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    tracing::info!("system tray created");
    Ok(())
}

/// Rebuilds the tray menu and tooltip to reflect the current language, panel visibility, and
/// microphone switch. Safe to call from any thread.
pub fn refresh(app: &AppHandle) {
    let handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || {
        let Some(tray) = handle.tray_by_id(TRAY_ID) else {
            return;
        };
        if let Ok(menu) = build_menu(&handle)
            && let Err(error) = tray.set_menu(Some(menu))
        {
            tracing::warn!(%error, "could not update the tray menu");
        }
        if let Err(error) = tray.set_tooltip(Some(tooltip_text(&handle))) {
            tracing::warn!(%error, "could not update the tray tooltip");
        }
    }) {
        tracing::warn!(%error, "could not reach the main thread to refresh the tray");
    }
}

fn tooltip_text(app: &AppHandle) -> String {
    let language = settings::language(app);
    if orb::muted(app) {
        i18n::text(language, Text::TooltipMicrophoneOff)
    } else {
        APP_NAME.to_owned()
    }
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let language = settings::language(app);
    let panel_key = if panel::is_visible(app) {
        Text::TrayClosePanel
    } else {
        Text::TrayOpenPanel
    };

    let toggle_panel = MenuItem::with_id(
        app,
        ITEM_PANEL,
        i18n::text(language, panel_key),
        true,
        None::<&str>,
    )?;
    let mute = CheckMenuItem::with_id(
        app,
        ITEM_MUTE,
        i18n::text(language, Text::TrayMicrophoneOff),
        true,
        orb::muted(app),
        None::<&str>,
    )?;
    let sep = PredefinedMenuItem::separator(app)?;
    let open_settings = MenuItem::with_id(
        app,
        ITEM_SETTINGS,
        i18n::text(language, Text::TraySettings),
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(
        app,
        ITEM_QUIT,
        i18n::text(language, Text::TrayQuit),
        true,
        None::<&str>,
    )?;

    Menu::with_items(app, &[&toggle_panel, &mute, &sep, &open_settings, &quit])
}
