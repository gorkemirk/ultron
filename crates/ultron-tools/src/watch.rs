//! Telling the user's own mouse and keyboard apart from input that software made.
//!
//! Windows marks every event that came from `SendInput` as injected, but only a low-level hook
//! gets to see the mark; a window (and so a web page in our panel) cannot tell. Two things
//! depend on it: a risky action is approved only by a real click or key press, and the
//! assistant lets go of the mouse when the user takes it.
//!
//! The hook runs only while it is needed ([`arm`]) and records times and positions, never which
//! keys were pressed.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN, VK_SPACE};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_UP,
    LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_MOUSEMOVE, WM_TIMER,
};

use ultron_core::Rect;

/// Pressing Escape twice within this time stops the assistant.
const DOUBLE_ESCAPE_MS: u64 = 600;
/// A hand resting on the mouse moves it by a few pixels; this much is somebody using it.
const MOVE_THRESHOLD_PX: i32 = 24;
/// Movements further apart than this do not add up.
const MOVE_WINDOW_MS: u64 = 500;

/// All times are milliseconds since the first use of this module; 0 means "never".
struct Seen {
    /// The hook stays installed until then.
    armed_until: AtomicU64,
    running: AtomicBool,
    /// The last time the user moved the mouse noticeably, clicked, scrolled or typed.
    activity: AtomicU64,
    /// The last mouse button event, whoever made it.
    click_time: AtomicU64,
    click_x: AtomicI32,
    click_y: AtomicI32,
    click_injected: AtomicBool,
    /// The last Enter or Space, whoever made it.
    confirm_key_time: AtomicU64,
    confirm_key_injected: AtomicBool,
    escape_time: AtomicU64,
    mouse_x: AtomicI32,
    mouse_y: AtomicI32,
    move_time: AtomicU64,
    moved: AtomicI32,
    /// Counts double presses of Escape.
    panics: AtomicU32,
}

static SEEN: Seen = Seen {
    armed_until: AtomicU64::new(0),
    running: AtomicBool::new(false),
    activity: AtomicU64::new(0),
    click_time: AtomicU64::new(0),
    click_x: AtomicI32::new(0),
    click_y: AtomicI32::new(0),
    click_injected: AtomicBool::new(true),
    confirm_key_time: AtomicU64::new(0),
    confirm_key_injected: AtomicBool::new(true),
    escape_time: AtomicU64::new(0),
    mouse_x: AtomicI32::new(i32::MIN),
    mouse_y: AtomicI32::new(i32::MIN),
    move_time: AtomicU64::new(0),
    moved: AtomicI32::new(0),
    panics: AtomicU32::new(0),
};

static START: Mutex<()> = Mutex::new(());
static ON_PANIC: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

fn now_ms() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    // Never 0, which stands for "never".
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// What to do when the user presses Escape twice. Set once, at start-up.
pub fn on_double_escape(handler: impl Fn() + Send + Sync + 'static) {
    let _ = ON_PANIC.set(Box::new(handler));
}

/// Keeps watching for at least this long from now. Returns false when Windows refused the hook;
/// nothing can be confirmed physically then.
pub fn arm(duration: Duration) -> bool {
    let until = now_ms() + duration.as_millis() as u64;
    SEEN.armed_until.fetch_max(until, Ordering::SeqCst);

    let _starting = START.lock().unwrap_or_else(PoisonError::into_inner);
    if SEEN.running.load(Ordering::SeqCst) {
        return true;
    }
    let (ready, started) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("input-watch".into())
        .spawn(move || run_hooks(&ready));
    spawned.is_ok()
        && started
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or(false)
}

