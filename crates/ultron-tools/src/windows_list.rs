//! The windows on the desktop: which one the user means by "this window", what else is open,
//! bringing one to the front and checking that it really got there.

use std::time::{Duration, Instant};

use serde::Serialize;
use ultron_core::Rect;
use ultron_core::text::{fold_tr, fuzzy_similarity};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GA_ROOT, GWL_EXSTYLE, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, PostMessageW,
    SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SetForegroundWindow, ShowWindowAsync, WM_CLOSE,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WindowFromPoint,
};
use windows::core::{BOOL, PWSTR};

/// A window handle as a plain number, so that it can travel between threads and to models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct WindowId(pub isize);

impl WindowId {
    pub fn hwnd(self) -> HWND {
        HWND(self.0 as *mut _)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WindowInfo {
    pub id: WindowId,
    pub title: String,
    /// File name of the program without `.exe`, lower case; empty when Windows does not say.
    pub process: String,
    #[serde(skip)]
    pub class: String,
    pub rect: Rect,
    pub minimized: bool,
    pub maximized: bool,
    #[serde(skip)]
    pub pid: u32,
}

/// Windows of the user's programs from front to back, without Ultron's own, without invisible,
/// cloaked (other virtual desktops, suspended Store apps) and tool windows.
pub fn user_windows() -> Vec<WindowInfo> {
    let mut handles: Vec<WindowId> = Vec::new();
    // SAFETY: the callback only runs during this call, while `handles` is alive and not used
    // otherwise.
    unsafe {
        let _ = EnumWindows(Some(collect_window), LPARAM(&raw mut handles as isize));
    }
    handles.into_iter().filter_map(user_window).collect()
}

unsafe extern "system" fn collect_window(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `Vec` that `user_windows` passed in and that outlives the
    // enumeration.
    unsafe { (*(data.0 as *mut Vec<WindowId>)).push(WindowId(hwnd.0 as isize)) };
    BOOL(1)
}

fn user_window(id: WindowId) -> Option<WindowInfo> {
    // SAFETY: queries about a window handle; a handle that went stale makes them fail.
    let ex_style = unsafe {
        if !IsWindowVisible(id.hwnd()).as_bool() {
            return None;
        }
        GetWindowLongPtrW(id.hwnd(), GWL_EXSTYLE) as u32
    };
    if ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 || is_cloaked(id) {
        return None;
    }
    let info = describe(id)?;
    let usable = !info.title.is_empty()
        && info.pid != std::process::id()
        && info.class != "Progman"
        && (info.minimized || (info.rect.width > 1 && info.rect.height > 1));
    usable.then_some(info)
}

fn is_cloaked(id: WindowId) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: the attribute is a 32-bit value and the buffer is exactly that.
    let read = unsafe {
        DwmGetWindowAttribute(
            id.hwnd(),
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    read.is_ok() && cloaked != 0
}

/// Everything about one window, or `None` when it no longer exists.
pub fn describe(id: WindowId) -> Option<WindowInfo> {
    let hwnd = id.hwnd();
    // SAFETY: queries about a window handle; the buffers are as long as their stated length.
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }
        let mut title = vec![0u16; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
        let title_len = GetWindowTextW(hwnd, &mut title).max(0) as usize;
        let mut class = [0u16; 256];
        let class_len = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        Some(WindowInfo {
            id,
            title: String::from_utf16_lossy(&title[..title_len]),
            process: process_name(pid),
            class: String::from_utf16_lossy(&class[..class_len]),
            rect: visible_rect(id),
            minimized: IsIconic(hwnd).as_bool(),
            maximized: IsZoomed(hwnd).as_bool(),
            pid,
        })
    }
}

/// The window's rectangle as it is seen, without the invisible resize border.
fn visible_rect(id: WindowId) -> Rect {
    let mut r = RECT::default();
    // SAFETY: the attribute is a `RECT` and the buffer is exactly that.
    unsafe {
        let from_dwm = DwmGetWindowAttribute(
            id.hwnd(),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            size_of::<RECT>() as u32,
        );
        if from_dwm.is_err() {
            let _ = GetWindowRect(id.hwnd(), &mut r);
        }
    }
    Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

fn process_name(pid: u32) -> String {
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: the process handle is closed again; `length` says how long the buffer is.
    let read = unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        read
    };
    if read.is_err() {
        return String::new();
    }
    let path = String::from_utf16_lossy(&buffer[..length as usize]).to_lowercase();
    let file = path.rsplit('\\').next().unwrap_or_default();
    file.strip_suffix(".exe").unwrap_or(file).to_owned()
}

/// Menus, drop-downs and tooltips-with-buttons that belong to a window: they are windows of their
/// own without a title, so nothing else lists them. Front to back.
pub fn popups_of(target: &WindowInfo) -> Vec<WindowId> {
    let mut handles: Vec<WindowId> = Vec::new();
    // SAFETY: as in `user_windows`.
    unsafe {
        let _ = EnumWindows(Some(collect_window), LPARAM(&raw mut handles as isize));
    }
    handles
        .into_iter()
        .take_while(|id| *id != target.id)
        .filter(|id| {
            // SAFETY: a query about a window handle.
            unsafe { IsWindowVisible(id.hwnd()) }.as_bool() && !is_cloaked(*id)
        })
        .filter_map(describe)
        .filter(|window| {
            window.rect.width > 8
                && window.rect.height > 8
                && window.pid != std::process::id()
                && (window.class == "#32768"
                    || (window.pid == target.pid && window.title.is_empty()))
        })
        .map(|window| window.id)
        .take(4)
        .collect()
}

/// The window in front, whatever it belongs to.
pub fn foreground() -> Option<WindowId> {
    // SAFETY: takes no arguments and returns a handle that may be null.
    let hwnd = unsafe { GetForegroundWindow() };
    (!hwnd.is_invalid()).then_some(WindowId(hwnd.0 as isize))
}

/// The window the user is working in: the one in front, or, while one of Ultron's own windows
/// or the empty desktop is in front, the first of the user's windows behind it.
pub fn target() -> Option<WindowInfo> {
    if let Some(info) = foreground().and_then(describe)
        && info.pid != std::process::id()
        && !matches!(info.class.as_str(), "Progman" | "WorkerW")
        // A menu or the Start menu has no title but is what the user looks at.
        && (info.rect.width > 1 && info.rect.height > 1)
        && info.class != "Shell_TrayWnd"
    {
        return Some(info);
    }
    user_windows().into_iter().find(|window| !window.minimized)
}

/// The top-level window at a desktop point.
pub fn at_point(x: i32, y: i32) -> Option<WindowInfo> {
    // SAFETY: takes a point by value; the root of a valid window is a valid window.
    let root = unsafe {
        let hwnd = WindowFromPoint(windows::Win32::Foundation::POINT { x, y });
        if hwnd.is_invalid() {
            return None;
        }
        GetAncestor(hwnd, GA_ROOT)
    };
    describe(WindowId(root.0 as isize))
}

/// Whether Windows will drop what we type and click there: the program runs as administrator
/// and Ultron does not.
pub fn is_out_of_reach(pid: u32) -> bool {
    // SAFETY: the pseudo handle of the current process needs no closing.
    let own = unsafe { token_is_elevated(GetCurrentProcess()) }.unwrap_or(false);
    if own || pid == 0 {
        return false;
    }
    // SAFETY: the process handle is closed again.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            // Normal programs can always be asked this much about.
            return true;
        };
        let elevated = token_is_elevated(process);
        let _ = CloseHandle(process);
        // Reading the token of a more privileged process is refused.
        elevated.unwrap_or(true)
    }
}

