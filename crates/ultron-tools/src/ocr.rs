//! Reading text off a picture of the screen with the recogniser that Windows ships. Used where
//! a program does not describe its own window: games, canvas pages, remote desktops.

use ultron_core::Rect;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::HSTRING;

use crate::capture::Pixels;

/// A line of text and where it is, in pixels of the picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub rect: Rect,
}

/// Reads all lines. Fails when Windows has no recogniser for the user's languages installed.
pub fn read(pixels: &Pixels) -> Result<Vec<Line>, String> {
    recognise(pixels).map_err(|error| format!("text recognition is not available: {error}"))
}

fn recognise(pixels: &Pixels) -> windows::core::Result<Vec<Line>> {
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().or_else(|_| {
        OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from("en-US"))?)
    })?;
    let writer = DataWriter::new()?;
    writer.WriteBytes(&pixels.bgra)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Bgra8,
        pixels.width as i32,
        pixels.height as i32,
    )?;
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let mut lines = Vec::new();
    for line in result.Lines()? {
        let mut edges: Option<(f32, f32, f32, f32)> = None;
        for word in line.Words()? {
            let r = word.BoundingRect()?;
            let (right, bottom) = (r.X + r.Width, r.Y + r.Height);
            edges = Some(match edges {
                None => (r.X, r.Y, right, bottom),
                Some((l, t, old_right, old_bottom)) => (
                    l.min(r.X),
                    t.min(r.Y),
                    old_right.max(right),
                    old_bottom.max(bottom),
                ),
            });
        }
        if let Some((left, top, right, bottom)) = edges {
            lines.push(Line {
                text: line.Text()?.to_string(),
                rect: Rect::new(
                    left as i32,
                    top as i32,
                    (right - left) as i32,
                    (bottom - top) as i32,
                ),
            });
        }
    }
    Ok(lines)
}
