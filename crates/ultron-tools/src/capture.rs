//! Looking at the screen: sharrgb.as_chunks::<3>().0.iter().all(|p| *p ==, right-sized pictures of a monitor or of a part of it, and the
//! arithmetic that turns what a model points at back into desktop pixels.
//!
//! A picture is captured at full resolution, scaled with an antialiased filter that keeps text
//! readable, and stored as JPEG without chroma subsampling (subsampling is what makes coloured
//! text smear). How large it may get depends on where it goes: see [`ImageBudget`].

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use serde::{Deserialize, Serialize};
use ultron_core::Rect;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW,
    HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
    ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo,
    GetSystemMetrics, ICONINFO, MONITORINFOF_PRIMARY, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::BOOL;

use crate::windows_list::WindowId;

/// Largest value of the coordinate grid models point with (`0..=999` on both axes).
pub const GRID_MAX: i32 = 999;

/// Pictures smaller than this are enlarged, so that a zoomed-in detail fills more of what the
/// model sees.
const MIN_LONG_EDGE: u32 = 900;

/// How large a picture may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageBudget {
    pub long_edge: u32,
    pub max_bytes: usize,
}

impl ImageBudget {
    /// For the request/response APIs. 1536 is two of Gemini's 768-pixel tiles and stays below
    /// the sizes at which OpenAI and Claude start to shrink or refuse a picture.
    pub const API: ImageBudget = ImageBudget {
        long_edge: 1536,
        max_bytes: 900_000,
    };
    /// For live voice sessions: one WebRTC data-channel message holds about 256 KB, and base64
    /// adds a third.
    pub const REALTIME: ImageBudget = ImageBudget {
        long_edge: 1280,
        max_bytes: 165_000,
    };
}

/// A picture as it goes to a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedImage {
    pub mime: &'static str,
    pub base64: String,
    pub width: u32,
    pub height: u32,
}

/// Maps the `0..=999` grid of the last whole-monitor picture onto desktop pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenTransform {
    /// The monitor the picture shows, in pixels of the virtual desktop. Its origin can be
    /// negative.
    pub monitor_rect: Rect,
}

impl ScreenTransform {
    /// The desktop pixel in the middle of a grid cell.
    pub fn to_desktop(&self, x: f64, y: f64) -> (i32, i32) {
        let along = |value: f64, size: i32| -> i32 {
            let cell = value.clamp(0.0, f64::from(GRID_MAX));
            let pixel = ((cell + 0.5) / f64::from(GRID_MAX + 1)) * f64::from(size);
            (pixel.floor() as i32).clamp(0, size.max(1) - 1)
        };
        (
            self.monitor_rect.x + along(x, self.monitor_rect.width),
            self.monitor_rect.y + along(y, self.monitor_rect.height),
        )
    }

    /// The grid cell a desktop pixel falls into, or `None` when it is on another monitor.
    pub fn to_grid(&self, x: i32, y: i32) -> Option<(i32, i32)> {
        let r = self.monitor_rect;
        if x < r.x || y < r.y || x >= r.x + r.width || y >= r.y + r.height {
            return None;
        }
        let along = |value: i32, size: i32| -> i32 {
            // Measured at the middle of the pixel, as `to_desktop` does.
            ((2 * i64::from(value) + 1) * i64::from(GRID_MAX + 1) / (2 * i64::from(size.max(1))))
                as i32
        };
        Some((along(x - r.x, r.width), along(y - r.y, r.height)))
    }

    /// The desktop rectangle between two grid corners given in any order, at least 40 pixels on
    /// each side and never outside the monitor.
    pub fn region_to_desktop(&self, region: [f64; 4]) -> Rect {
        const MIN_SIDE: i32 = 40;
        let (ax, ay) = self.to_desktop(region[0].min(region[2]), region[1].min(region[3]));
        let (bx, by) = self.to_desktop(region[0].max(region[2]), region[1].max(region[3]));
        let r = self.monitor_rect;
        let fit = |low: i32, high: i32, start: i32, size: i32| -> (i32, i32) {
            let side = (high - low + 1).max(MIN_SIDE).min(size);
            (low.min(start + size - side).max(start), side)
        };
        let (x, width) = fit(ax, bx, r.x, r.width);
        let (y, height) = fit(ay, by, r.y, r.height);
        Rect::new(x, y, width, height)
    }
}

