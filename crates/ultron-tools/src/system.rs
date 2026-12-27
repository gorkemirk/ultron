//! Clipboard, volume, media keys, clock and the state of the machine.

use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{FILETIME, GlobalFree, HANDLE, HGLOBAL, SYSTEMTIME};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP,
};
use windows::core::w;

use crate::input::tap;

const CF_UNICODETEXT: u32 = 13;
/// The clipboard can hold a whole book; a model needs no more than this.
const MAX_CLIPBOARD_UNITS: usize = 64 * 1024;

/// Holds the clipboard open; closes it on every way out.
struct Clipboard;

impl Clipboard {
    fn open() -> Result<Self, String> {
        // Another program may hold it for a moment.
        for attempt in 0..8 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(25));
            }
            // SAFETY: opened without an owner window; closed in `drop`.
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Clipboard);
            }
        }
        Err("another program is using the clipboard".to_owned())
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: this value only exists while the clipboard is open.
        let _ = unsafe { CloseClipboard() };
    }
}

/// The text on the clipboard; `None` when it holds something else.
pub fn clipboard_read() -> Result<Option<String>, String> {
    let _open = Clipboard::open()?;
    // SAFETY: the handle belongs to the clipboard and stays valid while it is open; the slice
    // ends inside the block of memory, whose size Windows tells us.
    unsafe {
        let Ok(handle) = GetClipboardData(CF_UNICODETEXT) else {
            return Ok(None);
        };
        let memory = HGLOBAL(handle.0);
        let start = GlobalLock(memory).cast::<u16>();
        if start.is_null() {
            return Err("the clipboard could not be read".to_owned());
        }
        let units = (GlobalSize(memory) / 2).min(MAX_CLIPBOARD_UNITS);
        let all = std::slice::from_raw_parts(start, units);
        let end = all.iter().position(|unit| *unit == 0).unwrap_or(units);
        let text = String::from_utf16_lossy(&all[..end]);
        let _ = GlobalUnlock(memory);
        Ok(Some(text))
    }
}

/// Puts text on the clipboard.
pub fn clipboard_write(text: &str) -> Result<(), String> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let _open = Clipboard::open()?;
    // SAFETY: the block is as large as what is copied into it. It belongs to Windows once
    // `SetClipboardData` succeeded and is freed by us otherwise.
    unsafe {
        EmptyClipboard().map_err(|error| format!("the clipboard could not be emptied: {error}"))?;
        let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2)
            .map_err(|error| format!("out of memory: {error}"))?;
        let start = GlobalLock(memory).cast::<u16>();
        if start.is_null() {
            let _ = GlobalFree(Some(memory));
            return Err("the clipboard could not be written".to_owned());
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), start, units.len());
        let _ = GlobalUnlock(memory);
        SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).map_err(|error| {
            let _ = GlobalFree(Some(memory));
            format!("the clipboard could not be written: {error}")
        })?;
    }
    Ok(())
}

/// What to do with the loudness of the PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Volume {
    /// Percent, 0 to 100.
    Set(i32),
    /// Percentage points up or down.
    Change(i32),
    Mute(bool),
    ToggleMute,
    Read,
}

/// Changes the volume of the default output and returns the state afterwards.
pub fn volume(change: Volume) -> Result<(i32, bool), String> {
    // On its own thread: the caller's thread may use COM in another mode.
    std::thread::spawn(move || {
        // SAFETY: COM is initialised and released on this thread; the objects are dropped before.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|error| error.to_string())?;
            let result = change_volume(change);
            CoUninitialize();
            result.map_err(|error| format!("the volume could not be changed: {error}"))
        }
    })
    .join()
    .unwrap_or_else(|_| Err("the volume could not be changed".to_owned()))
}

/// # Safety
/// COM must be initialised on this thread.
unsafe fn change_volume(change: Volume) -> windows::core::Result<(i32, bool)> {
    // SAFETY: calls on live COM objects with plain values.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let output: IAudioEndpointVolume = devices
            .GetDefaultAudioEndpoint(eRender, eConsole)?
            .Activate(CLSCTX_ALL, None)?;
        let now = (output.GetMasterVolumeLevelScalar()? * 100.0).round() as i32;
        let set = |percent: i32| {
            let percent = percent.clamp(0, 100);
            output.SetMasterVolumeLevelScalar(percent as f32 / 100.0, std::ptr::null())?;
            // Who asks for a loudness wants to hear something.
            if percent > 0 {
                output.SetMute(false, std::ptr::null())?;
            }
            Ok::<(), windows::core::Error>(())
        };
        match change {
            Volume::Set(percent) => set(percent)?,
            Volume::Change(points) => set(now + points)?,
            Volume::Mute(muted) => output.SetMute(muted, std::ptr::null())?,
            Volume::ToggleMute => {
                output.SetMute(!output.GetMute()?.as_bool(), std::ptr::null())?;
            }
            Volume::Read => {}
        }
        let after = (output.GetMasterVolumeLevelScalar()? * 100.0).round() as i32;
        Ok((after, output.GetMute()?.as_bool()))
    }
}