/// Installs the hooks and pumps messages (a low-level hook is called through its thread's
/// message queue) until nobody needs them any more.
fn run_hooks(ready: &mpsc::Sender<bool>) {
    // SAFETY: the hook procedures are `extern "system"` functions of this module with the
    // expected signatures; both hooks are removed before the thread ends.
    unsafe {
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0);
        let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0);
        let hooks: Vec<HHOOK> = [&mouse, &keyboard]
            .into_iter()
            .filter_map(|hook| hook.as_ref().ok().copied())
            .collect();
        let complete = hooks.len() == 2;
        if !complete {
            tracing::warn!("Windows refused the input hook: risky actions cannot be confirmed");
        }
        SEEN.mouse_x.store(i32::MIN, Ordering::Relaxed);
        SEEN.running.store(complete, Ordering::SeqCst);
        let _ = ready.send(complete);

        if complete {
            SetTimer(None, 0, 1000, None);
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                if message.message == WM_TIMER {
                    // Under the lock, so that `arm` cannot see a watch that is about to end.
                    let _ending = START.lock().unwrap_or_else(PoisonError::into_inner);
                    if now_ms() > SEEN.armed_until.load(Ordering::SeqCst) {
                        SEEN.running.store(false, Ordering::SeqCst);
                        break;
                    }
                }
            }
        }
        for hook in hooks {
            let _ = UnhookWindowsHookEx(hook);
        }
    }
}

unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for this code Windows passes a valid `MSLLHOOKSTRUCT`.
        let event = unsafe { &*(data.0 as *const MSLLHOOKSTRUCT) };
        let injected = event.flags & LLMHF_INJECTED != 0;
        if message.0 as u32 == WM_MOUSEMOVE {
            note_move(event.pt.x, event.pt.y, injected);
        } else {
            note_button(event.pt.x, event.pt.y, injected);
        }
    }
    // SAFETY: passes on exactly what was received.
    unsafe { CallNextHookEx(None, code, message, data) }
}

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for this code Windows passes a valid `KBDLLHOOKSTRUCT`.
        let event = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        if !event.flags.contains(LLKHF_UP) {
            note_key(event.vkCode as u16, event.flags.contains(LLKHF_INJECTED));
        }
    }
    // SAFETY: passes on exactly what was received.
    unsafe { CallNextHookEx(None, code, message, data) }
}

fn note_move(x: i32, y: i32, injected: bool) {
    let now = now_ms();
    let from_x = SEEN.mouse_x.swap(x, Ordering::Relaxed);
    let from_y = SEEN.mouse_y.swap(y, Ordering::Relaxed);
    if injected || from_x == i32::MIN {
        return;
    }
    let before = SEEN.move_time.swap(now, Ordering::Relaxed);
    if now.saturating_sub(before) > MOVE_WINDOW_MS {
        SEEN.moved.store(0, Ordering::Relaxed);
    }
    let step = (x - from_x).abs() + (y - from_y).abs();
    if SEEN.moved.fetch_add(step, Ordering::Relaxed) + step >= MOVE_THRESHOLD_PX {
        SEEN.activity.store(now, Ordering::Relaxed);
    }
}

fn note_button(x: i32, y: i32, injected: bool) {
    let now = now_ms();
    SEEN.click_x.store(x, Ordering::Relaxed);
    SEEN.click_y.store(y, Ordering::Relaxed);
    SEEN.click_injected.store(injected, Ordering::Relaxed);
    SEEN.click_time.store(now, Ordering::SeqCst);
    if !injected {
        SEEN.activity.store(now, Ordering::Relaxed);
    }
}

fn note_key(key: u16, injected: bool) {
    let now = now_ms();
    if key == VK_RETURN.0 || key == VK_SPACE.0 {
        SEEN.confirm_key_injected.store(injected, Ordering::Relaxed);
        SEEN.confirm_key_time.store(now, Ordering::SeqCst);
    }
    if injected {
        return;
    }
    SEEN.activity.store(now, Ordering::Relaxed);
    if key == VK_ESCAPE.0 {
        let before = SEEN.escape_time.swap(now, Ordering::Relaxed);
        if before != 0 && now - before <= DOUBLE_ESCAPE_MS {
            SEEN.escape_time.store(0, Ordering::Relaxed);
            SEEN.panics.fetch_add(1, Ordering::SeqCst);
            // Not on this thread: Windows drops a hook that takes long to return.
            std::thread::spawn(|| {
                if let Some(handler) = ON_PANIC.get() {
                    handler();
                }
            });
        }
    }
}

