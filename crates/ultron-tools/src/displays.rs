//! The user's screens: how many there are, which one is the main one, how they are arranged,
//! and what "the left screen" or "the other screen" means. Also moves windows between them.

use std::time::{Duration, Instant};

use ultron_core::Rect;
use ultron_core::text::fold_tr;
use windows::Win32::UI::WindowsAndMessaging::{
    SW_MAXIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow,
};

use crate::capture::{self, MonitorArea};
use crate::windows_list::{self, WindowId, WindowInfo};

/// One line per screen for the model's instructions and for screenshots.
pub fn describe_layout(monitors: &[MonitorArea]) -> String {
    let mut out = format!(
        "{} screen{} connected:",
        monitors.len(),
        if monitors.len() == 1 { "" } else { "s" }
    );
    for monitor in monitors {
        out.push_str(&format!(
            "\n- Screen {}: {}x{}{}{}",
            monitor.number,
            monitor.rect.width,
            monitor.rect.height,
            if monitor.rect.height > monitor.rect.width {
                " (portrait)"
            } else {
                ""
            },
            if monitor.primary {
                ", the main screen"
            } else {
                ""
            },
        ));
        let sides = sides_of(monitors, monitor);
        if !sides.is_empty() {
            out.push_str(&format!(", {}", sides.join(" and ")));
        }
    }
    out
}

/// Where a screen sits among the others, in words.
fn sides_of(monitors: &[MonitorArea], monitor: &MonitorArea) -> Vec<&'static str> {
    if monitors.len() < 2 {
        return Vec::new();
    }
    let mut sides = Vec::new();
    for (name, side) in [
        ("leftmost", Side::Left),
        ("rightmost", Side::Right),
        ("topmost", Side::Top),
        ("bottommost", Side::Bottom),
    ] {
        if extreme(monitors, side).is_some_and(|found| found.number == monitor.number) {
            sides.push(name);
        }
    }
    sides
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// The screen furthest to one side, or `None` when the screens are not arranged along that
/// axis: two screens next to each other have no "upper" one, even if they are a little offset.
fn extreme(monitors: &[MonitorArea], side: Side) -> Option<MonitorArea> {
    type Edge = fn(&Rect) -> i32;
    let (start, size): (Edge, Edge) = match side {
        Side::Left | Side::Right => (|r| r.x, |r| r.width),
        Side::Top | Side::Bottom => (|r| r.y, |r| r.height),
    };
    let end = |r: &Rect| start(r) + size(r);
    let separated = monitors.iter().any(|a| {
        monitors
            .iter()
            .any(|b| end(&a.rect) <= start(&b.rect) + size(&b.rect) / 10)
    });
    if !separated {
        return None;
    }
    let centre = |m: &&MonitorArea| start(&m.rect) * 2 + size(&m.rect);
    match side {
        Side::Left | Side::Top => monitors.iter().min_by_key(centre),
        Side::Right | Side::Bottom => monitors.iter().max_by_key(centre),
    }
    .copied()
}

/// Finds the screen that `wanted` names: a number, "main", a side, or "other" (the one
/// `current` is not). Turkish and English.
pub fn pick(
    monitors: &[MonitorArea],
    wanted: &str,
    current: Option<Rect>,
) -> Result<MonitorArea, String> {
    let words = fold_tr(wanted);
    let has = |stems: &[&str]| {
        words
            .split(' ')
            .any(|word| stems.iter().any(|stem| word.starts_with(stem)))
    };
    let missing = |what: &str| {
        Err(format!(
            "there is no {what} screen. {}",
            describe_layout(monitors)
        ))
    };

    let digits: String = words.chars().filter(char::is_ascii_digit).collect();
    if let Ok(number) = digits.parse::<usize>() {
        return match monitors.iter().find(|m| m.number == number) {
            Some(found) => Ok(*found),
            None => missing(&format!("number {number}")),
        };
    }

    for (stems, side, name) in [
        (&["sol", "left"][..], Side::Left, "left"),
        (&["sag", "right"][..], Side::Right, "right"),
        (&["ust", "yukari", "top", "upper"][..], Side::Top, "upper"),
        (
            &["alt", "asagi", "bottom", "lower"][..],
            Side::Bottom,
            "lower",
        ),
    ] {
        if has(stems) {
            return match extreme(monitors, side) {
                Some(found) => Ok(found),
                None => missing(name),
            };
        }
    }
    if has(&["diger", "obur", "oteki", "other", "ikinci", "second"]) {
        let here = current.or_else(|| monitors.iter().find(|m| m.primary).map(|m| m.rect));
        return match monitors.iter().find(|m| Some(m.rect) != here) {
            Some(found) => Ok(*found),
            None => missing("other"),
        };
    }
    if has(&["ana", "birincil", "main", "primary", "asil"]) {
        return match monitors.iter().find(|m| m.primary) {
            Some(found) => Ok(*found),
            None => missing("main"),
        };
    }
    if has(&["bu", "ayni", "current", "this", "active", "aktif"])
        && let Some(found) = monitors.iter().find(|m| Some(m.rect) == current)
    {
        return Ok(*found);
    }
    Err(format!(
        "unknown screen `{wanted}`; use a number, left, right, main or other. {}",
        describe_layout(monitors)
    ))
}

/// Where a window of `size` goes on the target screen: the same relative position as before,
/// shrunk to fit, with its title bar reachable.
fn place(window: Rect, from: Rect, to: Rect) -> Rect {
    let width = window.width.min(to.width * 95 / 100);
    let height = window.height.min(to.height * 92 / 100);
    let along = |start: i32, size: i32, from_start: i32, from_size: i32, free: i32| -> i32 {
        let room = (from_size - size).max(1);
        let share = f64::from((start - from_start).clamp(0, room)) / f64::from(room);
        (f64::from(free.max(0)) * share).round() as i32
    };
    Rect::new(
        to.x + along(window.x, window.width, from.x, from.width, to.width - width),
        to.y + along(
            window.y,
            window.height,
            from.y,
            from.height,
            to.height - height,
        ),
        width,
        height,
    )
}

