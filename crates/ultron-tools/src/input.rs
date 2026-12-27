//! Mouse and keyboard, the way a person would use them.
//!
//! Everything goes through `SendInput`. The pointer glides instead of jumping (hover effects
//! work, and the user sees what happens), keys carry their scan codes (some programs ignore
//! events without), and text is sent as Unicode in small portions, so that a program that is
//! busy does not lose letters and typing can stop in the middle.

use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::Value;
use ultron_core::Rect;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

use crate::capture::virtual_desktop_rect;

/// Marks our own events (`dwExtraInfo`), for whoever wants to tell them apart.
const SIGNATURE: usize = 0x554C_5452;

const GLIDE: Duration = Duration::from_millis(140);
const GLIDE_STEP: Duration = Duration::from_millis(10);
/// UTF-16 units per `SendInput` call while typing.
const TYPE_PORTION: usize = 24;
const TYPE_PAUSE: Duration = Duration::from_millis(12);

/// The most a single call may type; more belongs on the clipboard or in a file.
pub const MAX_TYPED_CHARS: usize = 6000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

/// One thing to do with the mouse or the keyboard. Points are on the `0..=999` grid of the last
/// whole-screen picture.
#[derive(Debug, Clone, PartialEq)]
pub enum ComputerAction {
    Click {
        at: (f64, f64),
        button: MouseButton,
        count: u8,
        /// Keys held during the click, such as Ctrl to select several items.
        holding: Vec<String>,
    },
    Move {
        at: (f64, f64),
    },
    Drag {
        from: (f64, f64),
        to: (f64, f64),
    },
    Scroll {
        at: Option<(f64, f64)>,
        /// Wheel notches; positive scrolls down and right, as a reader would say it.
        down: i32,
        right: i32,
    },
    Type {
        text: String,
        /// Press Enter afterwards.
        submit: bool,
    },
    Keys {
        /// Pressed together, for example `["Ctrl", "S"]`.
        chord: Vec<String>,
        repeat: u8,
    },
    Wait {
        ms: u64,
    },
}

impl ComputerAction {
    /// Reads the arguments a model sent. Forgiving about the many spellings models use for the
    /// same thing, strict about what is missing.
    pub fn from_args(args: &Value) -> Result<Self, String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or("missing `action`")?
            .to_ascii_lowercase();
        let at = || point(args, "x", "y").ok_or_else(|| format!("`{action}` needs `x` and `y`"));
        let click = |button, count| {
            Ok(ComputerAction::Click {
                at: at()?,
                button,
                count,
                holding: key_list(args.get("holding")),
            })
        };
        match action.as_str() {
            "click" | "left_click" => {
                let button = match args.get("button").and_then(Value::as_str) {
                    Some("right") => MouseButton::Right,
                    Some("middle") => MouseButton::Middle,
                    _ => MouseButton::Left,
                };
                let count = number(args.get("count")).unwrap_or(1.0).clamp(1.0, 3.0) as u8;
                click(button, count)
            }
            "double_click" => click(MouseButton::Left, 2),
            "triple_click" => click(MouseButton::Left, 3),
            "right_click" => click(MouseButton::Right, 1),
            "middle_click" => click(MouseButton::Middle, 1),
            "move" | "hover" | "mouse_move" => Ok(ComputerAction::Move { at: at()? }),
            "drag" | "drag_and_drop" => {
                let from = point(args, "from_x", "from_y").or_else(|| point(args, "x", "y"));
                let to = point(args, "to_x", "to_y");
                match (from, to) {
                    (Some(from), Some(to)) => Ok(ComputerAction::Drag { from, to }),
                    _ => Err("`drag` needs `from_x`, `from_y`, `to_x` and `to_y`".to_owned()),
                }
            }
            "scroll" => {
                let amount = number(args.get("amount")).unwrap_or(5.0).abs().max(1.0) as i32;
                let (down, right) = match args.get("direction").and_then(Value::as_str) {
                    Some("up") => (-amount, 0),
                    Some("left") => (0, -amount),
                    Some("right") => (0, amount),
                    _ => (amount, 0),
                };
                Ok(ComputerAction::Scroll {
                    at: point(args, "x", "y"),
                    down: down.clamp(-30, 30),
                    right: right.clamp(-30, 30),
                })
            }
            "type" => {
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .ok_or("`type` needs `text`")?;
                if text.chars().count() > MAX_TYPED_CHARS {
                    return Err(format!(
                        "that is too long to type (limit {MAX_TYPED_CHARS} characters); put it \
                         on the clipboard with clipboard_write and press Ctrl+V"
                    ));
                }
                Ok(ComputerAction::Type {
                    text: text.to_owned(),
                    submit: args.get("submit").and_then(Value::as_bool).unwrap_or(false),
                })
            }
            "press_key" | "key" | "hotkey" | "keys" => {
                let chord = [args.get("keys"), args.get("key")]
                    .into_iter()
                    .map(key_list)
                    .find(|keys| !keys.is_empty())
                    .ok_or("`press_key` needs `keys`, for example [\"Ctrl\", \"S\"]")?;
                for key in &chord {
                    if key_code(key).is_none() {
                        return Err(format!("unknown key `{key}`"));
                    }
                }
                Ok(ComputerAction::Keys {
                    chord,
                    repeat: number(args.get("repeat")).unwrap_or(1.0).clamp(1.0, 50.0) as u8,
                })
            }
            "wait" => Ok(ComputerAction::Wait {
                ms: number(args.get("ms"))
                    .unwrap_or(1000.0)
                    .clamp(50.0, 10_000.0) as u64,
            }),
            other => Err(format!(
                "unknown action `{other}`; use click, double_click, right_click, move, drag, \
                 scroll, type, press_key or wait"
            )),
        }
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .filter(|number| number.is_finite())
}

