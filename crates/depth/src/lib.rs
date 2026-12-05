//! Monocular depth estimation (Depth Anything V2 Small via ONNX Runtime) for Scene mode.

pub mod cache;
pub mod model;
mod process;

use image::{imageops::FilterType, ImageBuffer, Luma, RgbaImage};
use std::path::Path;

/// Longest side of stored depth maps; plenty for a soft occlusion mask.
const MAX_DEPTH_SIDE: u32 = 1024;

#[derive(Debug, thiserror::Error)]
pub enum DepthError {
    #[error("ONNX Runtime: {0}")]
    Ort(String),
    #[error("could not load ONNX Runtime ({0}); on Arch install it with `sudo pacman -S onnxruntime-cpu`, or set ORT_DYLIB_PATH")]
    Runtime(String),
    #[error("model download failed: {0}")]
    Download(#[from] reqwest::Error),
    #[error("downloaded model is corrupt (sha256 {actual}, expected {expected})")]
    Checksum { expected: String, actual: String },
    #[error("unexpected model output shape {0:?}")]
    Shape(Vec<i64>),
    #[error("depth map image: {0}")]
    Image(#[from] image::ImageError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl<T> From<ort::Error<T>> for DepthError {
    fn from(e: ort::Error<T>) -> Self {
        DepthError::Ort(e.to_string())
    }
}

/// Per-pixel depth, 0 = farthest, 65535 = nearest.
#[derive(Debug, Clone, PartialEq)]
pub struct DepthMap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u16>,
}

impl DepthMap {
    fn from_unit(width: u32, height: u32, unit: &[f32]) -> Self {
        Self {
            width,
            height,
            data: unit
                .iter()
                .map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16)
                .collect(),
        }
    }

    pub fn save_png(&self, path: &Path) -> Result<(), DepthError> {
        let img: ImageBuffer<Luma<u16>, Vec<u16>> =
            ImageBuffer::from_raw(self.width, self.height, self.data.clone())
                .ok_or_else(|| DepthError::Shape(vec![self.width.into(), self.height.into()]))?;
        img.save(path)?;
        Ok(())
    }

    pub fn load_png(path: &Path) -> Result<Self, DepthError> {
        let img = image::open(path)?.into_luma16();
        Ok(Self {
            width: img.width(),
            height: img.height(),
            data: img.into_raw(),
        })
    }
}

pub struct DepthEstimator {
    session: ort::session::Session,
    // Sessions only hold a weak reference to the environment; keep it alive here.
    _env: ort::environment::Environment,
}

impl DepthEstimator {
    /// Loads ONNX Runtime (`$ORT_DYLIB_PATH` or the system `libonnxruntime`) and the model.
    pub fn new(model: &Path) -> Result<Self, DepthError> {
        let dylib = std::env::var_os("ORT_DYLIB_PATH")
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{}onnxruntime{}",
                    std::env::consts::DLL_PREFIX,
                    std::env::consts::DLL_SUFFIX
                )
                .into()
            });
        let env = ort::init_from(&dylib)
            .map_err(|e| DepthError::Runtime(e.to_string()))?
            .with_name("lyricwall")
            .build()?;

        let builder = ort::session::Session::builder(&env)?;
        #[cfg(target_os = "windows")]
        let builder = builder.with_execution_providers([
            ort::ep::DirectML::default().build(),
            ort::ep::CPU::default().build(),
        ])?;
        let session = { builder }.commit_from_file(model)?;
        Ok(Self { session, _env: env })
    }

    /// Estimates depth for `image`. Takes ~seconds on CPU; run it off the UI thread.
    pub fn estimate(&mut self, image: &RgbaImage) -> Result<DepthMap, DepthError> {
        let (iw, ih) = process::input_size(image.width(), image.height());
        let resized = image::imageops::resize(image, iw, ih, FilterType::Triangle);
        let tensor = ort::value::Tensor::from_array((
            [1usize, 3, ih as usize, iw as usize],
            process::to_tensor(iw, ih, resized.as_raw()),
        ))?;
        let outputs = self.session.run(ort::inputs![tensor])?;
        let (shape, raw) = outputs[0].try_extract_tensor::<f32>()?;
        let dims: Vec<i64> = shape.iter().copied().collect();
        // Expected [1, H, W]; tolerate [1, 1, H, W].
        let (oh, ow) = match dims.as_slice() {
            [.., h, w] if *h > 0 && *w > 0 && (h * w) as usize == raw.len() => {
                (*h as u32, *w as u32)
            }
            _ => return Err(DepthError::Shape(dims)),
        };
        let unit = process::normalize(raw);
        let small = DepthMap::from_unit(ow, oh, &unit);

        let (tw, th) = process::output_size(image.width(), image.height(), MAX_DEPTH_SIDE);
        let buf: ImageBuffer<Luma<u16>, Vec<u16>> = ImageBuffer::from_raw(ow, oh, small.data)
            .ok_or_else(|| DepthError::Shape(dims.clone()))?;
        let out = image::imageops::resize(&buf, tw, th, FilterType::CatmullRom);
        Ok(DepthMap {
            width: tw,
            height: th,
            data: out.into_raw(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_png_roundtrip() {
        let dir = std::env::temp_dir().join(format!("lyricwall-depth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let map = DepthMap::from_unit(3, 2, &[0.0, 0.5, 1.0, 0.25, 0.75, 1.0]);
        let path = dir.join("d.png");
        map.save_png(&path).unwrap();
        assert_eq!(DepthMap::load_png(&path).unwrap(), map);
        let _ = std::fs::remove_dir_all(dir);
    }
}
