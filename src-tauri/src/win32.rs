//! Win32 calls the app needs outside the overlay, wrapped so the rest of the crate stays free
//! of `unsafe`. The overlay and the global shortcuts keep their own wrappers next to them
//! (`overlay/win32.rs`, `hotkey/win32.rs`).

use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, MB_ICONERROR, MB_OK, MessageBoxW, SM_CXSMICON,
};
use windows::core::HSTRING;

/// `LOCALE_NAME_MAX_LENGTH`: the longest locale name Windows returns, terminator included.
const LOCALE_NAME_CAPACITY: usize = 85;

/// Edge of a small icon at 100 % display scaling, used when Windows cannot tell.
#[allow(dead_code)]
const DEFAULT_SMALL_ICON: u32 = 16;

/// The user's regional format as a BCP 47 tag, for example `tr-TR`. `None` if Windows cannot
/// tell.
pub fn user_locale() -> Option<String> {
    let mut buffer = [0u16; LOCALE_NAME_CAPACITY];
    // SAFETY: the buffer is valid for the call, which receives its length along with it.
    let written = unsafe { GetUserDefaultLocaleName(&mut buffer) };
    locale_from_buffer(&buffer, written)
}

/// `written` is what `GetUserDefaultLocaleName` returned: the number of characters it wrote,
/// terminating null included, or 0 when it failed.
fn locale_from_buffer(buffer: &[u16], written: i32) -> Option<String> {
    let length = usize::try_from(written).ok()?.checked_sub(1)?;
    let name = String::from_utf16(buffer.get(..length)?).ok()?;
    (!name.is_empty()).then_some(name)
}

/// A modal error box without an owner, for failures that happen before any window exists.
pub fn error_box(title: &str, text: &str) {
    // SAFETY: both strings are valid, null-terminated wide strings for the duration of the call.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(title),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// Writes a text value under `HKEY_CURRENT_USER`.
pub fn set_user_value(key: &str, name: &str, value: &str) -> windows::core::Result<()> {
    let value: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let bytes = u32::try_from(value.len() * 2).unwrap_or(0);
    // SAFETY: the data pointer and its length in bytes describe `value`, which outlives the call.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            bytes,
        )
    }
    .ok()
}

/// Removes a value under `HKEY_CURRENT_USER`. Fine if it is not there.
pub fn delete_user_value(key: &str, name: &str) -> windows::core::Result<()> {
    // SAFETY: both strings are valid for the duration of the call.
    let result =
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name)) };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    result.ok()
}

/// Edge of a small icon in physical pixels: the size the notification area draws its icons at
/// (16 at 100 % display scaling).
#[allow(dead_code)]
pub fn small_icon_size() -> u32 {
    // SAFETY: the call takes no pointers and returns 0 when it fails.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    u32::try_from(size)
        .ok()
        .filter(|size| *size > 0)
        .unwrap_or(DEFAULT_SMALL_ICON)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    #[test]
    fn the_terminating_null_is_not_part_of_the_name() {
        let buffer = wide("tr-TR");
        assert_eq!(locale_from_buffer(&buffer, 6).as_deref(), Some("tr-TR"));
    }

    #[test]
    fn a_failed_or_nonsense_call_yields_nothing() {
        let buffer = wide("tr-TR");
        assert_eq!(locale_from_buffer(&buffer, 0), None);
        assert_eq!(locale_from_buffer(&buffer, -1), None);
        // An empty name (only the terminator) is no locale.
        assert_eq!(locale_from_buffer(&buffer, 1), None);
        // A count beyond the buffer must not panic.
        assert_eq!(locale_from_buffer(&buffer, 400), None);
    }

    #[test]
    fn the_real_call_returns_a_plausible_tag() {
        // Reads a setting; it changes nothing and shows nothing.
        let locale = user_locale().expect("Windows always has a user locale");
        assert!(locale.len() >= 2, "{locale}");
        // `_` appears in names with an alternate sort order, such as `de-DE_phoneb`.
        assert!(
            locale
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "{locale}"
        );
    }

    #[test]
    fn the_small_icon_size_is_sane() {
        assert!((8..=256).contains(&small_icon_size()));
    }
}