/// Moves a window to a screen, keeps it maximised if it was, and checks that it arrived.
pub fn move_window(window: &WindowInfo, target: MonitorArea) -> Result<(), String> {
    let from = capture::monitor_of_window(window.id).unwrap_or(window.rect);
    if from == target.rect && !window.minimized {
        return Ok(());
    }
    let hwnd = window.id.hwnd();
    // SAFETY: requests about a window handle; a stale one makes them fail.
    unsafe {
        // A maximised window belongs to its screen: restore, move, maximise again.
        if window.minimized || window.maximized {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            std::thread::sleep(Duration::from_millis(120));
        }
    }
    let now = windows_list::describe(window.id).ok_or("that window no longer exists")?;
    let goal = place(now.rect, from, target.rect);
    // Crossing to a screen with another scale makes many programs resize themselves in the
    // middle of the move; the second pass settles the size.
    for _ in 0..2 {
        // SAFETY: as above.
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                goal.x,
                goal.y,
                goal.width,
                goal.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .map_err(|error| {
            format!(
                "`{}` could not be moved ({error}); a program that runs as administrator \
                 cannot be moved",
                window.title
            )
        })?;
        std::thread::sleep(Duration::from_millis(60));
    }
    if window.maximized {
        // SAFETY: as above.
        let _ = unsafe { ShowWindow(hwnd, SW_MAXIMIZE) };
    }
    if arrived(window.id, target.rect, Duration::from_millis(800)) {
        Ok(())
    } else {
        Err(format!(
            "`{}` did not move to screen {}",
            window.title, target.number
        ))
    }
}

fn arrived(window: WindowId, target: Rect, patience: Duration) -> bool {
    let deadline = Instant::now() + patience;
    loop {
        if capture::monitor_of_window(window) == Some(target) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(number: usize, rect: Rect, primary: bool) -> MonitorArea {
        MonitorArea {
            number,
            rect,
            primary,
        }
    }

    /// The development machine: a landscape main screen and a portrait one to its left.
    fn two() -> Vec<MonitorArea> {
        vec![
            screen(1, Rect::new(0, 0, 1920, 1080), true),
            screen(2, Rect::new(-1080, -383, 1080, 1920), false),
        ]
    }

    fn number(monitors: &[MonitorArea], wanted: &str, current: Option<Rect>) -> Option<usize> {
        pick(monitors, wanted, current).ok().map(|m| m.number)
    }

    #[test]
    fn understands_how_people_name_their_screens() {
        let screens = two();
        for (wanted, expected) in [
            ("sol", 2),
            ("soldaki ekran", 2),
            ("left", 2),
            ("sağ", 1),
            ("sağdaki", 1),
            ("ana ekran", 1),
            ("main", 1),
            ("asıl ekran", 1),
            ("2", 2),
            ("ekran 2", 2),
            ("1. ekran", 1),
            ("diğer", 2),
            ("ikinci ekran", 2),
        ] {
            assert_eq!(number(&screens, wanted, None), Some(expected), "{wanted}");
        }
        assert_eq!(number(&screens, "diğer", Some(screens[1].rect)), Some(1));
        assert_eq!(number(&screens, "bu ekran", Some(screens[1].rect)), Some(2));
    }

    #[test]
    fn says_so_when_there_is_no_such_screen() {
        let error = pick(&two(), "3", None).unwrap_err();
        assert!(error.contains("no number 3 screen") && error.contains("2 screens"));
        // Next to each other, only a little offset: nobody would call one the upper one.
        assert!(pick(&two(), "üst", None).is_err());
        assert!(pick(&two()[..1], "sol", None).is_err());
        assert!(pick(&two()[..1], "diğer", None).is_err());
        assert!(pick(&two(), "mutfak", None).is_err());
    }

    #[test]
    fn stacked_screens_have_an_upper_and_a_lower_one() {
        let screens = [
            screen(1, Rect::new(0, 0, 1920, 1080), true),
            screen(2, Rect::new(0, -1080, 1920, 1080), false),
        ];
        assert_eq!(number(&screens, "üstteki", None), Some(2));
        assert_eq!(number(&screens, "alttaki", None), Some(1));
        assert_eq!(number(&screens, "sol", None), None);
    }

    #[test]
    fn the_layout_reads_like_a_description() {
        assert_eq!(
            describe_layout(&two()),
            "2 screens connected:\n\
             - Screen 1: 1920x1080, the main screen, rightmost\n\
             - Screen 2: 1080x1920 (portrait), leftmost"
        );
        assert_eq!(
            describe_layout(&two()[..1]),
            "1 screen connected:\n- Screen 1: 1920x1080, the main screen"
        );
    }

    #[test]
    fn a_moved_window_fits_and_keeps_its_relative_place() {
        let (main, left) = (two()[0].rect, two()[1].rect);
        // Bottom right on the main screen stays bottom right on the left one.
        assert_eq!(
            place(Rect::new(1120, 480, 800, 600), main, left),
            Rect::new(-800, 937, 800, 600)
        );
        // Too wide for the portrait screen.
        let wide = place(Rect::new(0, 0, 1900, 1000), main, left);
        assert_eq!((wide.x, wide.y, wide.width), (-1080, -383, 1026));
        assert!(wide.x + wide.width <= left.x + left.width);
    }
}
