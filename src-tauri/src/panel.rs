//! The conversation panel: a normal, focusable window that opens under the orb and holds the
//! conversation transcript, tool cards, and text input.
//!
//! Closing the panel hides it instead of destroying it so reopening is instant and keeps the
//! WebView state warm. When hidden, `panel:visible` (`false`) tells the frontend to pause any
//! timers or animations.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::window::Color;
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};
use ultron_core::Rect;
use ultron_core::paths;
use ultron_core::settings::UiLanguage;

use crate::i18n::{self, Text};
use crate::ipc::{self, Command, IpcError};
use crate::overlay::layout::Placement;
use crate::overlay::stage;
use crate::overlay::win32::{self, WindowId};
use crate::{overlay, settings, tray};

/// Tauri window label; the frontend entry is `panel.html`.
pub const LABEL: &str = "panel";
/// Payload: `true` after shown, `false` after hidden. Sent to the panel and the stage.
pub const VISIBLE_EVENT: &str = "panel:visible";

const PANEL_WIDTH: f64 = 520.0;
const PANEL_HEIGHT: f64 = 620.0;
const MIN_WIDTH: f64 = 380.0;
const MIN_HEIGHT: f64 = 420.0;
const GAP_BELOW_ORB: f64 = 18.0;
const EDGE_MARGIN: f64 = 16.0;

pub struct PanelState {
    window: WindowId,
    visible: AtomicBool,
    /// Hidden for a moment because Ultron is using the screen below it. Still `visible` as far
    /// as everybody else is concerned.
    aside: AtomicBool,
}

/// Computes the panel rectangle centred under the orb on the monitor containing `work_area`.
pub fn place(work_area: Rect, placement: &Placement) -> Rect {
    let scale = if placement.scale.is_finite() && placement.scale > 0.0 {
        placement.scale
    } else {
        1.0
    };
    let margin = (EDGE_MARGIN * scale).round() as i32;
    let max_width = (work_area.width - 2 * margin).max(1);
    let max_height = (work_area.height - 2 * margin).max(1);
    let width = ((PANEL_WIDTH * scale).round() as i32).min(max_width);
    let height = ((PANEL_HEIGHT * scale).round() as i32).min(max_height);

    let (orb_x, _) = placement.orb_center();
    let desired_x = orb_x - width / 2;
    let min_x = work_area.x + margin;
    let max_x = (work_area.right() - margin - width).max(min_x);
    let x = desired_x.clamp(min_x, max_x);

    let gap = (GAP_BELOW_ORB * scale).round() as i32;
    let desired_y = placement.hit.bottom() + gap;
    let min_y = work_area.y + margin;
    let max_y = (work_area.bottom() - margin - height).max(min_y);
    let y = desired_y.clamp(min_y, max_y);

    Rect::new(x, y, width, height)
}

/// Creates the panel hidden at start-up. Must run on the main thread.
pub fn create(app: &AppHandle) -> anyhow::Result<()> {
    let language = settings::language(app);
    let rect = initial_rect(app);

    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("panel.html".into()))
        .title(i18n::text(language, Text::PanelTitle))
        .background_color(Color(11, 13, 20, 255))
        .decorations(false)
        .shadow(true)
        .resizable(true)
        .minimizable(false)
        .maximizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(false)
        .inner_size(PANEL_WIDTH, PANEL_HEIGHT)
        .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .on_new_window(|url, _| crate::links::open_outside(&url))
        .on_navigation(crate::links::is_ours)
        .data_directory(paths::webview_dir())
        .build()?;

    if let Some(rect) = rect {
        let _ = window.set_position(PhysicalPosition::new(rect.x, rect.y));
        let _ = window.set_size(PhysicalSize::new(rect.width as u32, rect.height as u32));
    }

    app.manage(PanelState {
        window: WindowId::from_hwnd(window.hwnd()?),
        visible: AtomicBool::new(false),
        aside: AtomicBool::new(false),
    });

    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            hide(&handle);
        }
    });

    tracing::info!("panel window created (hidden)");
    Ok(())
}

fn initial_rect(app: &AppHandle) -> Option<Rect> {
    let placement = overlay::state(app).ok()?.placement();
    let work_area = overlay::current_work_area(app).unwrap_or(placement.stage);
    Some(place(work_area, &placement))
}

pub fn is_visible(app: &AppHandle) -> bool {
    app.try_state::<PanelState>()
        .is_some_and(|state| state.visible.load(Ordering::Relaxed))
}