fn point(args: &Value, x: &str, y: &str) -> Option<(f64, f64)> {
    if let (Some(x), Some(y)) = (number(args.get(x)), number(args.get(y))) {
        return Some((x, y));
    }
    let pair = args.get("coordinate").filter(|_| x == "x")?.as_array()?;
    Some((number(pair.first())?, number(pair.get(1))?))
}

/// Keys given as a list, as one name, or joined with `+`.
fn key_list(value: Option<&Value>) -> Vec<String> {
    let split = |text: &str| -> Vec<String> {
        let text = text.trim();
        // "+" alone is the plus key.
        if text.chars().count() <= 1 {
            return vec![text.to_owned()];
        }
        text.split('+').map(|key| key.trim().to_owned()).collect()
    };
    let keys: Vec<String> = match value {
        Some(Value::String(text)) => split(text),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .flat_map(split)
            .collect(),
        _ => Vec::new(),
    };
    keys.into_iter().filter(|key| !key.is_empty()).collect()
}

/// `SendInput` wants a pixel as a fraction of the whole desktop in 65536 steps. Rounded up, so
/// that Windows' own rounding down lands on exactly this pixel.
fn to_absolute(x: i32, y: i32, desktop: Rect) -> (i32, i32) {
    let along = |value: i32, start: i32, size: i32| -> i32 {
        let size = i64::from(size.max(1));
        let offset = i64::from(value - start).clamp(0, size - 1);
        ((offset * 65536 + size - 1) / size) as i32
    };
    (
        along(x, desktop.x, desktop.width),
        along(y, desktop.y, desktop.height),
    )
}

fn send(inputs: &[INPUT]) -> Result<(), String> {
    // SAFETY: a slice of fully initialised `INPUT` structures and their true size.
    let accepted = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if accepted as usize == inputs.len() {
        Ok(())
    } else {
        Err("Windows blocked the input (a permission prompt or the lock screen is open)".to_owned())
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, x: i32, y: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: x,
                dy: y,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: SIGNATURE,
            },
        },
    }
}

fn pointer() -> Option<(i32, i32)> {
    let mut at = POINT::default();
    // SAFETY: writes a point into a local variable.
    unsafe { GetCursorPos(&mut at) }.ok()?;
    Some((at.x, at.y))
}

fn jump(x: i32, y: i32) -> Result<(), String> {
    let (dx, dy) = to_absolute(x, y, virtual_desktop_rect());
    let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    send(&[mouse(flags, dx, dy, 0)])
}

/// Moves the pointer to a desktop pixel along a straight line, slowing down at the end.
pub fn glide_to(x: i32, y: i32) -> Result<(), String> {
    if let Some((from_x, from_y)) = pointer() {
        let steps = (GLIDE.as_millis() / GLIDE_STEP.as_millis()) as i32;
        if (x - from_x).abs() + (y - from_y).abs() > 8 {
            for step in 1..steps {
                let left = 1.0 - f64::from(step) / f64::from(steps);
                let done = 1.0 - left * left * left;
                jump(
                    from_x + (f64::from(x - from_x) * done).round() as i32,
                    from_y + (f64::from(y - from_y) * done).round() as i32,
                )?;
                sleep(GLIDE_STEP);
            }
        }
    }
    jump(x, y)?;
    sleep(Duration::from_millis(20));
    if pointer().is_some_and(|at| at != (x, y)) {
        // Between screens of different scale the last pixel can be off.
        // SAFETY: takes two numbers.
        let _ = unsafe { SetCursorPos(x, y) };
        sleep(Duration::from_millis(15));
    }
    Ok(())
}

