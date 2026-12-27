//! The monitors Windows reports: the list the settings window shows, and the choice of the one
//! the overlay lives on.

use serde::Serialize;
use tauri::{AppHandle, Monitor, WebviewWindow};
use ultron_core::Rect;

use crate::ipc::{self, Command, IpcError};
use crate::overlay;

/// Mirrors `MonitorInfo` in `src/lib/ipc/settings.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MonitorInfo {
    /// Windows device name, for example `\\.\DISPLAY1`. The value of `overlay.monitor`.
    pub id: String,
    /// The number Windows gives the monitor, for labels such as "Ekran 2".
    pub number: u32,
    pub primary: bool,
    /// Size in physical pixels.
    pub width: u32,
    pub height: u32,
    /// 1.0 at 100 % display scaling.
    pub scale: f64,
    /// True for the monitor the orb is on right now.
    pub current: bool,
}

/// Why a monitor was chosen for the overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The `ULTRON_MONITOR` environment variable names it (tests).
    Forced,
    /// The settings name it and it is connected.
    Setting,
    /// Nothing else applies.
    Primary,
}

/// The id of the monitor at `position` in Tauri's list: its device name. Windows always has
/// one; the made-up name only keeps ids distinct should that ever not hold.
pub fn id(monitor: &Monitor, position: usize) -> String {
    device_id(monitor.name().map(String::as_str), position)
}

fn device_id(name: Option<&str>, position: usize) -> String {
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => name.to_owned(),
        None => format!("monitor-{}", position + 1),
    }
}

/// The number in a device name such as `\\.\DISPLAY2`, which is the number Windows shows in
/// its own display settings. Without one, the 1-based position in the list.
pub fn display_number(device_name: &str, position: usize) -> u32 {
    let stem = device_name.trim_end_matches(|c: char| c.is_ascii_digit());
    device_name[stem.len()..]
        .parse::<u32>()
        .ok()
        .filter(|number| *number > 0)
        .unwrap_or_else(|| u32::try_from(position + 1).unwrap_or(u32::MAX))
}

/// The whole monitor, taskbar included, in physical pixels of the virtual desktop.
pub fn rect(monitor: &Monitor) -> Rect {
    let position = monitor.position();
    let size = monitor.size();
    Rect::new(
        position.x,
        position.y,
        i32::try_from(size.width).unwrap_or(i32::MAX),
        i32::try_from(size.height).unwrap_or(i32::MAX),
    )
}

/// The virtual desktop's origin is the primary monitor's top-left corner.
pub fn is_primary(monitor: &Monitor) -> bool {
    let position = monitor.position();
    position.x == 0 && position.y == 0
}

/// Which monitor the overlay goes to, as an index into `ids`: the forced one if it exists, else
/// the wanted one if it is connected, else the primary one (the first one if Windows names no
/// primary). `None` only when no monitor is connected.
pub fn choose(
    ids: &[String],
    primary: Option<usize>,
    forced: Option<usize>,
    wanted: Option<&str>,
) -> Option<(usize, Why)> {
    if ids.is_empty() {
        return None;
    }
    if let Some(index) = forced.filter(|index| *index < ids.len()) {
        return Some((index, Why::Forced));
    }
    let named = wanted.and_then(|wanted| ids.iter().position(|id| id.eq_ignore_ascii_case(wanted)));
    if let Some(index) = named {
        return Some((index, Why::Setting));
    }
    let primary = primary.filter(|index| *index < ids.len()).unwrap_or(0);
    Some((primary, Why::Primary))
}

/// [`choose`] over real monitors, with a log line when a wish could not be met.
/// `forced` is an index into `monitors` (`ULTRON_MONITOR`), `wanted` the id from the settings.
pub fn pick(
    monitors: &[Monitor],
    forced: Option<usize>,
    wanted: Option<&str>,
) -> Option<(usize, Why)> {
    let ids: Vec<String> = monitors
        .iter()
        .enumerate()
        .map(|(position, monitor)| id(monitor, position))
        .collect();
    let primary = monitors.iter().position(is_primary);
    let (index, why) = choose(&ids, primary, forced, wanted)?;

    if let Some(forced) = forced.filter(|_| why != Why::Forced) {
        tracing::warn!(
            index = forced,
            connected = ids.len(),
            "the forced monitor index names a monitor that is not connected"
        );
    }
    if let Some(wanted) = wanted.filter(|_| why == Why::Primary) {
        tracing::info!(
            wanted,
            "the monitor from the settings is not connected: using the primary monitor"
        );
    }
    Some((index, why))
}

/// Index of the first rectangle that contains the point.
fn containing(rects: &[Rect], (x, y): (i32, i32)) -> Option<usize> {
    rects.iter().position(|rect| rect.contains(x, y))
}

/// Every connected monitor, in the order Tauri reports them.
pub fn list(app: &AppHandle) -> anyhow::Result<Vec<MonitorInfo>> {
    let monitors = app.available_monitors()?;
    let rects: Vec<Rect> = monitors.iter().map(rect).collect();
    let current = overlay::state(app)
        .ok()
        .and_then(|overlay| containing(&rects, overlay.placement().orb_center()));

    Ok(monitors
        .iter()
        .enumerate()
        .map(|(position, monitor)| {
            let id = id(monitor, position);
            MonitorInfo {
                number: display_number(&id, position),
                id,
                primary: is_primary(monitor),
                width: monitor.size().width,
                height: monitor.size().height,
                scale: monitor.scale_factor(),
                current: current == Some(position),
            }
        })
        .collect())
}

