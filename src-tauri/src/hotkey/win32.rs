//! The Win32 hotkey thread: owns a hidden message-only window, registers global chords with
//! `RegisterHotKey`, and polls `GetAsyncKeyState` only while a chord is held down so we know
//! the moment the user lets go (needed for push-to-talk).
//!
//! All state transitions live in [`super::bindings::Bindings`]; this module is only the thin
//! Win32 shell around it.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use windows::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE,
    KillTimer, MSG, PostMessageW, RegisterClassW, SetTimer, TranslateMessage, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_HOTKEY, WM_TIMER, WNDCLASSW,
};
use windows::core::w;

use super::bindings::{Bindings, Edge, Outcome, Refusal, System};
use super::vk::Registration;

/// Custom message waking the hotkey thread to process pending requests.
const WM_APPLY_REQUESTS: u32 = WM_APP + 1;
const WM_STOP_THREAD: u32 = WM_APP + 2;

/// Timer id and period (ms) for checking whether held chords have been released.
const POLL_TIMER_ID: usize = 1;
const POLL_INTERVAL_MS: u32 = 25;

/// Commands sent from any thread to the hotkey message loop.
pub enum Request {
    Apply {
        wanted: Vec<(i32, Registration)>,
        reply: mpsc::SyncSender<Vec<(i32, Outcome)>>,
    },
}

/// Handle to the running Win32 hotkey thread.
pub struct Worker {
    /// Stored as `isize` so `Worker` is `Send + Sync` (HWNDs are valid across threads for
    /// `PostMessageW`).
    hwnd: isize,
    tx: Sender<Request>,
}

impl Worker {
    /// Spawns the hotkey thread and waits until its message-only window is ready.
    pub fn spawn(on_edge: impl Fn(Edge) + Send + 'static) -> anyhow::Result<Self> {
        let (tx, rx) = mpsc::channel::<Request>();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<isize, String>>(1);

        thread::Builder::new()
            .name("ultron-hotkey".to_owned())
            .spawn(move || run_thread(rx, ready_tx, on_edge))?;

        let hwnd = ready_rx
            .recv()
            .map_err(|_| anyhow::anyhow!("hotkey thread exited before creating its window"))?
            .map_err(|msg| anyhow::anyhow!("hotkey window creation failed: {msg}"))?;

        Ok(Self { hwnd, tx })
    }