/// A connected monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MonitorArea {
    /// 1 is the primary monitor; the others follow from left to right.
    pub number: usize,
    pub rect: Rect,
    pub primary: bool,
}

/// The bounding rectangle of all monitors together.
pub fn virtual_desktop_rect() -> Rect {
    // SAFETY: `GetSystemMetrics` only takes an index and has no pointer arguments.
    unsafe {
        Rect::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
        )
    }
}

/// All connected monitors, the primary one first.
pub fn monitors() -> Vec<MonitorArea> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only runs during this call, while `handles` is alive and not used
    // otherwise.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            windows::Win32::Foundation::LPARAM(&raw mut handles as isize),
        );
    }
    let mut areas: Vec<(Rect, bool)> = handles.into_iter().filter_map(monitor_info).collect();
    areas.sort_by_key(|(rect, primary)| (!primary, rect.x, rect.y));
    areas
        .into_iter()
        .enumerate()
        .map(|(index, (rect, primary))| MonitorArea {
            number: index + 1,
            rect,
            primary,
        })
        .collect()
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _dc: HDC,
    _rect: *mut windows::Win32::Foundation::RECT,
    data: windows::Win32::Foundation::LPARAM,
) -> BOOL {
    // SAFETY: `data` is the `Vec` that `monitors` passed in and that outlives the enumeration.
    unsafe { (*(data.0 as *mut Vec<HMONITOR>)).push(monitor) };
    BOOL(1)
}

fn monitor_info(monitor: HMONITOR) -> Option<(Rect, bool)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a writable structure whose size field is set.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let r = info.rcMonitor;
    Some((
        Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top),
        info.dwFlags & MONITORINFOF_PRIMARY != 0,
    ))
}

/// The monitor a window is on.
pub fn monitor_of_window(window: WindowId) -> Option<Rect> {
    // SAFETY: a stale window handle makes the call fall back to the nearest monitor.
    let monitor = unsafe { MonitorFromWindow(window.hwnd(), MONITOR_DEFAULTTONEAREST) };
    monitor_info(monitor).map(|(rect, _)| rect)
}

/// The monitor under a desktop point.
pub fn monitor_of_point(x: i32, y: i32) -> Option<Rect> {
    // SAFETY: takes a plain point by value.
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    monitor_info(monitor).map(|(rect, _)| rect)
}

/// Raw pixels of a part of the desktop, 4 bytes (B, G, R, unused) each, top row first.
#[derive(Debug, Clone)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Copies a rectangle of the desktop. Windows that are excluded from capture (the orb) are not
/// in it. `cursor` draws the mouse pointer, which the copy itself never contains.
pub fn grab(rect: Rect, cursor: bool) -> Result<Pixels, String> {
    let (width, height) = (rect.width.max(1), rect.height.max(1));
    // SAFETY: every GDI object created here is selected out and released before returning, in
    // reverse order, on every path.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return Err("the screen cannot be read right now".to_owned());
        }
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        if memory.is_invalid() || bitmap.is_invalid() {
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            return Err("not enough graphics memory for a screenshot".to_owned());
        }
        let previous = SelectObject(memory, bitmap.into());
        let copied = BitBlt(
            memory,
            0,
            0,
            width,
            height,
            Some(screen),
            rect.x,
            rect.y,
            SRCCOPY,
        );
        if cursor && copied.is_ok() {
            draw_cursor(memory, rect);
        }
        // The bitmap must not be selected into a device context while its bits are read.
        SelectObject(memory, previous);

        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: the first row is the top one.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        let rows = GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);

        if copied.is_err() || rows == 0 {
            // This is what happens on the lock screen and during a UAC prompt.
            return Err(
                "the screen cannot be captured now (is it locked, or is a Windows permission \
                 prompt open?)"
                    .to_owned(),
            );
        }
        Ok(Pixels {
            width: width as u32,
            height: height as u32,
            bgra,
        })
    }
}

