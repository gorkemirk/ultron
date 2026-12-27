//! The always-on-top overlay: the stage (what you see) and the hit window (what you can click).
//!
//! Both are owned by one invisible root window. Nothing here ever takes keyboard focus.

pub mod diag;
pub mod fullscreen;
pub mod hit;
pub mod layout;
pub mod stage;
pub mod win32;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context;
use tauri::{AppHandle, Manager, Monitor, WebviewWindow};
use ultron_core::Rect;
use ultron_core::settings::FullscreenBehavior;

use self::hit::HitEvent;
use self::layout::{MonitorGeometry, Placement};
use self::win32::WindowId;
use crate::ipc::{self, Command, IpcError};
use crate::{agent, monitors, orb, panel, settings, voice};

/// Picks the monitor the overlay starts on, as an index into `available_monitors()`.
/// Overrides the settings choice for tests.
pub const MONITOR_ENV: &str = "ULTRON_MONITOR";

/// Event sent to the stage whenever overlay visibility changes due to a full-screen app.
pub const VISIBLE_EVENT: &str = "overlay:visible";

/// Handles and geometry of the overlay windows, kept in Tauri's managed state.
pub struct Overlay {
    pub root: WindowId,
    pub stage: WindowId,
    pub hit: WindowId,
    placement: Mutex<Placement>,
    work_area: Mutex<Rect>,
    capture_excluded: AtomicBool,
    hidden_for_fullscreen: AtomicBool,
    hidden_by_user: AtomicBool,
    /// Something short is on screen (a reminder, an error) and stays until then.
    notice_until: Mutex<Option<Instant>>,
}