/// Presses a mouse button at a desktop pixel.
pub fn click_at(
    x: i32,
    y: i32,
    button: MouseButton,
    count: u8,
    holding: &[String],
) -> Result<(), String> {
    let held = key_codes(holding)?;
    glide_to(x, y)?;
    let (down, up) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    with_keys_held(&held, || {
        for index in 0..count.clamp(1, 3) {
            if index > 0 {
                // Well inside the double-click time, but two separate clicks.
                sleep(Duration::from_millis(70));
            }
            send(&[mouse(down, 0, 0, 0)])?;
            sleep(Duration::from_millis(30));
            send(&[mouse(up, 0, 0, 0)])?;
        }
        Ok(())
    })
}

pub fn drag(from: (i32, i32), to: (i32, i32)) -> Result<(), String> {
    glide_to(from.0, from.1)?;
    send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0, 0, 0)])?;
    sleep(Duration::from_millis(90));
    // Many programs only start a drag once the pointer has moved a little.
    let moved = (|| {
        jump(
            from.0 + 6 * (to.0 - from.0).signum(),
            from.1 + 6 * (to.1 - from.1).signum(),
        )?;
        sleep(Duration::from_millis(50));
        for step in 1..=24 {
            jump(
                from.0 + (to.0 - from.0) * step / 24,
                from.1 + (to.1 - from.1) * step / 24,
            )?;
            sleep(Duration::from_millis(14));
        }
        // Drop targets need a moment to notice what hovers over them.
        sleep(Duration::from_millis(120));
        Ok(())
    })();
    // The button must come up again whatever happened in between.
    send(&[mouse(MOUSEEVENTF_LEFTUP, 0, 0, 0)])?;
    moved
}

pub fn scroll(down: i32, right: i32) -> Result<(), String> {
    const NOTCH: i32 = 120;
    for (flags, total) in [(MOUSEEVENTF_WHEEL, -down), (MOUSEEVENTF_HWHEEL, right)] {
        for _ in 0..total.abs() {
            send(&[mouse(flags, 0, 0, NOTCH * total.signum())])?;
            sleep(Duration::from_millis(18));
        }
    }
    Ok(())
}

/// Keys that share a scan code with the numeric keypad and need the "extended" mark.
fn is_extended(key: VIRTUAL_KEY) -> bool {
    matches!(
        key,
        VK_LEFT
            | VK_RIGHT
            | VK_UP
            | VK_DOWN
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_INSERT
            | VK_DELETE
            | VK_SNAPSHOT
            | VK_DIVIDE
            | VK_NUMLOCK
            | VK_LWIN
            | VK_RWIN
            | VK_APPS
            | VK_RMENU
            | VK_RCONTROL
            | VK_MEDIA_PLAY_PAUSE
            | VK_MEDIA_NEXT_TRACK
            | VK_MEDIA_PREV_TRACK
            | VK_VOLUME_UP
            | VK_VOLUME_DOWN
            | VK_VOLUME_MUTE
    )
}

fn key(code: VIRTUAL_KEY, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if is_extended(code) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: code,
                // SAFETY: a table lookup without pointers.
                wScan: unsafe { MapVirtualKeyW(u32::from(code.0), MAPVK_VK_TO_VSC) } as u16,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: SIGNATURE,
            },
        },
    }
}

fn unicode(unit: u16, up: bool) -> INPUT {
    let mut flags = KEYEVENTF_UNICODE;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: SIGNATURE,
            },
        },
    }
}

fn key_codes(names: &[String]) -> Result<Vec<VIRTUAL_KEY>, String> {
    names
        .iter()
        .map(|name| key_code(name).ok_or_else(|| format!("unknown key `{name}`")))
        .collect()
}

/// Runs `action` with keys held down and releases them whatever happens.
fn with_keys_held(
    keys: &[VIRTUAL_KEY],
    action: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let mut result = Ok(());
    for code in keys {
        result = result.and_then(|()| send(&[key(*code, false)]));
        sleep(Duration::from_millis(15));
    }
    let result = result.and_then(|()| action());
    for code in keys.iter().rev() {
        let released = send(&[key(*code, true)]);
        if result.is_ok() {
            released?;
        }
    }
    result
}