/// How long ago the user last used the mouse or the keyboard, as far as it was watched.
pub fn user_idle_for() -> Option<Duration> {
    match SEEN.activity.load(Ordering::Relaxed) {
        0 => None,
        at => Some(Duration::from_millis(now_ms().saturating_sub(at))),
    }
}

/// A moment to compare later user activity with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment(u64);

pub fn moment() -> Moment {
    Moment(now_ms())
}

/// Whether the user used the mouse or the keyboard after `moment`.
pub fn user_acted_since(moment: Moment) -> bool {
    SEEN.activity.load(Ordering::Relaxed) > moment.0
}

/// How often Escape was pressed twice so far; a changed number means "stop".
pub fn panic_count() -> u32 {
    SEEN.panics.load(Ordering::SeqCst)
}

/// Whether the user's own hand just pressed a button inside `area` or, with `area` in front,
/// Enter or Space. The most recent click must be the real one: a real click elsewhere does not
/// lend its authority to an injected one.
pub fn physically_confirmed(area: Rect, in_front: bool, within: Duration) -> bool {
    let recent = |at: u64| at != 0 && now_ms().saturating_sub(at) <= within.as_millis() as u64;

    let click = SEEN.click_time.load(Ordering::SeqCst);
    let (x, y) = (
        SEEN.click_x.load(Ordering::Relaxed),
        SEEN.click_y.load(Ordering::Relaxed),
    );
    let inside = x >= area.x && y >= area.y && x < area.x + area.width && y < area.y + area.height;
    if recent(click) && inside && !SEEN.click_injected.load(Ordering::Relaxed) {
        return true;
    }

    in_front
        && recent(SEEN.confirm_key_time.load(Ordering::SeqCst))
        && !SEEN.confirm_key_injected.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test, because the recorded state is shared by the whole process.
    #[test]
    fn only_the_users_own_input_counts() {
        let card = Rect::new(100, 100, 300, 200);
        let window = Duration::from_secs(2);

        assert!(!physically_confirmed(card, true, window), "nothing yet");

        note_button(150, 150, true);
        assert!(!physically_confirmed(card, true, window), "injected click");

        note_button(5, 5, false);
        assert!(!physically_confirmed(card, true, window), "real, elsewhere");

        note_button(150, 150, false);
        assert!(physically_confirmed(card, false, window), "real click");

        note_button(150, 150, true);
        assert!(
            !physically_confirmed(card, false, window),
            "an injected click after a real one"
        );

        note_key(VK_RETURN.0, true);
        assert!(!physically_confirmed(card, true, window), "injected Enter");
        note_key(VK_RETURN.0, false);
        assert!(physically_confirmed(card, true, window), "real Enter");
        assert!(
            !physically_confirmed(card, false, window),
            "Enter in another window"
        );

        // Movement: the assistant's own does not count, a nudge does not, using the mouse does.
        let before = moment();
        std::thread::sleep(Duration::from_millis(3));
        note_move(0, 0, true);
        note_move(400, 400, true);
        note_move(403, 400, false);
        assert!(!user_acted_since(before));
        note_move(440, 400, false);
        assert!(user_acted_since(before));
        assert!(user_idle_for().is_some_and(|idle| idle < window));

        let panics = panic_count();
        note_key(VK_ESCAPE.0, true);
        note_key(VK_ESCAPE.0, true);
        assert_eq!(panic_count(), panics, "injected Escape");
        note_key(VK_ESCAPE.0, false);
        note_key(VK_ESCAPE.0, false);
        assert_eq!(panic_count(), panics + 1);
        note_key(VK_ESCAPE.0, false);
        assert_eq!(panic_count(), panics + 1, "a third press starts over");
    }
}