impl Overlay {
    pub fn placement(&self) -> Placement {
        *self
            .placement
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn work_area(&self) -> Rect {
        *self
            .work_area
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the stage is supposed to be hidden from screenshots right now.
    pub fn capture_excluded(&self) -> bool {
        self.capture_excluded.load(Ordering::Relaxed)
    }

    /// Whether the overlay should currently be visible on screen.
    pub fn is_visible(&self) -> bool {
        !self.hidden_for_fullscreen.load(Ordering::Relaxed)
            && !self.hidden_by_user.load(Ordering::Relaxed)
    }
}

/// Creates the overlay. Must run on the main thread. With `quiet` it stays in the background
/// whatever the settings say, until it is called.
pub fn create(app: &AppHandle, quiet: bool) -> anyhow::Result<()> {
    let monitor = starting_monitor(app)?;
    let geom = geometry(&monitor);
    let placement = layout::place(geom);

    let current = settings::current(app);
    // Decided before the windows exist, so the orb never flashes on start-up or over a game.
    let watch_fullscreen = fullscreen::enabled();
    let hide_setting = current.overlay.fullscreen == FullscreenBehavior::Hide;
    let hidden_fullscreen = watch_fullscreen && hide_setting && fullscreen::app_in_front();
    let hidden_by_user = quiet || !current.overlay.always_visible;
    let visible = !hidden_fullscreen && !hidden_by_user;

    let root = win32::create_root_window().context("could not create the root window")?;
    let (_window, stage) = stage::create(app, root, &placement, visible)
        .context("could not create the stage window")?;
    let handle = app.clone();
    let hit = hit::create(root, placement.hit, visible, move |event| {
        on_hit(&handle, event)
    })
    .context("could not create the hit window")?;

    app.manage(Overlay {
        root,
        stage,
        hit,
        placement: Mutex::new(placement),
        work_area: Mutex::new(geom.work_area),
        capture_excluded: AtomicBool::new(true),
        hidden_for_fullscreen: AtomicBool::new(hidden_fullscreen),
        hidden_by_user: AtomicBool::new(hidden_by_user),
        notice_until: Mutex::new(None),
    });
    if watch_fullscreen {
        fullscreen::watch(app.clone(), hidden_fullscreen);
    }
    tracing::info!(
        ?placement,
        visible,
        always_visible = current.overlay.always_visible,
        "overlay created"
    );
    Ok(())
}

fn forced_monitor_index() -> Option<usize> {
    std::env::var(MONITOR_ENV)
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
}

fn starting_monitor(app: &AppHandle) -> anyhow::Result<Monitor> {
    let available = app.available_monitors()?;
    let wanted = settings::current(app).overlay.monitor;
    if let Some((index, _)) = monitors::pick(&available, forced_monitor_index(), wanted.as_deref())
    {
        return Ok(available.into_iter().nth(index).expect("index in bounds"));
    }
    app.primary_monitor()?.context("no monitor is connected")
}

/// Moves the overlay to the monitor named by `wanted` (or primary if `None`/disconnected).
pub fn follow_settings(app: &AppHandle, wanted: Option<&str>) -> anyhow::Result<()> {
    let available = app.available_monitors()?;
    let (index, _) = monitors::pick(&available, None, wanted).context("no monitor is connected")?;
    move_to_monitor(app, index)?;
    Ok(())
}

/// The work area of the monitor the overlay currently lives on.
pub fn current_work_area(app: &AppHandle) -> Option<Rect> {
    state(app).ok().map(|overlay| overlay.work_area())
}

/// Moves the overlay to the monitor with this index in `available_monitors()`.
pub fn move_to_monitor(app: &AppHandle, index: usize) -> anyhow::Result<Placement> {
    let overlay = state(app)?;
    let monitors = app.available_monitors()?;
    let monitor = monitors.get(index).with_context(|| {
        format!(
            "monitor {index} does not exist ({} connected)",
            monitors.len()
        )
    })?;
    let geom = geometry(monitor);
    let placement = layout::place(geom);

    win32::move_window(overlay.stage, placement.stage)?;
    // Crossing to a monitor with another scale factor makes tao resize the window to keep its
    // logical size. That happens during the move above, so one more pass restores our size.
    if win32::window_rect(overlay.stage) != Some(placement.stage) {
        win32::move_window(overlay.stage, placement.stage)?;
    }
    hit::reshape(overlay.hit, placement.hit)?;

    *overlay
        .placement
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = placement;
    *overlay
        .work_area
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = geom.work_area;
    Ok(placement)
}

/// Puts the overlay back above every other always-on-top window, without activating it.
pub fn raise(app: &AppHandle) -> anyhow::Result<()> {
    let overlay = state(app)?;
    win32::raise_topmost(overlay.stage)?;
    win32::raise_topmost(overlay.hit)?;
    Ok(())
}

/// Applies current `is_visible()` state to both native overlay windows on the main thread.
fn apply_visibility(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Ok(overlay) = state(&handle) else {
            return;
        };
        let visible = overlay.is_visible();
        win32::set_visible(overlay.stage, visible);
        win32::set_visible(overlay.hit, visible);
        if visible {
            let _ = win32::raise_topmost(overlay.stage);
            let _ = win32::raise_topmost(overlay.hit);
        }
        ipc::emit_to(&handle, stage::LABEL, VISIBLE_EVENT, visible);
    });
}

/// Brings the orb onto the screen (called on wake word, talk hotkey, panel open, or preview).
/// Safe to call from any thread.
pub fn summon(app: &AppHandle) {
    let Ok(overlay) = state(app) else {
        return;
    };
    let was_hidden = overlay.hidden_by_user.swap(false, Ordering::Relaxed);
    if was_hidden || !overlay.is_visible() {
        overlay
            .hidden_for_fullscreen
            .store(false, Ordering::Relaxed);
        apply_visibility(app);
        tracing::info!("overlay summoned onto screen");
    }
}

/// Hides the orb back into the background while Ultron keeps listening for wake words.
/// Safe to call from any thread.
pub fn dismiss(app: &AppHandle) {
    let Ok(overlay) = state(app) else {
        return;
    };
    let was_visible = !overlay.hidden_by_user.swap(true, Ordering::Relaxed);
    if was_visible {
        apply_visibility(app);
        tracing::info!("overlay dismissed to background");
    }
}

/// Called whenever something that needed the orb is over: it goes back into the background
/// unless something else still needs it. Safe to call from any thread.
pub fn release(app: &AppHandle) {
    let Ok(overlay) = state(app) else {
        return;
    };
    let notice = overlay
        .notice_until
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some_and(|until| until > Instant::now());
    if notice || voice::is_active(app) || panel::is_visible(app) || agent::is_working(app) {
        return;
    }
    let current = settings::current(app).overlay;
    if !current.always_visible {
        dismiss(app);
    } else if current.fullscreen == FullscreenBehavior::Hide && fullscreen::app_in_front() {
        // It was called over a game; now it gets out of the way again.
        overlay.hidden_for_fullscreen.store(true, Ordering::Relaxed);
        apply_visibility(app);
    }
}