/// # Safety
/// `process` must be a valid process handle.
unsafe fn token_is_elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = 0u32;
    // SAFETY: the token handle is closed again and the buffer is exactly the structure asked
    // for.
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut length,
        );
        let _ = CloseHandle(token);
        read.ok()?;
    }
    Some(elevation.TokenIsElevated != 0)
}

/// Finds an open window by its number, title or program name.
pub fn find<'a>(windows: &'a [WindowInfo], wanted: &str) -> Option<&'a WindowInfo> {
    if let Ok(number) = wanted.trim().parse::<isize>()
        && let Some(window) = windows.iter().find(|window| window.id.0 == number)
    {
        return Some(window);
    }
    let query = fold_tr(wanted);
    if query.is_empty() {
        return None;
    }
    // On a tie the window further in front wins.
    let mut best: Option<(&WindowInfo, f32)> = None;
    for window in windows {
        let score = match_score(&query, &fold_tr(&window.title), &fold_tr(&window.process));
        if score >= 0.7 && best.is_none_or(|(_, highest)| score > highest) {
            best = Some((window, score));
        }
    }
    best.map(|(window, _)| window)
}

fn match_score(query: &str, title: &str, process: &str) -> f32 {
    if title == query || process == query {
        return 1.0;
    }
    let words = |text: &str| format!(" {text} ");
    if words(title).contains(&words(query)) {
        return 0.95;
    }
    if query.chars().count() >= 3 && (title.contains(query) || process.contains(query)) {
        return 0.85;
    }
    // "chrome penceresi", "not defteri uygulaması": every word of the program name was said.
    if !process.is_empty() && words(query).contains(&words(process)) {
        return 0.8;
    }
    fuzzy_similarity(query, process).max(fuzzy_similarity(query, title))
}