/// Presses keys together, `repeat` times.
pub fn press_chord(names: &[String], repeat: u8) -> Result<(), String> {
    let codes = key_codes(names)?;
    let Some((last, held)) = codes.split_last() else {
        return Err("no key was given".to_owned());
    };
    with_keys_held(held, || {
        for index in 0..repeat.max(1) {
            if index > 0 {
                sleep(Duration::from_millis(35));
            }
            send(&[key(*last, false)])?;
            sleep(Duration::from_millis(25));
            send(&[key(*last, true)])?;
        }
        Ok(())
    })
}

/// Taps a key that needs no name from a model (media keys).
pub fn tap(code: VIRTUAL_KEY) -> Result<(), String> {
    send(&[key(code, false), key(code, true)])
}

/// An event no program reacts to (an unassigned key code). Makes Ultron the source of the last
/// input, which is what Windows asks for before it lets a program change the window in front.
pub fn nudge() {
    let unassigned = VIRTUAL_KEY(0xE8);
    let _ = send(&[key(unassigned, false), key(unassigned, true)]);
}

/// Types text. `keep_going` is asked between portions; typing stops with its reason when it
/// returns one.
pub fn type_text(
    text: &str,
    mut keep_going: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let text = text.replace("\r\n", "\n");
    let mut portion: Vec<INPUT> = Vec::with_capacity(TYPE_PORTION * 2);
    let mut flush = |portion: &mut Vec<INPUT>| -> Result<(), String> {
        if portion.is_empty() {
            return Ok(());
        }
        keep_going()?;
        send(portion)?;
        portion.clear();
        sleep(TYPE_PAUSE);
        Ok(())
    };
    for symbol in text.chars() {
        // Line breaks and tabs only work as real keys.
        let as_key = match symbol {
            '\n' | '\r' => Some(VK_RETURN),
            '\t' => Some(VK_TAB),
            _ => None,
        };
        if let Some(code) = as_key {
            flush(&mut portion)?;
            tap(code)?;
            sleep(TYPE_PAUSE);
            continue;
        }
        // Both halves of a surrogate pair have to stay in one portion.
        for unit in symbol.encode_utf16(&mut [0; 2]) {
            portion.push(unicode(*unit, false));
            portion.push(unicode(*unit, true));
        }
        if portion.len() >= TYPE_PORTION * 2 {
            flush(&mut portion)?;
        }
    }
    flush(&mut portion)
}

/// Waits until the user has let go of Ctrl, Alt, Shift and Windows: held by a real finger they
/// would turn our letters into shortcuts.
pub fn wait_for_free_modifiers() -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        // SAFETY: reads the state of a key by number.
        let held = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
            .into_iter()
            .any(|code| unsafe { GetAsyncKeyState(i32::from(code.0)) } < 0);
        if !held {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("the user is holding Ctrl, Alt, Shift or Windows down".to_owned());
        }
        sleep(Duration::from_millis(40));
    }
}