    /// Replaces the set of registered chords and waits for the Win32 outcomes.
    pub fn apply(&self, wanted: Vec<(i32, Registration)>) -> Vec<(i32, Outcome)> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if self
            .tx
            .send(Request::Apply {
                wanted: wanted.clone(),
                reply: reply_tx,
            })
            .is_err()
        {
            return wanted
                .into_iter()
                .map(|(id, _)| (id, Err(Refusal::Other)))
                .collect();
        }
        // SAFETY: `self.hwnd` is the message-only window owned by the hotkey thread; posting a
        // message to an HWND from another thread is thread-safe in Win32.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                WM_APPLY_REQUESTS,
                WPARAM(0),
                LPARAM(0),
            );
        }
        reply_rx.recv().unwrap_or_else(|_| {
            wanted
                .into_iter()
                .map(|(id, _)| (id, Err(Refusal::Other)))
                .collect()
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // SAFETY: `PostMessageW` is thread-safe and ignored if the window is already gone.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                WM_STOP_THREAD,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

struct Win32System {
    hwnd: HWND,
}

impl System for Win32System {
    fn register(&mut self, id: i32, registration: Registration) -> Outcome {
        let modifiers = HOT_KEY_MODIFIERS(registration.modifiers) | MOD_NOREPEAT;
        // SAFETY: `self.hwnd` is owned by the current thread.
        let result = unsafe { RegisterHotKey(Some(self.hwnd), id, modifiers, registration.vk) };
        match result {
            Ok(()) => Ok(()),
            Err(error) => {
                if error.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() {
                    Err(Refusal::InUse)
                } else {
                    tracing::warn!(id, %error, "RegisterHotKey failed");
                    Err(Refusal::Other)
                }
            }
        }
    }

    fn unregister(&mut self, id: i32) {
        // SAFETY: `self.hwnd` is owned by the current thread.
        let _ = unsafe { UnregisterHotKey(Some(self.hwnd), id) };
    }
}

fn is_vk_down(vk: u32) -> bool {
    let Ok(vk) = i32::try_from(vk) else {
        return false;
    };
    // SAFETY: `GetAsyncKeyState` takes only a virtual-key code and reads key state.
    let state = unsafe { GetAsyncKeyState(vk) };
    (state as u16 & 0x8000) != 0
}

fn create_message_window() -> Result<HWND, String> {
    let class_name = w!("UltronHotkeyWindow");
    // SAFETY: `GetModuleHandleW(None)` returns the current executable's HMODULE.
    let hinstance =
        unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW: {e}"))?;

    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    // SAFETY: registering an already-registered class simply returns 0, which is harmless.
    unsafe {
        RegisterClassW(&wc);
    }

    // SAFETY: `HWND_MESSAGE` creates a hidden message-only window with no visual footprint.
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("Ultron Hotkey"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW: {e}"))?;

    Ok(hwnd)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forward all unhandled messages to the default Win32 window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn run_thread(
    rx: Receiver<Request>,
    ready: mpsc::SyncSender<Result<isize, String>>,
    on_edge: impl Fn(Edge),
) {
    let hwnd = match create_message_window() {
        Ok(hwnd) => {
            let _ = ready.send(Ok(hwnd.0 as isize));
            hwnd
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };

    let mut system = Win32System { hwnd };
    let mut bindings = Bindings::default();
    let mut timer_active = false;

    let sync_timer = |timer_active: &mut bool, held: bool| {
        if held && !*timer_active {
            // SAFETY: `hwnd` belongs to this thread.
            unsafe {
                let _ = SetTimer(Some(hwnd), POLL_TIMER_ID, POLL_INTERVAL_MS, None);
            }
            *timer_active = true;
        } else if !held && *timer_active {
            // SAFETY: `hwnd` belongs to this thread.
            unsafe {
                let _ = KillTimer(Some(hwnd), POLL_TIMER_ID);
            }
            *timer_active = false;
        }
    };

    let mut msg = MSG::default();
    loop {
        // SAFETY: `GetMessageW` blocks until a message arrives for this thread's window.
        let status = unsafe { GetMessageW(&mut msg, Some(hwnd), 0, 0) };
        if status.0 <= 0 {
            break;
        }

        match msg.message {
            WM_HOTKEY => {
                let id = msg.wParam.0 as i32;
                for edge in bindings.pressed(id) {
                    on_edge(edge);
                }
                sync_timer(&mut timer_active, bindings.anything_held());
            }
            WM_TIMER if msg.wParam.0 == POLL_TIMER_ID => {
                for edge in bindings.poll(is_vk_down) {
                    on_edge(edge);
                }
                sync_timer(&mut timer_active, bindings.anything_held());
            }
            WM_APPLY_REQUESTS => {
                while let Ok(request) = rx.try_recv() {
                    match request {
                        Request::Apply { wanted, reply } => {
                            let (outcomes, edges) = bindings.apply(&wanted, &mut system);
                            for edge in edges {
                                on_edge(edge);
                            }
                            sync_timer(&mut timer_active, bindings.anything_held());
                            let _ = reply.send(outcomes);
                        }
                    }
                }
            }
            WM_STOP_THREAD => {
                let _ = bindings.apply(&[], &mut system);
                sync_timer(&mut timer_active, false);
                break;
            }
            _ => {
                // SAFETY: standard message dispatch for this thread's message-only window.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }

    // SAFETY: `hwnd` was created on this thread and is no longer needed.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}