/// Shows the orb for `duration` even though nobody called it. Stays hidden behind a full-screen
/// app that hides the overlay.
pub fn show_for(app: &AppHandle, duration: Duration) {
    let Ok(overlay) = state(app) else {
        return;
    };
    *overlay
        .notice_until
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(Instant::now() + duration);
    if overlay.hidden_by_user.swap(false, Ordering::Relaxed) {
        apply_visibility(app);
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(duration + Duration::from_millis(100)).await;
        release(&handle);
    });
}

/// Takes the clickable window out of the way of an action on the screen, or puts it back.
pub fn set_hit_aside(app: &AppHandle, aside: bool) {
    if let Ok(overlay) = state(app) {
        win32::set_visible(overlay.hit, !aside && overlay.is_visible());
    }
}

/// Applies a change to `settings.overlay.always_visible`.
pub fn sync_always_visible(app: &AppHandle, always_visible: bool) {
    if always_visible {
        summon(app);
    } else {
        release(app);
    }
}

/// Hides the overlay while a full-screen app is in front, and brings it back afterwards.
pub fn set_hidden_for_fullscreen(app: &AppHandle, hidden: bool) -> anyhow::Result<()> {
    let overlay = state(app)?;
    overlay
        .hidden_for_fullscreen
        .store(hidden, Ordering::Relaxed);
    let visible = overlay.is_visible();
    win32::set_visible(overlay.stage, visible);
    win32::set_visible(overlay.hit, visible);
    if visible {
        // The full-screen app was topmost a moment ago; make sure we are above what is left.
        win32::raise_topmost(overlay.stage)?;
        win32::raise_topmost(overlay.hit)?;
    }
    ipc::emit_to(app, stage::LABEL, VISIBLE_EVENT, visible);
    tracing::info!(
        hidden,
        visible,
        "overlay visibility follows the full-screen app in front"
    );
    Ok(())
}

/// Turns screenshot exclusion of the stage on or off. Off is for tests that need to see the orb.
pub fn set_capture_exclusion(app: &AppHandle, excluded: bool) -> anyhow::Result<()> {
    let overlay = state(app)?;
    let window = app
        .get_webview_window(stage::LABEL)
        .context("the stage window does not exist")?;
    window.set_content_protected(excluded)?;
    overlay.capture_excluded.store(excluded, Ordering::Relaxed);
    Ok(())
}

/// Frontend command: whether the overlay is currently visible. Any window.
#[tauri::command]
pub fn overlay_visible(window: WebviewWindow, app: AppHandle) -> Result<bool, IpcError> {
    ipc::guard(&window, Command::OverlayVisible)?;
    Ok(state(&app).is_ok_and(|overlay| overlay.is_visible()))
}

pub(crate) fn state(app: &AppHandle) -> anyhow::Result<tauri::State<'_, Overlay>> {
    app.try_state::<Overlay>()
        .context("the overlay has not been created")
}

pub(crate) fn geometry(monitor: &Monitor) -> MonitorGeometry {
    let area = monitor.work_area();
    MonitorGeometry {
        work_area: Rect::new(
            area.position.x,
            area.position.y,
            area.size.width as i32,
            area.size.height as i32,
        ),
        scale: monitor.scale_factor(),
    }
}

/// Runs on the main thread, inside the hit window's procedure: keep it short.
fn on_hit(app: &AppHandle, event: HitEvent) {
    match event {
        HitEvent::HoverStart => orb::set_hover(app, true),
        HitEvent::HoverEnd => orb::set_hover(app, false),
        HitEvent::Click => {
            if voice::is_active(app) {
                voice::stop(app);
            } else if voice::start(app).is_err() {
                // If no voice key is configured yet, open the panel so the user can type or connect.
                panel::toggle(app);
            }
        }
        HitEvent::Menu => panel::toggle(app),
    }
}