/// The virtual key for a name as people and models write it.
pub fn key_code(name: &str) -> Option<VIRTUAL_KEY> {
    let trimmed = name.trim();
    let mut symbols = trimmed.chars();
    if let (Some(symbol), None) = (symbols.next(), symbols.next()) {
        let upper = symbol.to_ascii_uppercase();
        if upper.is_ascii_uppercase() || upper.is_ascii_digit() {
            return Some(VIRTUAL_KEY(upper as u16));
        }
        // Punctuation sits on different keys on different layouts: ask the active one.
        // SAFETY: a lookup without pointers.
        let found = unsafe { VkKeyScanW(symbol as u32 as u16) };
        return (found != -1 && symbol != ' ').then_some(VIRTUAL_KEY(found as u16 & 0xFF));
    }

    let folded: String = trimmed
        .chars()
        .filter(|c| !matches!(c, '_' | '-' | ' '))
        .collect::<String>()
        .to_ascii_lowercase();
    if let Some(number) = folded.strip_prefix('f')
        && let Ok(number) = number.parse::<u16>()
        && (1..=24).contains(&number)
    {
        return Some(VIRTUAL_KEY(VK_F1.0 + number - 1));
    }
    Some(match folded.as_str() {
        "ctrl" | "control" | "ctl" | "leftctrl" | "controlleft" => VK_CONTROL,
        "alt" | "menu" | "option" | "altleft" => VK_MENU,
        "altgr" | "altright" => VK_RMENU,
        "shift" | "shiftleft" => VK_SHIFT,
        "win" | "windows" | "windowskey" | "lwin" | "super" | "meta" | "cmd" | "command"
        | "metaleft" => VK_LWIN,
        "enter" | "return" | "numpadenter" => VK_RETURN,
        "esc" | "escape" => VK_ESCAPE,
        "tab" => VK_TAB,
        "space" | "spacebar" => VK_SPACE,
        "backspace" | "back" => VK_BACK,
        "delete" | "del" => VK_DELETE,
        "insert" | "ins" => VK_INSERT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" | "pgup" | "prior" => VK_PRIOR,
        "pagedown" | "pgdn" | "pgdown" | "next" => VK_NEXT,
        "up" | "arrowup" | "uparrow" => VK_UP,
        "down" | "arrowdown" | "downarrow" => VK_DOWN,
        "left" | "arrowleft" | "leftarrow" => VK_LEFT,
        "right" | "arrowright" | "rightarrow" => VK_RIGHT,
        "printscreen" | "prtsc" | "prtscn" => VK_SNAPSHOT,
        "apps" | "contextmenu" => VK_APPS,
        "capslock" => VK_CAPITAL,
        "plus" => VK_OEM_PLUS,
        "minus" => VK_OEM_MINUS,
        "comma" => VK_OEM_COMMA,
        "period" | "dot" => VK_OEM_PERIOD,
        "playpause" | "mediaplaypause" => VK_MEDIA_PLAY_PAUSE,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_pixel_survives_the_trip_through_sendinput_units() {
        // Main screen plus a portrait one to its left and above.
        let desktop = Rect::new(-1080, -383, 3000, 1920);
        for x in (-1080..1920).step_by(7).chain([1919]) {
            let (dx, _) = to_absolute(x, 0, desktop);
            assert_eq!(i64::from(dx) * 3000 / 65536 - 1080, i64::from(x));
        }
        for y in (-383..1537).step_by(5).chain([1536]) {
            let (_, dy) = to_absolute(0, y, desktop);
            assert_eq!(i64::from(dy) * 1920 / 65536 - 383, i64::from(y));
        }
        assert_eq!(to_absolute(-5000, -5000, desktop), (0, 0));
    }

    #[test]
    fn reads_the_spellings_models_use() {
        let read = |value| ComputerAction::from_args(&value);
        let click = |button, count| ComputerAction::Click {
            at: (500.0, 250.0),
            button,
            count,
            holding: vec![],
        };
        assert_eq!(
            read(json!({"action":"click","x":500,"y":250})),
            Ok(click(MouseButton::Left, 1))
        );
        assert_eq!(
            read(json!({"action":"click","x":"500","y":250.0,"button":"right"})),
            Ok(click(MouseButton::Right, 1))
        );
        assert_eq!(
            read(json!({"action":"double_click","coordinate":[500,250]})),
            Ok(click(MouseButton::Left, 2))
        );
        assert_eq!(
            read(json!({"action":"scroll","direction":"up","amount":3})),
            Ok(ComputerAction::Scroll {
                at: None,
                down: -3,
                right: 0
            })
        );
        let save = Ok(ComputerAction::Keys {
            chord: vec!["Ctrl".into(), "S".into()],
            repeat: 1,
        });
        assert_eq!(read(json!({"action":"hotkey","keys":["Ctrl","S"]})), save);
        assert_eq!(read(json!({"action":"press_key","key":"Ctrl+S"})), save);
        assert_eq!(
            read(json!({"action":"drag","from_x":1,"from_y":2,"to_x":3,"to_y":4})),
            Ok(ComputerAction::Drag {
                from: (1.0, 2.0),
                to: (3.0, 4.0)
            })
        );
    }

    #[test]
    fn says_what_is_missing() {
        let error = |value| ComputerAction::from_args(&value).unwrap_err();
        assert!(error(json!({"action":"click","x":5})).contains("`x` and `y`"));
        assert!(error(json!({"action":"type"})).contains("text"));
        assert!(error(json!({"action":"press_key","key":"Banana"})).contains("Banana"));
        assert!(error(json!({"action":"fly"})).contains("fly"));
        assert!(error(json!({})).contains("action"));
        let long = "a".repeat(MAX_TYPED_CHARS + 1);
        assert!(error(json!({"action":"type","text":long})).contains("clipboard"));
    }

    #[test]
    fn knows_the_names_of_keys() {
        assert_eq!(key_code("Windows"), Some(VK_LWIN));
        assert_eq!(key_code("Page_Down"), Some(VK_NEXT));
        assert_eq!(key_code("ArrowLeft"), Some(VK_LEFT));
        assert_eq!(key_code("F4"), Some(VK_F4));
        assert_eq!(key_code("a"), Some(VIRTUAL_KEY(0x41)));
        assert_eq!(key_code("7"), Some(VIRTUAL_KEY(0x37)));
        assert_eq!(key_code("f99"), None);
        assert_eq!(key_code(""), None);
        assert!(is_extended(VK_LEFT) && !is_extended(VK_RETURN));
    }
}
