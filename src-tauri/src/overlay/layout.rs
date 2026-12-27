//! Where the overlay windows go. Pure arithmetic: no Win32, no Tauri.

use ultron_core::Rect;

/// Size of the stage band in logical pixels. The stage is the transparent, click-through window
/// that shows the orb, the captions and the cards.
pub const STAGE_WIDTH: f64 = 960.0;
pub const STAGE_HEIGHT: f64 = 360.0;

/// Distance from the top of the stage to the orb's centre, in logical pixels.
/// The frontend draws the orb at the same offset (`ORB_CENTER_Y` in `src/lib/orb/layout.ts`).
pub const ORB_CENTER_Y: f64 = 64.0;

/// Diameter of the orb's clickable core in logical pixels.
pub const HIT_DIAMETER: f64 = 72.0;

/// What the layout needs to know about a monitor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorGeometry {
    /// The part of the monitor that the taskbar does not cover, in physical pixels.
    pub work_area: Rect,
    /// Physical pixels per logical pixel (1.0 at 96 DPI).
    pub scale: f64,
}

/// Window rectangles in physical pixels of the virtual desktop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub stage: Rect,
    pub hit: Rect,
    pub scale: f64,
}

impl Placement {
    /// Centre of the orb in physical pixels of the virtual desktop.
    pub fn orb_center(&self) -> (i32, i32) {
        self.hit.center()
    }
}

/// Puts the stage at the top centre of the monitor's work area and the hit window on the orb.
///
/// On a monitor narrower than the stage (a portrait monitor at a high scale factor) the stage
/// shrinks to the monitor instead of spilling onto its neighbour.
pub fn place(monitor: MonitorGeometry) -> Placement {
    let scale = if monitor.scale.is_finite() && monitor.scale > 0.0 {
        monitor.scale
    } else {
        1.0
    };
    let work = monitor.work_area;

    let stage_width = px(STAGE_WIDTH, scale).min(work.width.max(1));
    let stage_height = px(STAGE_HEIGHT, scale).min(work.height.max(1));
    let stage = Rect::new(
        work.x + (work.width - stage_width) / 2,
        work.y,
        stage_width,
        stage_height,
    );

    let diameter = px(HIT_DIAMETER, scale);
    let center_x = stage.x + stage.width / 2;
    let center_y = stage.y + px(ORB_CENTER_Y, scale);
    let hit = Rect::new(
        center_x - diameter / 2,
        center_y - diameter / 2,
        diameter,
        diameter,
    );

    Placement { stage, hit, scale }
}

fn px(logical: f64, scale: f64) -> i32 {
    (logical * scale).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(x: i32, y: i32, width: i32, height: i32, scale: f64) -> MonitorGeometry {
        MonitorGeometry {
            work_area: Rect::new(x, y, width, height),
            scale,
        }
    }

    #[test]
    fn primary_full_hd_monitor() {
        let placement = place(monitor(0, 0, 1920, 1032, 1.0));
        assert_eq!(placement.stage, Rect::new(480, 0, 960, 360));
        assert_eq!(placement.hit, Rect::new(924, 28, 72, 72));
        assert_eq!(placement.orb_center(), (960, 64));
    }

    #[test]
    fn portrait_monitor_left_of_and_above_the_primary() {
        // The development machine's second monitor: 1080x1920 at (-1080, -383).
        let placement = place(monitor(-1080, -383, 1080, 1872, 1.0));
        assert_eq!(placement.stage, Rect::new(-1020, -383, 960, 360));
        assert_eq!(placement.hit, Rect::new(-576, -355, 72, 72));
        assert_eq!(placement.orb_center(), (-540, -319));
    }

    #[test]
    fn scale_factor_grows_every_window() {
        let placement = place(monitor(0, 0, 2560, 1440, 1.5));
        assert_eq!(placement.stage, Rect::new(560, 0, 1440, 540));
        assert_eq!(placement.hit, Rect::new(1226, 42, 108, 108));
    }

    #[test]
    fn stage_never_leaves_a_narrow_monitor() {
        let placement = place(monitor(1920, 0, 1080, 1920, 1.5));
        assert_eq!(placement.stage, Rect::new(1920, 0, 1080, 540));
        // The orb stays centred on the monitor.
        assert_eq!(placement.orb_center().0, 1920 + 540);
    }

    #[test]
    fn work_area_below_a_top_taskbar_moves_the_stage_down() {
        let placement = place(monitor(0, 48, 1920, 1032, 1.0));
        assert_eq!(placement.stage.y, 48);
        assert_eq!(placement.orb_center(), (960, 48 + 64));
    }

    #[test]
    fn nonsense_scale_falls_back_to_one() {
        for scale in [0.0, -2.0, f64::NAN, f64::INFINITY] {
            let placement = place(monitor(0, 0, 1920, 1080, scale));
            assert_eq!(placement.stage, Rect::new(480, 0, 960, 360));
            assert_eq!(placement.scale, 1.0);
        }
    }
}
