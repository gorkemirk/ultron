//! The stage: the transparent, click-through WebView window that draws the orb.

use tauri::webview::{PermissionKind, PermissionResponse};
use tauri::{AppHandle, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use ultron_core::paths;
use windows::Win32::UI::WindowsAndMessaging::{
    WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use super::layout::Placement;
use super::win32::{self, WindowId};

/// Tauri window label; the frontend entry is `stage.html`.
pub const LABEL: &str = "stage";

/// Creates the stage without taking focus. `visible` is false when a full-screen app is in front;
/// the overlay then shows the stage later through `win32::set_visible`.
///
/// Must run on the main thread. After this returns, do not call Tauri's window setters
/// (`show`, `hide`, `set_ignore_cursor_events`, `set_focusable`, `set_always_on_top`, ...) on
/// the stage: see `win32.rs` for why.
pub fn create(
    app: &AppHandle,
    owner: WindowId,
    placement: &Placement,
    visible: bool,
) -> anyhow::Result<(WebviewWindow, WindowId)> {
    let Placement { stage, scale, .. } = *placement;

    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("stage.html".into()))
        .title("Ultron")
        .owner_raw(owner.hwnd())
        .transparent(true)
        // Composes the WebView straight onto the desktop: no white flash before the first
        // frame and none of the blur-behind workaround that older transparency bugs came from.
        .no_redirection_bitmap(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .closable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        // `focused(false)` makes tao show a window that starts visible with SW_SHOWNOACTIVATE.
        // Never show it through Tauri later: that uses SW_SHOW, which activates the window.
        .focused(false)
        .focusable(false)
        .visible(visible)
        // Keeps the orb out of screenshots, including the ones the agent takes of the screen.
        .content_protected(true)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        // WebView2 denies getUserMedia by default unless PermissionRequested is handled.
        // Grant microphone access ONLY to our own local origin.
        .on_permission_request(|webview, kind| {
            let trusted_origin = webview.url().ok().is_some_and(|u| {
                matches!(
                    u.host_str(),
                    Some("tauri.localhost" | "localhost" | "127.0.0.1")
                )
            });
            if trusted_origin && kind == PermissionKind::Microphone {
                PermissionResponse::Allow
            } else {
                PermissionResponse::Deny
            }
        })
        .data_directory(paths::webview_dir())
        // The builder takes logical units; the exact physical rectangle is enforced below.
        .position(f64::from(stage.x) / scale, f64::from(stage.y) / scale)
        .inner_size(
            f64::from(stage.width) / scale,
            f64::from(stage.height) / scale,
        )
        .build()?;

    let id = WindowId::from_hwnd(window.hwnd()?);
    // TRANSPARENT + LAYERED is what lets every mouse event fall through to the window below.
    win32::pin_ex_style(
        id,
        WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        WS_EX_APPWINDOW,
    )?;
    win32::move_window(id, stage)?;
    Ok((window, id))
}