/// Draws the mouse pointer where it is on the desktop into a copy of `rect`.
///
/// # Safety
/// `target` must be a valid device context at least as large as `rect`.
unsafe fn draw_cursor(target: HDC, rect: Rect) {
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the structures are initialised as the calls require, and the two bitmaps that
    // `GetIconInfo` creates are deleted again.
    unsafe {
        if GetCursorInfo(&mut info).is_err() || info.flags != CURSOR_SHOWING {
            return;
        }
        let mut icon = ICONINFO::default();
        if GetIconInfo(info.hCursor.into(), &mut icon).is_err() {
            return;
        }
        let _ = DrawIconEx(
            target,
            info.ptScreenPos.x - icon.xHotspot as i32 - rect.x,
            info.ptScreenPos.y - icon.yHotspot as i32 - rect.y,
            info.hCursor.into(),
            0,
            0,
            0,
            None,
            DI_NORMAL,
        );
        let _ = DeleteObject(icon.hbmMask.into());
        let _ = DeleteObject(icon.hbmColor.into());
    }
}

/// Scales and compresses pixels so that they fit `budget`. Quality goes down before size does:
/// a slightly rough large picture is easier to read than a clean small one.
pub fn encode(pixels: &Pixels, budget: ImageBudget) -> Result<EncodedImage, String> {
    let mut long_edge = budget.long_edge;
    loop {
        let (width, height) = fit_size(pixels.width, pixels.height, long_edge);
        let rgb = resample_to_rgb(pixels, width, height);
        for quality in [88, 76, 64] {
            let jpeg = encode_jpeg(&rgb, width, height, quality)?;
            if jpeg.len() <= budget.max_bytes || (long_edge <= 640 && quality == 64) {
                return Ok(EncodedImage {
                    mime: "image/jpeg",
                    base64: BASE64.encode(&jpeg),
                    width,
                    height,
                });
            }
        }
        long_edge = (long_edge * 5 / 6).max(640);
    }
}

fn encode_jpeg(rgb: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>, String> {
    let side = |value: u32| u16::try_from(value).map_err(|_| "the picture is too large".to_owned());
    let mut out = Vec::with_capacity(rgb.len() / 10);
    let mut encoder = Encoder::new(&mut out, quality);
    encoder.set_sampling_factor(SamplingFactor::R_4_4_4);
    encoder
        .encode(rgb, side(width)?, side(height)?, ColorType::Rgb)
        .map_err(|error| format!("could not compress the screenshot: {error}"))?;
    Ok(out)
}

/// The size a picture is sent at: never larger than `long_edge`, and small details enlarged up
/// to three times.
fn fit_size(width: u32, height: u32, long_edge: u32) -> (u32, u32) {
    let long = width.max(height).max(1);
    let target = if long > long_edge {
        long_edge
    } else {
        long.max(MIN_LONG_EDGE.min(long * 3)).min(long_edge)
    };
    let scale = |side: u32| {
        ((u64::from(side) * u64::from(target) + u64::from(long) / 2) / u64::from(long)).max(1)
            as u32
    };
    (scale(width), scale(height))
}

/// One output pixel's share of the input pixels along one axis.
struct Taps {
    start: usize,
    weights: Vec<f32>,
}

/// Catmull-Rom weights, widened when shrinking so that every input pixel counts (that is what
/// keeps thin letter strokes from disappearing).
fn axis_taps(from: u32, to: u32) -> Vec<Taps> {
    let ratio = f64::from(from) / f64::from(to);
    let widen = ratio.max(1.0);
    let radius = 2.0 * widen;
    (0..to)
        .map(|index| {
            let centre = (f64::from(index) + 0.5) * ratio;
            let first = ((centre - radius).floor().max(0.0)) as usize;
            let last = ((centre + radius).ceil() as usize).min(from as usize);
            let mut weights: Vec<f32> = (first..last)
                .map(|source| catmull_rom((source as f64 + 0.5 - centre) / widen) as f32)
                .collect();
            let total: f32 = weights.iter().sum();
            if total != 0.0 {
                weights.iter_mut().for_each(|weight| *weight /= total);
            }
            Taps {
                start: first,
                weights,
            }
        })
        .collect()
}

fn catmull_rom(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        1.5 * x * x * x - 2.5 * x * x + 1.0
    } else if x < 2.0 {
        -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
    } else {
        0.0
    }
}

