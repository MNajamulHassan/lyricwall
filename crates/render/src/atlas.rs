//! Shelf packer for the glyph texture.

/// Rectangles are placed left to right in rows ("shelves"), each as tall as its
/// tallest entry. A 1px gap keeps linear filtering from bleeding between glyphs.
#[derive(Debug)]
pub(crate) struct ShelfPacker {
    size: u32,
    x: u32,
    y: u32,
    row_height: u32,
}

const GAP: u32 = 1;

impl ShelfPacker {
    pub fn new(size: u32) -> Self {
        Self {
            size,
            x: 0,
            y: 0,
            row_height: 0,
        }
    }

    /// Top-left corner for a `w` x `h` rectangle, or `None` when the texture is full.
    pub fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if w > self.size || h > self.size {
            return None;
        }
        if self.x + w > self.size {
            self.y += self.row_height + GAP;
            self.x = 0;
            self.row_height = 0;
        }
        if self.y + h > self.size {
            return None;
        }
        let pos = (self.x, self.y);
        self.x += w + GAP;
        self.row_height = self.row_height.max(h);
        Some(pos)
    }

    pub fn clear(&mut self) {
        *self = Self::new(self.size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_left_to_right_then_new_row() {
        let mut p = ShelfPacker::new(10);
        assert_eq!(p.alloc(4, 3), Some((0, 0)));
        assert_eq!(p.alloc(4, 5), Some((5, 0)));
        // Doesn't fit in the remaining 1px: next row starts below the tallest (5) + gap.
        assert_eq!(p.alloc(4, 2), Some((0, 6)));
    }

    #[test]
    fn reports_full_and_oversized() {
        let mut p = ShelfPacker::new(10);
        assert_eq!(p.alloc(11, 1), None);
        assert_eq!(p.alloc(10, 8), Some((0, 0)));
        assert_eq!(p.alloc(10, 3), None);
    }

    #[test]
    fn placements_never_overlap() {
        let mut p = ShelfPacker::new(64);
        let mut rects = Vec::new();
        for i in 0..40u32 {
            let (w, h) = (3 + i % 7, 2 + i % 5);
            if let Some((x, y)) = p.alloc(w, h) {
                rects.push((x, y, w, h));
            }
        }
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                let apart =
                    a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1;
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn clear_starts_over() {
        let mut p = ShelfPacker::new(8);
        p.alloc(8, 8);
        assert_eq!(p.alloc(1, 1), None);
        p.clear();
        assert_eq!(p.alloc(1, 1), Some((0, 0)));
    }
}
