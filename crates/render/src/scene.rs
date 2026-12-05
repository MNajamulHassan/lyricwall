//! Scene mode GPU state: the wallpaper's depth map and where text sits in it.
//! Bound as group 1 by pipelines that need depth.

use crate::wallpaper::cover_params;
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

/// How text is placed in the scene. Depth values are 0 = far, 1 = near.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneSettings {
    /// Depth the text sits at; scene parts nearer than this hide it.
    pub text_depth: f32,
    /// Half-width of the soft edge, in depth units, to hide depth-map blur.
    pub feather: f32,
    /// Mouse parallax strength: the nearest pixels move up to this fraction of the
    /// screen. 0 disables it.
    pub parallax: f32,
}

impl Default for SceneSettings {
    fn default() -> Self {
        Self {
            text_depth: 0.5,
            feather: 0.04,
            parallax: 0.02,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Params {
    cover_scale: [f32; 2],
    cover_offset: [f32; 2],
    text_depth: f32,
    feather: f32,
    /// 1.0 once a depth map is loaded, else 0.0 (flat overlay).
    enabled: f32,
    /// Parallax strength; also how much the wallpaper is zoomed to hide its edges.
    strength: f32,
    /// Current mouse offset times strength, in screen-uv units.
    parallax: [f32; 2],
    _pad: [f32; 2],
}

pub(crate) struct Scene {
    pub layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
    params: wgpu::Buffer,
    sampler: wgpu::Sampler,
    settings: SceneSettings,
    enabled: bool,
    offset: [f32; 2],
    image_size: (u32, u32),
    target_size: (u32, u32),
}

impl Scene {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, image_size: (u32, u32)) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // Blurred depth, used only to compute the parallax shift.
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene params"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("depth"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        // Until a depth map arrives: a 1x1 "far" texture, so nothing is hidden.
        let flat = depth_texture(device, queue, 1, 1, &[0]);
        let bind_group = bind(device, &layout, &params, &flat, &flat, &sampler);
        let scene = Self {
            layout,
            bind_group,
            params,
            sampler,
            settings: SceneSettings::default(),
            enabled: false,
            offset: [0.0; 2],
            image_size,
            target_size: (0, 0),
        };
        scene.write(queue);
        scene
    }

    /// Uploads a depth map (0 = far, 65535 = near), `width` x `height`, and enables occlusion.
    pub fn set_depth(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        data: &[u16],
    ) {
        let bytes: Vec<u8> = data.iter().map(|v| (v >> 8) as u8).collect();
        let sharp = depth_texture(device, queue, width, height, &bytes);
        // A hard depth step makes the shift jump at a subject's outline, which tears or
        // doubles it. Shifting by blurred depth bends the image smoothly instead.
        let radius = ((width as f32 * BLUR_PER_1024 / 1024.0).round() as usize).max(1);
        let soft_bytes = blur(width as usize, height as usize, &bytes, radius);
        let soft = depth_texture(device, queue, width, height, &soft_bytes);
        self.bind_group = bind(
            device,
            &self.layout,
            &self.params,
            &sharp,
            &soft,
            &self.sampler,
        );
        self.enabled = true;
        self.write(queue);
    }

    pub fn set_settings(&mut self, queue: &wgpu::Queue, settings: SceneSettings) {
        if settings != self.settings {
            self.settings = settings;
            self.write(queue);
        }
    }

    /// Whether mouse parallax does anything (depth loaded and strength > 0).
    pub fn parallax_active(&self) -> bool {
        self.enabled && self.settings.parallax > 0.0
    }

    /// `offset` in -1..=1 per axis from the smoothed pointer.
    pub fn set_parallax(&mut self, queue: &wgpu::Queue, offset: [f32; 2]) {
        if offset != self.offset {
            self.offset = offset;
            self.write(queue);
        }
    }

    pub fn set_target(&mut self, queue: &wgpu::Queue, size: (u32, u32)) {
        if size != self.target_size {
            self.target_size = size;
            self.write(queue);
        }
    }

    fn write(&self, queue: &wgpu::Queue) {
        let cover = cover_params(self.image_size, self.target_size);
        let p = Params {
            cover_scale: cover.scale,
            cover_offset: cover.offset,
            text_depth: self.settings.text_depth,
            feather: self.settings.feather.max(0.001),
            enabled: if self.enabled { 1.0 } else { 0.0 },
            strength: if self.parallax_active() {
                self.settings.parallax
            } else {
                0.0
            },
            parallax: if self.parallax_active() {
                [
                    self.offset[0] * self.settings.parallax,
                    self.offset[1] * self.settings.parallax,
                ]
            } else {
                [0.0; 2]
            },
            _pad: [0.0; 2],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&p));
    }
}

fn depth_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    w: u32,
    h: u32,
    bytes: &[u8],
) -> wgpu::Texture {
    device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("depth map"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytes,
    )
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    params: &wgpu::Buffer,
    sharp: &wgpu::Texture,
    soft: &wgpu::Texture,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let view = sharp.create_view(&Default::default());
    let soft_view = soft.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scene"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: params.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&soft_view),
            },
        ],
    })
}

/// Blur radius in texels for a 1024-wide depth map. The shift must change by less than
/// one texel per texel or the image folds (doubles); this keeps that true up to
/// parallax ~0.04.
const BLUR_PER_1024: f32 = 8.0;

/// Three box-blur passes (≈ Gaussian, sigma ≈ `radius`), edges clamped.
pub(crate) fn blur(w: usize, h: usize, src: &[u8], radius: usize) -> Vec<u8> {
    let mut a = src.to_vec();
    let mut b = vec![0u8; a.len()];
    for _ in 0..3 {
        for y in 0..h {
            box_line(&a, &mut b, y * w, 1, w, radius);
        }
        for x in 0..w {
            box_line(&b, &mut a, x, w, h, radius);
        }
    }
    a
}

/// Running-sum box filter along one row or column of `n` samples.
fn box_line(src: &[u8], dst: &mut [u8], start: usize, stride: usize, n: usize, radius: usize) {
    if n == 0 {
        return;
    }
    let last = n as isize - 1;
    let at = |i: isize| u32::from(src[start + i.clamp(0, last) as usize * stride]);
    let r = radius as isize;
    let div = (2 * r + 1) as u32;
    let mut sum: u32 = (-r..=r).map(at).sum();
    for i in 0..n as isize {
        dst[start + i as usize * stride] = ((sum + div / 2) / div) as u8;
        sum = sum + at(i + r + 1) - at(i - r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_keeps_flat_images_flat() {
        assert_eq!(blur(5, 4, &[77; 20], 2), vec![77; 20]);
    }

    #[test]
    fn blur_turns_a_step_into_a_monotonic_ramp() {
        // 40 px row: 0 on the left half, 255 on the right.
        let row: Vec<u8> = (0..40).map(|x| if x < 20 { 0 } else { 255 }).collect();
        let out = blur(40, 1, &row, 4);
        assert!(out.windows(2).all(|p| p[0] <= p[1]), "{out:?}");
        assert_eq!((out[0], out[39]), (0, 255));
        // The jump is spread out: no neighbouring pair differs by more than a fraction of it.
        let max_step = out.windows(2).map(|p| p[1] - p[0]).max().unwrap_or(0);
        assert!(max_step < 64, "max step {max_step}");
    }

    #[test]
    fn blur_handles_tiny_images() {
        assert_eq!(blur(1, 1, &[9], 8), vec![9]);
    }
}