fn resample_to_rgb(pixels: &Pixels, width: u32, height: u32) -> Vec<u8> {
    let (from_w, from_h) = (pixels.width as usize, pixels.height as usize);
    if (width, height) == (pixels.width, pixels.height) {
        return pixels
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
    }

    let (out_w, out_h) = (width as usize, height as usize);
    // Rows first, which leaves an image of the new width and the old height.
    let columns = axis_taps(pixels.width, width);
    let mut wide = vec![0f32; out_w * from_h * 3];
    for (row, line) in pixels.bgra.chunks_exact(from_w * 4).enumerate() {
        let out_line = &mut wide[row * out_w * 3..][..out_w * 3];
        for (taps, out) in columns.iter().zip(out_line.as_chunks_mut::<3>().0) {
            let source = &line[taps.start * 4..];
            for (weight, p) in taps.weights.iter().zip(source.as_chunks::<4>().0) {
                out[0] += weight * f32::from(p[2]);
                out[1] += weight * f32::from(p[1]);
                out[2] += weight * f32::from(p[0]);
            }
        }
    }

    let mut rgb = vec![0u8; out_w * out_h * 3];
    let mut sums = vec![0f32; out_w * 3];
    for (taps, out_line) in axis_taps(pixels.height, height)
        .iter()
        .zip(rgb.chunks_exact_mut(out_w * 3))
    {
        sums.fill(0.0);
        for (offset, weight) in taps.weights.iter().enumerate() {
            let line = &wide[(taps.start + offset) * out_w * 3..][..out_w * 3];
            for (sum, value) in sums.iter_mut().zip(line) {
                *sum += weight * value;
            }
        }
        for (out, sum) in out_line.iter_mut().zip(&sums) {
            *out = (sum + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
    rgb
}

/// A coarse brightness map of a picture, to notice whether the screen is still changing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint(Vec<u8>);

const FINGERPRINT_COLUMNS: usize = 96;
const FINGERPRINT_ROWS: usize = 60;

impl Fingerprint {
    pub fn of(pixels: &Pixels) -> Self {
        let (w, h) = (pixels.width as usize, pixels.height as usize);
        let mut cells = Vec::with_capacity(FINGERPRINT_COLUMNS * FINGERPRINT_ROWS);
        for row in 0..FINGERPRINT_ROWS {
            let (top, bottom) = (row * h / FINGERPRINT_ROWS, (row + 1) * h / FINGERPRINT_ROWS);
            for column in 0..FINGERPRINT_COLUMNS {
                let left = column * w / FINGERPRINT_COLUMNS;
                let right = (column + 1) * w / FINGERPRINT_COLUMNS;
                let (mut sum, mut count) = (0u32, 0u32);
                // Every third pixel is plenty to see a change of this size.
                for y in (top..bottom.max(top + 1).min(h)).step_by(3) {
                    for x in (left..right.max(left + 1).min(w)).step_by(3) {
                        let p = &pixels.bgra[(y * w + x) * 4..];
                        sum += (u32::from(p[2]) * 3 + u32::from(p[1]) * 6 + u32::from(p[0])) / 10;
                        count += 1;
                    }
                }
                cells.push((sum / count.max(1)) as u8);
            }
        }
        Fingerprint(cells)
    }

    /// Share of the cells (0 to 1) that differ visibly.
    pub fn difference(&self, other: &Fingerprint) -> f32 {
        let changed = self
            .0
            .iter()
            .zip(&other.0)
            .filter(|(a, b)| a.abs_diff(**b) > 3)
            .count();
        changed as f32 / self.0.len().max(1) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn portrait() -> ScreenTransform {
        // The second monitor of the development machine: left of and above the primary one.
        ScreenTransform {
            monitor_rect: Rect::new(-1080, -383, 1080, 1920),
        }
    }

    fn solid(width: u32, height: u32, bgra: [u8; 4]) -> Pixels {
        Pixels {
            width,
            height,
            bgra: bgra.repeat((width * height) as usize),
        }
    }

    #[test]
    fn grid_corners_stay_inside_the_monitor() {
        let t = portrait();
        assert_eq!(t.to_desktop(0.0, 0.0), (-1080, -383));
        assert_eq!(t.to_desktop(999.0, 999.0), (-1, 1536));
        assert_eq!(t.to_desktop(-50.0, 5000.0), (-1080, 1536));
    }

    #[test]
    fn grid_and_desktop_agree_in_both_directions() {
        for t in [
            portrait(),
            ScreenTransform {
                monitor_rect: Rect::new(0, 0, 1920, 1080),
            },
            ScreenTransform {
                monitor_rect: Rect::new(1920, 0, 3840, 2160),
            },
        ] {
            for cell in [0, 1, 250, 499, 500, 777, 998, 999] {
                let (x, y) = t.to_desktop(f64::from(cell), f64::from(cell));
                assert_eq!(t.to_grid(x, y), Some((cell, cell)));
            }
        }
        assert_eq!(portrait().to_grid(5, 5), None);
    }

    #[test]
    fn a_region_is_ordered_padded_and_kept_on_the_monitor() {
        let t = ScreenTransform {
            monitor_rect: Rect::new(0, 0, 1000, 1000),
        };
        assert_eq!(
            t.region_to_desktop([600.0, 500.0, 100.0, 200.0]),
            Rect::new(100, 200, 501, 301)
        );
        let tiny = t.region_to_desktop([999.0, 999.0, 999.0, 999.0]);
        assert_eq!(tiny, Rect::new(960, 960, 40, 40));
    }

    #[test]
    fn sizes_shrink_to_the_limit_and_details_grow() {
        assert_eq!(fit_size(1920, 1080, 1536), (1536, 864));
        assert_eq!(fit_size(1080, 1920, 1536), (864, 1536));
        assert_eq!(fit_size(1200, 800, 1536), (1200, 800));
        assert_eq!(fit_size(400, 200, 1536), (900, 450));
        assert_eq!(fit_size(100, 50, 1536), (300, 150));
    }

    #[test]
    fn resampling_keeps_flat_colours_and_swaps_channels() {
        let orange = solid(64, 40, [10, 120, 250, 0]);
        for (w, h) in [(64, 40), (31, 17), (150, 90)] {
            let rgb = resample_to_rgb(&orange, w, h);
            assert_eq!(rgb.len(), (w * h * 3) as usize);
            assert!(rgb.as_chunks::<3>().0.iter().all(|p| *p == [250, 120, 10]));
        }
    }

    #[test]
    fn thin_lines_survive_shrinking() {
        // One black column in every eight on white: nearest-neighbour sampling loses some of
        // them, an antialiased filter darkens the output everywhere.
        let mut stripes = solid(1280, 8, [255, 255, 255, 0]);
        for (index, pixel) in stripes.bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if index % 8 == 0 {
                pixel.fill(0);
            }
        }
        let rgb = resample_to_rgb(&stripes, 320, 2);
        let dark = rgb
            .as_chunks::<6>()
            .0
            .iter()
            .filter(|pair| pair[0] < 215 || pair[3] < 215)
            .count();
        assert_eq!(dark, rgb.len() / 6);
    }

    #[test]
    fn encoding_respects_the_byte_budget() {
        // Noise is the worst case for JPEG.
        let mut seed = 7u32;
        let mut noise = solid(1000, 700, [0; 4]);
        for byte in &mut noise.bgra {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *byte = (seed >> 24) as u8;
        }
        let budget = ImageBudget {
            long_edge: 1000,
            max_bytes: 330_000,
        };
        let image = encode(&noise, budget).unwrap();
        let bytes = BASE64.decode(&image.base64).unwrap();
        assert!(bytes.len() <= budget.max_bytes, "{}", bytes.len());
        assert_eq!(&bytes[..2], &[0xFF, 0xD8]);
        assert_eq!(image.mime, "image/jpeg");
    }

    #[test]
    fn fingerprints_notice_a_changed_area_only() {
        let before = solid(1920, 1080, [200, 200, 200, 0]);
        let mut after = before.clone();
        assert_eq!(
            Fingerprint::of(&before).difference(&Fingerprint::of(&after)),
            0.0
        );
        // A dialog-sized dark block.
        for y in 300..600 {
            for x in 600..1200 {
                after.bgra[(y * 1920 + x) * 4..][..3].fill(20);
            }
        }
        let share = Fingerprint::of(&before).difference(&Fingerprint::of(&after));
        assert!((0.05..0.15).contains(&share), "{share}");
    }
}
