//! The Win32 calls the overlay needs, wrapped so the rest of the crate stays free of `unsafe`.
//!
//! Why the overlay talks to Win32 directly instead of using Tauri's window setters: tao rebuilds
//! a window's whole style word from its own flags on every setter call and then shows the window
//! with `SW_SHOW`, which activates it. An overlay must never take focus, so after creation we
//! change styles, visibility and position only through the functions in this module.

use std::ffi::c_void;
use std::fmt;
use std::sync::Once;

use ultron_core::Rect;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GetAncestor,
    GetForegroundWindow, GetWindow, GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowRect,
    HWND_TOPMOST, IsWindowVisible, RegisterClassExW, STYLESTRUCT, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WM_NCDESTROY, WM_STYLECHANGING,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WindowFromPoint,
};
use windows::core::{PCWSTR, w};

/// The style guard packs two 32-bit masks into one pointer-sized value.
const _: () = assert!(
    size_of::<usize>() == 8,
    "Ultron targets 64-bit Windows only"
);

/// `WDA_EXCLUDEFROMCAPTURE`: the window is visible on the monitor but absent from screenshots.
pub const AFFINITY_EXCLUDE_FROM_CAPTURE: u32 = 0x11;

/// A window handle that may cross threads. (`HWND` wraps a raw pointer, so it is not `Send`;
/// the handle value itself is just a number that any thread may use.)
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId(isize);

impl WindowId {
    pub const NULL: WindowId = WindowId(0);

    pub fn from_hwnd(hwnd: HWND) -> Self {
        Self(hwnd.0 as isize)
    }

    pub fn hwnd(self) -> HWND {
        HWND(self.0 as *mut c_void)
    }

    pub fn is_null(self) -> bool {
        self.0 == 0
    }
}

impl fmt::Display for WindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

impl fmt::Debug for WindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WindowId({self})")
    }
}

/// Handle of this exe, needed to register window classes.
pub fn module_instance() -> windows::core::Result<HINSTANCE> {
    // SAFETY: a null module name asks for the handle of the calling process's exe.
    unsafe { GetModuleHandleW(PCWSTR::null()) }.map(Into::into)
}

/// Creates the invisible window that owns every overlay window.
///
/// Owned windows stay out of the taskbar and out of Alt+Tab without any style tricks, and they
/// all go away together when the owner is destroyed. The owner itself is never shown.
/// Must run on the main thread, because that thread pumps the messages.
pub fn create_root_window() -> windows::core::Result<WindowId> {
    const CLASS: PCWSTR = w!("UltronRoot");
    static REGISTER: Once = Once::new();

    let instance = module_instance()?;
    REGISTER.call_once(|| {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(root_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        // SAFETY: `class` is fully initialised and outlives the call.
        unsafe { RegisterClassExW(&class) };
    });

    // SAFETY: the class was registered above; all pointers are valid for the call.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            w!("Ultron"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    }?;
    Ok(WindowId::from_hwnd(hwnd))
}

unsafe extern "system" fn root_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forwarding the unmodified message to the default procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Current extended window style.
pub fn ex_style(window: WindowId) -> WINDOW_EX_STYLE {
    // SAFETY: reading a window long is safe for any handle; a dead handle yields 0.
    WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(window.hwnd(), GWL_EXSTYLE) } as u32)
}

/// Sets and clears extended style bits and keeps them that way.
///
/// A subclass watches `WM_STYLECHANGING` and re-applies the bits whenever anyone, tao included,
/// writes a new extended style. Must run on the thread that owns the window.
pub fn pin_ex_style(
    window: WindowId,
    set: WINDOW_EX_STYLE,
    clear: WINDOW_EX_STYLE,
) -> windows::core::Result<()> {
    let hwnd = window.hwnd();
    let masks = (set.0 as usize) | ((clear.0 as usize) << 32);
    // SAFETY: `style_guard` matches SUBCLASSPROC and needs no data beyond `masks`.
    let installed = unsafe { SetWindowSubclass(hwnd, Some(style_guard), STYLE_GUARD_ID, masks) };
    if !installed.as_bool() {
        return Err(windows::core::Error::from_thread());
    }

    let wanted = (ex_style(window).0 | set.0) & !clear.0;
    // SAFETY: plain style update on a live window; the guard above adjusts the value again.
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, wanted as isize);
        // Styles are cached; this makes the window manager read them again.
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
    }
}

