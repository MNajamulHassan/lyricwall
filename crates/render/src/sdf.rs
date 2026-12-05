//! Signed distance fields from rasterised glyph coverage.

/// Converts a coverage bitmap (0..1) into an 8-bit SDF: 128 ≈ the outline, higher is
/// inside, lower is outside, saturating `spread` pixels from the edge.
// shortcut: brute-force search in a (2*spread+1)^2 window per pixel. Fine for ~60px
// glyphs generated once each; switch to a proper EDT if glyphs get much bigger.
pub(crate) fn sdf_from_coverage(
    width: usize,
    height: usize,
    coverage: &[f32],
    spread: usize,
) -> Vec<u8> {
    let inside = |x: usize, y: usize| coverage[y * width + x] >= 0.5;
    let spread_f = spread as f32;
    let mut out = vec![0u8; width * height];
    for y in 0..height {
        for x in 0..width {
            let me = inside(x, y);
            let mut best = f32::MAX;
            let (x0, x1) = (x.saturating_sub(spread), (x + spread).min(width - 1));
            let (y0, y1) = (y.saturating_sub(spread), (y + spread).min(height - 1));
            for ny in y0..=y1 {
                for nx in x0..=x1 {
                    if inside(nx, ny) != me {
                        let (dx, dy) = (nx as f32 - x as f32, ny as f32 - y as f32);
                        best = best.min((dx * dx + dy * dy).sqrt());
                    }
                }
            }
            // The edge lies between the two pixel centres, so the true distance is ~0.5 less.
            let dist = (best - 0.5).clamp(0.0, spread_f);
            let signed = if me { dist } else { -dist };
            out[y * width + x] = ((0.5 + signed / (2.0 * spread_f)) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 21x21 bitmap with a filled square from 5..16 on both axes.
    fn square() -> Vec<f32> {
        let mut c = vec![0.0; 21 * 21];
        for y in 5..16 {
            for x in 5..16 {
                c[y * 21 + x] = 1.0;
            }
        }
        c
    }

    #[test]
    fn far_outside_and_deep_inside_saturate() {
        let s = sdf_from_coverage(21, 21, &square(), 4);
        assert_eq!(s[0], 0, "corner is far outside");
        assert_eq!(s[10 * 21 + 10], 255, "centre is deep inside");
    }

    #[test]
    fn edge_pixels_straddle_the_midpoint() {
        let s = sdf_from_coverage(21, 21, &square(), 4);
        let inside_edge = s[10 * 21 + 5];
        let outside_edge = s[10 * 21 + 4];
        assert!((128..170).contains(&inside_edge), "{inside_edge}");
        assert!((86..128).contains(&outside_edge), "{outside_edge}");
    }

    #[test]
    fn values_increase_towards_the_centre() {
        let s = sdf_from_coverage(21, 21, &square(), 4);
        let row: Vec<u8> = (0..=10).map(|x| s[10 * 21 + x]).collect();
        assert!(row.windows(2).all(|w| w[0] <= w[1]), "{row:?}");
    }

    #[test]
    fn empty_bitmap_is_all_outside() {
        let s = sdf_from_coverage(4, 4, &[0.0; 16], 2);
        assert!(s.iter().all(|&v| v == 0));
    }
}
