//! The orb's touch target: a small, invisible, non-activating native window on top of the orb.
//!
//! The stage ignores the mouse completely (toggling click-through at run time is what triggers
//! WebView2's transparency bugs), so this second window catches clicks on the orb's core. It is
//! a plain Win32 window rather than a WebView: it draws nothing, so a browser would only cost
//! memory. A layered window at alpha 1/255 cannot be seen but is still hit by the mouse.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Once, OnceLock};

use ultron_core::Rect;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, CreateEllipticRgn, DeleteObject, GetStockObject, HBRUSH, SetWindowRgn,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, IDC_HAND, LWA_ALPHA, LoadCursorW, MA_NOACTIVATE,
    RegisterClassExW, SetCursor, SetLayeredWindowAttributes, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::win32::{self, WindowId};

/// Not exported by the `windows` features this crate enables.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// What the user did to the orb.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitEvent {
    HoverStart,
    HoverEnd,
    /// Left button pressed and released on the orb.
    Click,
    /// Right button released on the orb.
    Menu,
}

type Handler = Box<dyn Fn(HitEvent) + Send + Sync>;

// There is exactly one hit window per process, so its state can be global.
static HANDLER: OnceLock<Handler> = OnceLock::new();
static HOVERING: AtomicBool = AtomicBool::new(false);
static PRESSED: AtomicBool = AtomicBool::new(false);

/// Creates the hit window. `handler` runs on the main thread, inside the
/// window procedure: it must return quickly and must not block.
///
/// Must run on the main thread, and only once per process.
pub fn create(
    owner: WindowId,
    rect: Rect,
    visible: bool,
    handler: impl Fn(HitEvent) + Send + Sync + 'static,
) -> anyhow::Result<WindowId> {
    const CLASS: PCWSTR = w!("UltronHit");
    static REGISTER: Once = Once::new();

    if HANDLER.set(Box::new(handler)).is_err() {
        anyhow::bail!("the hit window already exists");
    }

    let instance = win32::module_instance()?;
    REGISTER.call_once(|| {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(hit_proc),
            hInstance: instance,
            // SAFETY: stock objects always exist and are never freed.
            hbrBackground: HBRUSH(unsafe { GetStockObject(BLACK_BRUSH) }.0),
            lpszClassName: CLASS,
            ..Default::default()
        };
        // SAFETY: `class` is fully initialised and outlives the call.
        unsafe { RegisterClassExW(&class) };
    });

    // SAFETY: the class was registered above; all pointers are valid for the call.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS,
            w!("Ultron"),
            WS_POPUP,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            Some(owner.hwnd()),
            None,
            Some(instance),
            None,
        )
    }?;
    let window = WindowId::from_hwnd(hwnd);

    // SAFETY: `hwnd` is the layered window created above.
    unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA) }?;
    clip_to_circle(window, rect);
    if visible {
        win32::set_visible(window, true);
    }
    Ok(window)
}

/// Moves the hit window, keeping it circular.
pub fn reshape(window: WindowId, rect: Rect) -> windows::core::Result<()> {
    win32::move_window(window, rect)?;
    clip_to_circle(window, rect);
    Ok(())
}

/// Clicks in the corners of the square window fall through to whatever is below.
fn clip_to_circle(window: WindowId, rect: Rect) {
    // SAFETY: the region is created here and handed to the window; on success the system owns
    // and frees it, on failure it is still ours to delete.
    unsafe {
        let region = CreateEllipticRgn(0, 0, rect.width + 1, rect.height + 1);
        if SetWindowRgn(window.hwnd(), Some(region), false) == 0 {
            let _ = DeleteObject(region.into());
        }
    }
}

fn emit(event: HitEvent) {
    if let Some(handler) = HANDLER.get() {
        // A panic must not unwind out of a window procedure: that aborts the process.
        if catch_unwind(AssertUnwindSafe(|| handler(event))).is_err() {
            tracing::error!(?event, "orb hit handler panicked");
        }
    }
}

unsafe extern "system" fn hit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // Clicking the orb must not take focus away from the app the user is working in.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            // SAFETY: loading a system cursor; a null cursor is a valid argument to SetCursor.
            unsafe {
                SetCursor(LoadCursorW(None, IDC_HAND).ok());
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            if !HOVERING.swap(true, Ordering::Relaxed) {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: `track` is valid for the call. Without it WM_MOUSELEAVE never comes.
                unsafe {
                    let _ = TrackMouseEvent(&mut track);
                }
                emit(HitEvent::HoverStart);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            HOVERING.store(false, Ordering::Relaxed);
            PRESSED.store(false, Ordering::Relaxed);
            emit(HitEvent::HoverEnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            PRESSED.store(true, Ordering::Relaxed);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if PRESSED.swap(false, Ordering::Relaxed) {
                emit(HitEvent::Click);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            emit(HitEvent::Menu);
            LRESULT(0)
        }
        // SAFETY: forwarding the unmodified message to the default procedure.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