/// Brings a window to the front and waits until Windows confirms it.
pub fn focus(id: WindowId) -> Result<(), String> {
    let info = describe(id).ok_or("that window no longer exists")?;
    // SAFETY: requests about a window handle; a stale one makes them fail.
    unsafe {
        if info.minimized {
            let _ = ShowWindowAsync(id.hwnd(), SW_RESTORE);
        }
        let deadline = Instant::now() + Duration::from_millis(900);
        while Instant::now() < deadline {
            if foreground().is_some_and(|front| same_root(front, id)) {
                return Ok(());
            }
            // Windows only lets the program that produced the last input change the window in
            // front, so produce one that no program reacts to.
            crate::input::nudge();
            let _ = BringWindowToTop(id.hwnd());
            let _ = SetForegroundWindow(id.hwnd());
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    Err(format!(
        "Windows did not let `{}` come to the front",
        info.title
    ))
}

/// Whether both handles belong to the same top-level window.
pub fn same_root(a: WindowId, b: WindowId) -> bool {
    // SAFETY: a stale handle yields null, which never equals a live root.
    unsafe {
        let root = GetAncestor(a.hwnd(), GA_ROOT);
        !root.is_invalid() && root == GetAncestor(b.hwnd(), GA_ROOT)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    Focus,
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl WindowAction {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "focus" => Self::Focus,
            "minimize" => Self::Minimize,
            "maximize" => Self::Maximize,
            "restore" => Self::Restore,
            "close" => Self::Close,
            _ => return None,
        })
    }
}

pub fn manage(id: WindowId, action: WindowAction) -> Result<(), String> {
    let show = match action {
        WindowAction::Focus => return focus(id),
        WindowAction::Close => {
            // The program gets to ask about unsaved work, as with a click on its close button.
            // SAFETY: posts a message without pointers to a window handle.
            return unsafe { PostMessageW(Some(id.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0)) }
                .map_err(|error| format!("the window could not be closed: {error}"));
        }
        WindowAction::Minimize => SW_MINIMIZE,
        WindowAction::Maximize => SW_MAXIMIZE,
        WindowAction::Restore => SW_RESTORE,
    };
    // SAFETY: a request about a window handle; a stale one makes it fail.
    if !unsafe { IsWindow(Some(id.hwnd())) }.as_bool() {
        return Err("that window no longer exists".to_owned());
    }
    // The asynchronous form does not hang when the other program does.
    // SAFETY: as above.
    let _ = unsafe { ShowWindowAsync(id.hwnd(), show) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: isize, title: &str, process: &str) -> WindowInfo {
        WindowInfo {
            id: WindowId(id),
            title: title.to_owned(),
            process: process.to_owned(),
            class: String::new(),
            rect: Rect::new(0, 0, 100, 100),
            minimized: false,
            maximized: false,
            pid: 1,
        }
    }

    #[test]
    fn finds_a_window_by_title_program_or_number() {
        let open = [
            window(10, "Adsız - Not Defteri", "notepad"),
            window(20, "YouTube - Google Chrome", "chrome"),
            window(30, "main.rs - Ultron - Visual Studio Code", "code"),
        ];
        let found = |query: &str| find(&open, query).map(|w| w.id.0);
        assert_eq!(found("not defteri"), Some(10));
        assert_eq!(found("NOT DEFTERİ"), Some(10));
        assert_eq!(found("chrome"), Some(20));
        assert_eq!(found("youtube"), Some(20));
        assert_eq!(found("chrome penceresi"), Some(20));
        assert_eq!(found("30"), Some(30));
        assert_eq!(found("photoshop"), None);
        assert_eq!(found(""), None);
    }

    #[test]
    fn the_window_in_front_wins_a_tie() {
        let open = [
            window(1, "Belge 1 - Word", "winword"),
            window(2, "Belge 2 - Word", "winword"),
        ];
        assert_eq!(find(&open, "word").map(|w| w.id.0), Some(1));
        assert_eq!(find(&open, "belge 2").map(|w| w.id.0), Some(2));
    }
}
