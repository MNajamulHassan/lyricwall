//! Pure pre- and post-processing around the depth model.

/// Longest input side the model was trained around.
const INPUT_LONG_SIDE: u32 = 518;
/// The ViT patch size; input sides must be multiples of it.
const PATCH: u32 = 14;
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// Model input size for an image: long side ~518, aspect kept, both sides multiples of 14.
pub(crate) fn input_size(width: u32, height: u32) -> (u32, u32) {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let scale = INPUT_LONG_SIDE as f32 / w.max(h);
    let snap = |v: f32| (((v * scale) / PATCH as f32).round() as u32).max(1) * PATCH;
    (snap(w), snap(h))
}

/// RGBA pixels (already resized to the input size) → NCHW float tensor, ImageNet-normalised.
pub(crate) fn to_tensor(width: u32, height: u32, rgba: &[u8]) -> Vec<f32> {
    let plane = (width * height) as usize;
    let mut out = vec![0.0f32; 3 * plane];
    for (i, px) in rgba.as_chunks::<4>().0.iter().take(plane).enumerate() {
        for c in 0..3 {
            out[c * plane + i] = (f32::from(px[c]) / 255.0 - MEAN[c]) / STD[c];
        }
    }
    out
}

/// Scales raw model output to 0..1 (1 = nearest). A flat output becomes all zeros.
pub(crate) fn normalize(raw: &[f32]) -> Vec<f32> {
    let (lo, hi) = raw
        .iter()
        .filter(|v| v.is_finite())
        .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let range = hi - lo;
    if !range.is_finite() || range <= f32::EPSILON {
        return vec![0.0; raw.len()];
    }
    raw.iter()
        .map(|&v| if v.is_finite() { (v - lo) / range } else { 0.0 })
        .collect()
}

/// Output size for a depth map of an image: aspect kept, long side at most `max_side`.
pub(crate) fn output_size(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    let long = width.max(height).max(1);
    if long <= max_side {
        return (width.max(1), height.max(1));
    }
    let scale = max_side as f32 / long as f32;
    (
        ((width as f32 * scale).round() as u32).max(1),
        ((height as f32 * scale).round() as u32).max(1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_size_keeps_aspect_and_patch_multiples() {
        let (w, h) = input_size(3840, 2160);
        assert_eq!(w % 14, 0);
        assert_eq!(h % 14, 0);
        assert_eq!(w, 518);
        assert!((w as f32 / h as f32 - 16.0 / 9.0).abs() < 0.05, "{w}x{h}");
        assert_eq!(input_size(1000, 1000), (518, 518));
        let (w, h) = input_size(1080, 1920);
        assert_eq!((w % 14, h % 14, h), (0, 0, 518));
    }

    #[test]
    fn input_size_never_zero() {
        assert_eq!(input_size(10000, 1), (518, 14));
        assert_eq!(input_size(0, 0), (518, 518));
    }

    #[test]
    fn tensor_is_planar_and_normalised() {
        // 2 pixels: pure red, pure black.
        let t = to_tensor(2, 1, &[255, 0, 0, 255, 0, 0, 0, 255]);
        assert_eq!(t.len(), 6);
        assert!((t[0] - (1.0 - 0.485) / 0.229).abs() < 1e-5, "R of red");
        assert!((t[1] - (-0.485 / 0.229)).abs() < 1e-5, "R of black");
        assert!(
            (t[2] - (-0.456 / 0.224)).abs() < 1e-5,
            "G plane starts at index 2"
        );
    }

    #[test]
    fn normalize_scales_to_unit_range() {
        assert_eq!(normalize(&[2.0, 4.0, 3.0]), vec![0.0, 1.0, 0.5]);
    }

    #[test]
    fn normalize_handles_flat_and_nan() {
        assert_eq!(normalize(&[5.0, 5.0]), vec![0.0, 0.0]);
        assert_eq!(normalize(&[0.0, f32::NAN, 2.0]), vec![0.0, 0.0, 1.0]);
        assert!(normalize(&[]).is_empty());
    }

    #[test]
    fn output_size_caps_long_side() {
        assert_eq!(output_size(3840, 2160, 1024), (1024, 576));
        assert_eq!(output_size(800, 600, 1024), (800, 600));
        assert_eq!(output_size(1080, 1920, 1024), (576, 1024));
    }
}
