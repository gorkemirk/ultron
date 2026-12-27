//! `ultron ctl diag overlay`: checks the invariants the overlay must keep on a real desktop.
//!
//! The report lists what was measured and, under `problems`, every invariant that does not hold.
//! An empty `problems` list is the pass condition used by the tests.

use serde::Serialize;
use serde_json::{Value, json};
use tauri::AppHandle;
use ultron_core::Rect;
use windows::Win32::UI::WindowsAndMessaging::{
    WINDOW_EX_STYLE, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

use super::win32::{self, AFFINITY_EXCLUDE_FROM_CAPTURE, WindowId};
use super::{Overlay, geometry, state};

#[derive(Serialize)]
struct WindowReport {
    hwnd: String,
    rect: Option<Rect>,
    expected_rect: Rect,
    visible: bool,
    ex_style: String,
    flags: StyleFlags,
    owned_by_root: bool,
    capture_excluded: bool,
}

#[derive(Serialize, Clone, Copy)]
struct StyleFlags {
    topmost: bool,
    no_activate: bool,
    click_through: bool,
    layered: bool,
    tool_window: bool,
    app_window: bool,
    no_redirection_bitmap: bool,
}

impl StyleFlags {
    fn of(style: WINDOW_EX_STYLE) -> Self {
        Self {
            topmost: style.contains(WS_EX_TOPMOST),
            no_activate: style.contains(WS_EX_NOACTIVATE),
            click_through: style.contains(WS_EX_TRANSPARENT),
            layered: style.contains(WS_EX_LAYERED),
            tool_window: style.contains(WS_EX_TOOLWINDOW),
            app_window: style.contains(WS_EX_APPWINDOW),
            no_redirection_bitmap: style.contains(WS_EX_NOREDIRECTIONBITMAP),
        }
    }
}

fn describe(overlay: &Overlay, window: WindowId, expected_rect: Rect) -> WindowReport {
    let style = win32::ex_style(window);
    WindowReport {
        hwnd: window.to_string(),
        rect: win32::window_rect(window),
        expected_rect,
        visible: win32::is_visible(window),
        ex_style: format!("{:#010x}", style.0),
        flags: StyleFlags::of(style),
        owned_by_root: win32::owner_of(window) == overlay.root,
        capture_excluded: win32::display_affinity(window) == Some(AFFINITY_EXCLUDE_FROM_CAPTURE),
    }
}

/// Records `problem` unless `holds`.
fn check(problems: &mut Vec<String>, holds: bool, problem: &str) {
    if !holds {
        problems.push(problem.to_owned());
    }
}

fn name_of(overlay: &Overlay, window: WindowId) -> &'static str {
    if window.is_null() {
        "none"
    } else if window == overlay.stage {
        "stage"
    } else if window == overlay.hit {
        "hit"
    } else if window == overlay.root {
        "root"
    } else {
        "other"
    }
}

pub fn report(app: &AppHandle) -> anyhow::Result<Value> {
    let overlay = state(app)?;
    let overlay: &Overlay = &overlay;
    let placement = overlay.placement();
    // While a full-screen app is in front the overlay is hidden on purpose.
    let shown = overlay.is_visible();
    let mut problems = Vec::new();

    let stage = describe(overlay, overlay.stage, placement.stage);
    check(
        &mut problems,
        stage.rect == Some(placement.stage),
        "stage: not at its expected rectangle",
    );
    check(
        &mut problems,
        stage.visible == shown,
        "stage: visibility differs from what the full-screen watcher wants",
    );
    check(&mut problems, stage.flags.topmost, "stage: not topmost");
    check(
        &mut problems,
        stage.flags.no_activate,
        "stage: can be activated",
    );
    check(
        &mut problems,
        stage.flags.click_through && stage.flags.layered,
        "stage: not click-through",
    );
    check(
        &mut problems,
        stage.flags.tool_window && !stage.flags.app_window,
        "stage: would show in the taskbar or Alt+Tab",
    );
    check(
        &mut problems,
        stage.flags.no_redirection_bitmap,
        "stage: has a redirection bitmap",
    );
    check(
        &mut problems,
        stage.owned_by_root,
        "stage: not owned by the root window",
    );
    check(
        &mut problems,
        stage.capture_excluded == overlay.capture_excluded(),
        "stage: screenshot exclusion differs from the requested setting",
    );

    let hit = describe(overlay, overlay.hit, placement.hit);
    check(
        &mut problems,
        hit.rect == Some(placement.hit),
        "hit: not at its expected rectangle",
    );
    check(
        &mut problems,
        hit.visible == shown,
        "hit: visibility differs from what the full-screen watcher wants",
    );
    check(&mut problems, hit.flags.topmost, "hit: not topmost");
    check(
        &mut problems,
        hit.flags.no_activate,
        "hit: can be activated",
    );
    check(
        &mut problems,
        hit.flags.layered && !hit.flags.click_through,
        "hit: would not receive clicks",
    );
    check(
        &mut problems,
        hit.flags.tool_window && !hit.flags.app_window,
        "hit: would show in the taskbar or Alt+Tab",
    );
    check(
        &mut problems,
        hit.owned_by_root,
        "hit: not owned by the root window",
    );

    // Ask Windows which window a click would land on.
    let (stage_x, stage_y) = placement.stage.center();
    let below_stage = win32::root_window_at(stage_x, stage_y);
    check(
        &mut problems,
        !shown || below_stage != overlay.stage,
        "a click in the middle of the stage lands on the stage instead of falling through",
    );
    let (orb_x, orb_y) = placement.orb_center();
    let at_orb = win32::root_window_at(orb_x, orb_y);
    check(
        &mut problems,
        !shown || at_orb == overlay.hit,
        "a click on the orb does not land on the hit window",
    );

    let foreground = win32::foreground_root();
    let foreground_is_ours = [overlay.root, overlay.stage, overlay.hit].contains(&foreground);
    check(
        &mut problems,
        !foreground_is_ours,
        "an overlay window holds keyboard focus",
    );

    let monitors: Vec<Value> = app
        .available_monitors()?
        .iter()
        .enumerate()
        .map(|(index, monitor)| {
            let geometry = geometry(monitor);
            json!({
                "index": index,
                "primary": monitor.position().x == 0 && monitor.position().y == 0,
                "rect": Rect::new(
                    monitor.position().x,
                    monitor.position().y,
                    monitor.size().width as i32,
                    monitor.size().height as i32,
                ),
                "work_area": geometry.work_area,
                "scale": geometry.scale,
            })
        })
        .collect();

    Ok(json!({
        "problems": problems,
        "monitors": monitors,
        "scale": placement.scale,
        "hidden_for_fullscreen": !shown,
        "fullscreen_app_in_front": super::fullscreen::app_in_front(),
        "fullscreen_watcher": super::fullscreen::enabled(),
        "stage": stage,
        "hit": hit,
        "probes": {
            "stage_center": { "x": stage_x, "y": stage_y, "lands_on": name_of(overlay, below_stage) },
            "orb_center": { "x": orb_x, "y": orb_y, "lands_on": name_of(overlay, at_orb) },
        },
        "foreground": if foreground_is_ours { "overlay" } else { name_of(overlay, foreground) },
    }))
}
