//! Screen geometry in physical pixels of the virtual desktop.
//!
//! The virtual desktop's origin is the primary monitor's top-left corner, so monitors to the
//! left of or above it have negative coordinates. Never assume a point is non-negative.

use serde::{Deserialize, Serialize};

/// A rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Builds a rectangle from its edges (`right` and `bottom` are exclusive).
    pub const fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self::new(left, top, right - left, bottom - top)
    }

    pub const fn right(&self) -> i32 {
        self.x + self.width
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.height
    }

    pub const fn center(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }

    pub const fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub const fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_and_center_work_with_negative_origins() {
        // The secondary portrait monitor of the development machine.
        let rect = Rect::new(-1080, -383, 1080, 1920);
        assert_eq!(rect.right(), 0);
        assert_eq!(rect.bottom(), 1537);
        assert_eq!(rect.center(), (-540, 577));
        assert_eq!(Rect::from_edges(-1080, -383, 0, 1537), rect);
    }

    #[test]
    fn contains_excludes_the_right_and_bottom_edges() {
        let rect = Rect::new(-10, -10, 20, 20);
        assert!(rect.contains(-10, -10));
        assert!(rect.contains(9, 9));
        assert!(!rect.contains(10, 0));
        assert!(!rect.contains(0, 10));
    }

    #[test]
    fn zero_or_negative_size_is_empty() {
        assert!(Rect::new(0, 0, 0, 5).is_empty());
        assert!(Rect::new(0, 0, 5, -1).is_empty());
        assert!(!Rect::new(0, 0, 1, 1).is_empty());
    }
}