const STYLE_GUARD_ID: usize = 0x554C_5452; // "ULTR"

unsafe extern "system" fn style_guard(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    masks: usize,
) -> LRESULT {
    if msg == WM_STYLECHANGING && wparam.0 as i32 == GWL_EXSTYLE.0 && lparam.0 != 0 {
        // SAFETY: for WM_STYLECHANGING the system passes a writable STYLESTRUCT in lparam.
        let styles = unsafe { &mut *(lparam.0 as *mut STYLESTRUCT) };
        let set = masks as u32;
        let clear = (masks >> 32) as u32;
        styles.styleNew = (styles.styleNew | set) & !clear;
    }
    if msg == WM_NCDESTROY {
        // SAFETY: removing our own subclass from our own window as it is destroyed.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(style_guard), id);
        }
    }
    // SAFETY: forwarding to the next procedure in the subclass chain.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Outer rectangle of a window in physical pixels, or `None` for a dead handle.
pub fn window_rect(window: WindowId) -> Option<Rect> {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid out-pointer for the duration of the call.
    unsafe { GetWindowRect(window.hwnd(), &mut rect) }.ok()?;
    Some(Rect::from_edges(
        rect.left,
        rect.top,
        rect.right,
        rect.bottom,
    ))
}

/// Moves and resizes a window without activating it or changing its z-order.
pub fn move_window(window: WindowId, rect: Rect) -> windows::core::Result<()> {
    // SAFETY: SetWindowPos accepts any handle and reports failure through its return value.
    unsafe {
        SetWindowPos(
            window.hwnd(),
            None,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE,
        )
    }
}

/// Puts a window above every other topmost window without activating it.
pub fn raise_topmost(window: WindowId) -> windows::core::Result<()> {
    // SAFETY: see `move_window`.
    unsafe {
        SetWindowPos(
            window.hwnd(),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    }
}

/// Shows or hides a window without activating it.
pub fn set_visible(window: WindowId, visible: bool) {
    let command = if visible { SW_SHOWNOACTIVATE } else { SW_HIDE };
    // SAFETY: ShowWindow accepts any handle; its return value is the previous visibility.
    unsafe {
        let _ = ShowWindow(window.hwnd(), command);
    }
}

pub fn is_visible(window: WindowId) -> bool {
    // SAFETY: IsWindowVisible accepts any handle.
    unsafe { IsWindowVisible(window.hwnd()) }.as_bool()
}

/// The top-level window that would receive a mouse click at this point of the virtual desktop.
pub fn root_window_at(x: i32, y: i32) -> WindowId {
    // SAFETY: both calls accept any input and return null when nothing matches.
    unsafe {
        let hit = WindowFromPoint(POINT { x, y });
        if hit.is_invalid() {
            return WindowId::NULL;
        }
        WindowId::from_hwnd(GetAncestor(hit, GA_ROOT))
    }
}

/// The top-level window that currently has keyboard focus.
pub fn foreground_root() -> WindowId {
    // SAFETY: see `root_window_at`.
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_invalid() {
            return WindowId::NULL;
        }
        WindowId::from_hwnd(GetAncestor(foreground, GA_ROOT))
    }
}

pub fn owner_of(window: WindowId) -> WindowId {
    // SAFETY: GetWindow accepts any handle and fails cleanly for a window without an owner.
    unsafe { GetWindow(window.hwnd(), GW_OWNER) }
        .map(WindowId::from_hwnd)
        .unwrap_or(WindowId::NULL)
}

/// The window's capture setting (`WDA_*`), or `None` if it cannot be read.
pub fn display_affinity(window: WindowId) -> Option<u32> {
    let mut affinity = 0u32;
    // SAFETY: `affinity` is a valid out-pointer for the duration of the call.
    unsafe { GetWindowDisplayAffinity(window.hwnd(), &mut affinity) }.ok()?;
    Some(affinity)
}