/// Frontend command: the connected monitors. Settings window only.
/// Async so `available_monitors()` marshals to the event loop without deadlocking the UI thread.
#[tauri::command]
pub async fn monitors_list(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<Vec<MonitorInfo>, IpcError> {
    ipc::guard(&window, Command::MonitorsList)?;
    list(&app).map_err(|error| {
        IpcError::internal("could not list the monitors", &format_args!("{error:#}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_number_comes_from_the_device_name() {
        assert_eq!(display_number(r"\\.\DISPLAY1", 5), 1);
        assert_eq!(display_number(r"\\.\DISPLAY2", 0), 2);
        assert_eq!(display_number(r"\\.\DISPLAY12", 0), 12);
    }

    #[test]
    fn without_a_usable_number_the_position_counts() {
        assert_eq!(display_number("", 0), 1);
        assert_eq!(display_number("monitor", 2), 3);
        // Windows numbers displays from 1; a zero is not a number anybody would recognise.
        assert_eq!(display_number(r"\\.\DISPLAY0", 1), 2);
        // Too many digits for a number.
        assert_eq!(display_number("DISPLAY99999999999999999999", 3), 4);
        // Only the digits at the very end count.
        assert_eq!(display_number("2nd-screen", 0), 1);
        assert_eq!(display_number("ekran-ş7", 0), 7);
    }

    #[test]
    fn a_missing_device_name_gets_a_distinct_stand_in() {
        assert_eq!(device_id(Some(r"\\.\DISPLAY3"), 0), r"\\.\DISPLAY3");
        assert_eq!(device_id(Some("  "), 0), "monitor-1");
        assert_eq!(device_id(None, 2), "monitor-3");
        assert_ne!(device_id(None, 0), device_id(None, 1));
    }

    #[test]
    fn the_forced_monitor_wins() {
        let ids = ids(&[r"\\.\DISPLAY1", r"\\.\DISPLAY2"]);
        assert_eq!(
            choose(&ids, Some(0), Some(1), Some(r"\\.\DISPLAY1")),
            Some((1, Why::Forced))
        );
    }

    #[test]
    fn a_forced_monitor_that_is_not_there_is_ignored() {
        let ids = ids(&[r"\\.\DISPLAY1", r"\\.\DISPLAY2"]);
        assert_eq!(
            choose(&ids, Some(0), Some(2), Some(r"\\.\DISPLAY2")),
            Some((1, Why::Setting))
        );
        assert_eq!(
            choose(&ids, Some(0), Some(7), None),
            Some((0, Why::Primary))
        );
    }

    #[test]
    fn the_monitor_from_the_settings_is_used_when_connected() {
        let ids = ids(&[r"\\.\DISPLAY1", r"\\.\DISPLAY2"]);
        assert_eq!(
            choose(&ids, Some(0), None, Some(r"\\.\DISPLAY2")),
            Some((1, Why::Setting))
        );
        // A hand-edited settings file may use another letter case.
        assert_eq!(
            choose(&ids, Some(0), None, Some(r"\\.\display2")),
            Some((1, Why::Setting))
        );
    }

    #[test]
    fn otherwise_the_primary_monitor_is_used() {
        // The primary monitor is not always the first in the list.
        let ids = ids(&[r"\\.\DISPLAY2", r"\\.\DISPLAY1"]);
        assert_eq!(choose(&ids, Some(1), None, None), Some((1, Why::Primary)));
        assert_eq!(
            choose(&ids, Some(1), None, Some(r"\\.\DISPLAY7")),
            Some((1, Why::Primary))
        );
        // No primary reported, or a nonsense index: the first monitor.
        assert_eq!(choose(&ids, None, None, None), Some((0, Why::Primary)));
        assert_eq!(choose(&ids, Some(9), None, None), Some((0, Why::Primary)));
    }

    #[test]
    fn no_monitor_means_no_choice() {
        assert_eq!(choose(&[], Some(0), Some(0), Some("x")), None);
    }

    #[test]
    fn the_orb_is_on_the_monitor_that_contains_its_centre() {
        // The development machine: a landscape primary and a portrait monitor up and to the left.
        let rects = [
            Rect::new(0, 0, 2560, 1440),
            Rect::new(-1080, -383, 1080, 1920),
        ];
        assert_eq!(containing(&rects, (1280, 64)), Some(0));
        assert_eq!(containing(&rects, (-540, -319)), Some(1));
        assert_eq!(containing(&rects, (5000, 5000)), None);
        assert_eq!(containing(&[], (0, 0)), None);
    }

    #[test]
    fn monitor_info_serializes_the_way_the_frontend_expects() {
        let info = MonitorInfo {
            id: r"\\.\DISPLAY2".to_owned(),
            number: 2,
            primary: false,
            width: 1080,
            height: 1920,
            scale: 1.25,
            current: true,
        };
        assert_eq!(
            serde_json::to_value(&info).unwrap(),
            serde_json::json!({
                "id": r"\\.\DISPLAY2",
                "number": 2,
                "primary": false,
                "width": 1080,
                "height": 1920,
                "scale": 1.25,
                "current": true
            })
        );
    }
}