/// Presses a media key.
pub fn media_key(action: &str) -> Result<(), String> {
    tap(match action {
        "play_pause" | "play" | "pause" => VK_MEDIA_PLAY_PAUSE,
        "next" => VK_MEDIA_NEXT_TRACK,
        "previous" | "prev" => VK_MEDIA_PREV_TRACK,
        "stop" => VK_MEDIA_STOP,
        other => return Err(format!("unknown media action `{other}`")),
    })
}

/// 100-nanosecond steps between 1601 and 1970.
const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

fn ticks(time: FILETIME) -> i64 {
    ((u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)) as i64
}

/// The local wall clock for a moment, with the offset from UTC in minutes, by the time zone
/// Windows is set to.
fn local(moment: SystemTime) -> Option<(SYSTEMTIME, i64)> {
    let since_epoch = moment.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    let total = UNIX_EPOCH_TICKS + (since_epoch.as_nanos() / 100) as u64;
    let file_time = FILETIME {
        dwLowDateTime: total as u32,
        dwHighDateTime: (total >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut here = SYSTEMTIME::default();
    let (mut utc_file, mut here_file) = (FILETIME::default(), FILETIME::default());
    // SAFETY: plain values in and out.
    unsafe {
        FileTimeToSystemTime(&file_time, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut here).ok()?;
        SystemTimeToFileTime(&utc, &mut utc_file).ok()?;
        SystemTimeToFileTime(&here, &mut here_file).ok()?;
    }
    Some((here, (ticks(here_file) - ticks(utc_file)) / 600_000_000))
}

/// `2026-12-27 15:05`, local time.
pub fn format_local(moment: SystemTime) -> String {
    local(moment).map_or_else(String::new, |(t, _)| {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute
        )
    })
}

/// Date, day of the week and time for a model, for example
/// `2026-12-27 15:05 (Sunday / Pazar, UTC+03:00)`.
pub fn now_for_model() -> String {
    const DAYS: [&str; 7] = [
        "Sunday / Pazar",
        "Monday / Pazartesi",
        "Tuesday / Salı",
        "Wednesday / Çarşamba",
        "Thursday / Perşembe",
        "Friday / Cuma",
        "Saturday / Cumartesi",
    ];
    let now = SystemTime::now();
    let Some((time, offset)) = local(now) else {
        return "the clock could not be read".to_owned();
    };
    format!(
        "{} ({}, UTC{}{:02}:{:02})",
        format_local(now),
        DAYS[usize::from(time.wDayOfWeek) % 7],
        if offset < 0 { '-' } else { '+' },
        offset.abs() / 60,
        offset.abs() % 60
    )
}

/// How far the user's clock is ahead of UTC right now.
pub fn utc_offset_ms() -> i64 {
    local(SystemTime::now()).map_or(0, |(_, minutes)| minutes * 60_000)
}

/// Battery, memory and free space, for "how is my computer doing".
pub fn status() -> String {
    let mut lines = vec![format!("Time: {}", now_for_model())];
    let mut power = SYSTEM_POWER_STATUS::default();
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: each call fills a local structure whose size it knows.
    let (has_power, has_memory, has_disk) = unsafe {
        (
            GetSystemPowerStatus(&mut power).is_ok(),
            GlobalMemoryStatusEx(&mut memory).is_ok(),
            GetDiskFreeSpaceExW(w!("C:\\"), Some(&mut free), Some(&mut total), None).is_ok(),
        )
    };
    // 128: no battery; 255: unknown.
    if has_power && power.BatteryFlag & 128 == 0 && power.BatteryLifePercent <= 100 {
        lines.push(format!(
            "Battery: {}%{}",
            power.BatteryLifePercent,
            if power.ACLineStatus == 1 {
                ", plugged in"
            } else {
                ""
            }
        ));
    } else {
        lines.push("Battery: none (runs on mains power)".to_owned());
    }
    let gigabytes = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    if has_memory {
        lines.push(format!(
            "Memory: {:.1} of {:.1} GB in use",
            gigabytes(memory.ullTotalPhys - memory.ullAvailPhys),
            gigabytes(memory.ullTotalPhys)
        ));
    }
    if has_disk {
        lines.push(format!(
            "Drive C: {:.0} of {:.0} GB free",
            gigabytes(free),
            gigabytes(total)
        ));
    }
    if let Ok((percent, muted)) = volume(Volume::Read) {
        lines.push(format!(
            "Volume: {percent}%{}",
            if muted { ", muted" } else { "" }
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_shows_local_time_with_its_offset() {
        let text = now_for_model();
        assert!(text.contains("UTC+") || text.contains("UTC-"), "{text}");
        assert!(text.contains('/'), "{text}");
        assert_eq!(format_local(SystemTime::now()).len(), 16);
        // 2026-07-01T12:00:00Z; the offset is whatever this PC is set to.
        let noon = SystemTime::UNIX_EPOCH + Duration::from_secs(1_782_907_200);
        let (time, offset) = local(noon).unwrap();
        let minutes = i64::from(time.wHour) * 60 + i64::from(time.wMinute);
        assert_eq!((12 * 60 + offset).rem_euclid(24 * 60), minutes);
    }

    #[test]
    fn the_status_names_memory_and_disk() {
        let text = status();
        assert!(
            text.contains("Memory:") && text.contains("Drive C:"),
            "{text}"
        );
    }
}