/// Takes the panel off the screen while Ultron looks at it or clicks on it, and puts it back
/// afterwards without taking the focus. Returns whether anything changed. Any thread.
pub fn set_aside(app: &AppHandle, aside: bool) -> bool {
    let Some(state) = app.try_state::<PanelState>() else {
        return false;
    };
    if aside && !state.visible.load(Ordering::Relaxed) {
        return false;
    }
    if state.aside.swap(aside, Ordering::Relaxed) == aside {
        return false;
    }
    win32::set_visible(
        state.window,
        !aside && state.visible.load(Ordering::Relaxed),
    );
    true
}

/// The panel's place on the screen while it can be seen, and whether it has the keyboard.
pub fn on_screen(app: &AppHandle) -> Option<(Rect, bool)> {
    let window = app.try_state::<PanelState>()?.window;
    if !win32::is_visible(window) {
        return None;
    }
    Some((
        win32::window_rect(window)?,
        win32::foreground_root() == window,
    ))
}

/// Safe to call from any thread.
pub fn show(app: &AppHandle) {
    overlay::summon(app);
    // Before anything else: Tauri believes a panel that was set aside is still shown.
    set_aside(app, false);
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if let Some(rect) = initial_rect(app) {
        let _ = window.set_position(PhysicalPosition::new(rect.x, rect.y));
    }
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();

    let changed = app
        .try_state::<PanelState>()
        .is_some_and(|state| !state.visible.swap(true, Ordering::Relaxed));
    if changed {
        announce_visible(app, true);
    }
}

pub fn hide(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    let _ = window.hide();
    if let Some(state) = app.try_state::<PanelState>() {
        state.aside.store(false, Ordering::Relaxed);
    }
    let changed = app
        .try_state::<PanelState>()
        .is_some_and(|state| state.visible.swap(false, Ordering::Relaxed));
    if changed {
        announce_visible(app, false);
    }
    overlay::release(app);
}

pub fn toggle(app: &AppHandle) {
    if is_visible(app) {
        hide(app);
    } else {
        show(app);
    }
}

pub fn set_language(app: &AppHandle, language: UiLanguage) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(LABEL) {
            let _ = window.set_title(&i18n::text(language, Text::PanelTitle));
        }
    });
}

fn announce_visible(app: &AppHandle, visible: bool) {
    ipc::emit_to(app, LABEL, VISIBLE_EVENT, visible);
    ipc::emit_to(app, stage::LABEL, VISIBLE_EVENT, visible);
    tray::refresh(app);
}

/// Frontend command: hides the panel. Panel window only.
#[tauri::command]
pub async fn panel_hide(window: WebviewWindow, app: AppHandle) -> Result<(), IpcError> {
    ipc::guard(&window, Command::PanelHide)?;
    hide(&app);
    Ok(())
}

/// Frontend command: whether the panel is currently visible. Any window.
#[tauri::command]
pub async fn panel_visible(window: WebviewWindow, app: AppHandle) -> Result<bool, IpcError> {
    ipc::guard(&window, Command::PanelVisible)?;
    Ok(is_visible(&app))
}

/// Frontend command: sends what the user typed to the assistant. Panel window only.
#[tauri::command]
pub async fn conversation_send(
    window: WebviewWindow,
    app: AppHandle,
    text: String,
) -> Result<ultron_core::chat::ChatMessage, IpcError> {
    ipc::guard(&window, Command::ConversationSend)?;
    crate::brain::send_user_message(&app, &text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::layout::{self, MonitorGeometry};

    #[test]
    fn panel_opens_centred_below_the_orb() {
        let work = Rect::new(0, 0, 1920, 1032);
        let placement = layout::place(MonitorGeometry {
            work_area: work,
            scale: 1.0,
        });
        let panel = place(work, &placement);
        assert_eq!(panel.width, 520);
        assert_eq!(panel.height, 620);
        assert_eq!(panel.x + panel.width / 2, placement.orb_center().0);
        assert_eq!(panel.y, placement.hit.bottom() + 18);
    }

    #[test]
    fn panel_stays_inside_a_portrait_monitor_with_negative_origin() {
        let work = Rect::new(-1080, -383, 1080, 1872);
        let placement = layout::place(MonitorGeometry {
            work_area: work,
            scale: 1.0,
        });
        let panel = place(work, &placement);
        assert!(panel.x >= work.x);
        assert!(panel.right() <= work.right());
        assert!(panel.y >= work.y);
        assert!(panel.bottom() <= work.bottom());
    }
}
