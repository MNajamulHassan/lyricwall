//! Lyric text: font loading, SDF glyph cache, layout and drawing.

use crate::atlas::ShelfPacker;
use crate::sdf::sdf_from_coverage;
use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, VariableFont};
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;
use wgpu::util::DeviceExt;

// Adwaita Sans (Inter-derived, SIL OFL 1.1); see assets/LICENSE-AdwaitaSans.
const FONT: &[u8] = include_bytes!("../assets/AdwaitaSans-Regular.ttf");
const WEIGHT: f32 = 600.0; // SemiBold
/// Glyphs are rasterised once at this size; any display size samples the same SDF.
const SDF_PX: f32 = 48.0;
/// Distance-field range in SDF pixels on each side of the outline.
const SPREAD: usize = 6;
const ATLAS_SIZE: u32 = 1024;

/// Font size relative to surface height, and where the text block is centred.
const SIZE_OF_HEIGHT: f32 = 0.045;
/// Default vertical centre of the lyric block, as a fraction of height.
pub(crate) const DEFAULT_HEIGHT: f32 = 0.70;
const MAX_WIDTH: f32 = 0.80;
const LINE_SPACING: f32 = 1.15;
const DEBUG_SIZE_OF_HEIGHT: f32 = 0.018;
/// Below Omarchy/waybar-style top bars, which our full-screen surface sits under.
const DEBUG_TOP: f32 = 0.05;
/// Baseline of the status line (depth model progress), as a fraction of height.
const STATUS_Y: f32 = 0.94;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Instance {
    rect: [f32; 4],
    uv: [f32; 4],
    color: [f32; 4],
    params: [f32; 4],
}

#[derive(Debug, Clone, Copy)]
struct GlyphEntry {
    /// Atlas texels: x, y, w, h.
    atlas: [u32; 4],
    /// Top-left of the bitmap relative to the pen position on the baseline, in SDF px.
    offset: [f32; 2],
}

pub(crate) struct Text {
    font: FontRef<'static>,
    glyphs: HashMap<GlyphId, Option<GlyphEntry>>,
    packer: ShelfPacker,
    atlas: wgpu::Texture,
    screen: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
    instance_count: u32,
    /// Laid-out quads per line at `screen_size`, at full opacity.
    layouts: Vec<(String, Vec<Instance>)>,
    screen_size: (u32, u32),
    /// Vertical centre of the lyric block, 0 = top, 1 = bottom.
    height: f32,
}

impl Text {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        scene_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        // The bundled font is known-good; a failure here is a build error, not a runtime one.
        #[allow(clippy::expect_used)]
        let mut font = FontRef::try_from_slice(FONT).expect("bundled font is valid");
        font.set_variation(b"wght", WEIGHT);

        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glyph atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let screen = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("text screen"),
            contents: bytemuck::cast_slice(&[1.0f32, 1.0]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glyph atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("text"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    // Fragment too: it maps pixels to depth-map coordinates.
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
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let view = atlas.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("text"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: screen.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders/text.wgsl"));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("text"),
            bind_group_layouts: &[Some(&layout), Some(scene_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("text"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let instances = Self::instance_buffer(device, 256);

        Self {
            font,
            glyphs: HashMap::new(),
            packer: ShelfPacker::new(ATLAS_SIZE),
            atlas,
            screen,
            bind_group,
            pipeline,
            instances,
            instance_count: 0,
            layouts: Vec::new(),
            screen_size: (0, 0),
            height: DEFAULT_HEIGHT,
        }
    }

    fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("text instances"),
            size: (capacity * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub fn set_height(&mut self, height: f32) {
        if height != self.height {
            self.height = height;
            self.layouts.clear();
        }
    }

    /// Uploads instances for `lines` (text, opacity). Call before the render pass.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lines: &[(&str, f32)],
        debug: Option<&str>,
        status: Option<&str>,
        size: (u32, u32),
    ) {
        if self.screen_size != size {
            self.screen_size = size;
            self.layouts.clear();
            queue.write_buffer(
                &self.screen,
                0,
                bytemuck::cast_slice(&[size.0 as f32, size.1 as f32]),
            );
        }
        let mut instances = Vec::new();
        for &(text, alpha) in lines {
            let start = instances.len();
            instances.extend_from_slice(self.cached_layout(queue, text, size));
            for inst in &mut instances[start..] {
                inst.color[3] *= alpha;
            }
        }
        // Debug and status text change often, so they aren't cached, and they always
        // draw on top of the scene (params[1] = 1 skips the depth test).
        let start = instances.len();
        if let Some(d) = debug {
            let quads = self.layout_small(queue, d, size, Some(DEBUG_TOP));
            instances.extend(quads);
        }
        if let Some(st) = status {
            let quads = self.layout_small(queue, st, size, None);
            instances.extend(quads);
        }
        for inst in &mut instances[start..] {
            inst.params[1] = 1.0;
        }
        self.instance_count = instances.len() as u32;
        if instances.is_empty() {
            return;
        }
        let capacity = self.instances.size() as usize / std::mem::size_of::<Instance>();
        if instances.len() > capacity {
            self.instances = Self::instance_buffer(device, instances.len().next_power_of_two());
        }
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&instances));
    }

    fn cached_layout(&mut self, queue: &wgpu::Queue, text: &str, size: (u32, u32)) -> &[Instance] {
        let i = match self.layouts.iter().position(|(t, _)| t == text) {
            Some(i) => i,
            None => {
                let laid = self.layout(queue, text, size);
                // Only the fading-out and fading-in lines are ever needed.
                if self.layouts.len() >= 4 {
                    self.layouts.remove(0);
                }
                self.layouts.push((text.to_string(), laid));
                self.layouts.len() - 1
            }
        };
        &self.layouts[i].1
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, scene: &wgpu::BindGroup) {
        if self.instance_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_bind_group(1, scene, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..4, 0..self.instance_count);
    }

    /// Lyric line: wrapped and centred around `self.height`.
    fn layout(&mut self, queue: &wgpu::Queue, text: &str, size: (u32, u32)) -> Vec<Instance> {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let font_px = (h * SIZE_OF_HEIGHT).max(8.0);
        // FontRef is a cheap handle; cloning frees `self` for the glyph cache below.
        let font = self.font.clone();
        let scaled = font.as_scaled(PxScale::from(font_px));
        let lines = lyricwall_core::layout::wrap(text, w * MAX_WIDTH, |s| line_width(&scaled, s));
        let line_height = (scaled.height() + scaled.line_gap()) * LINE_SPACING;
        let first_baseline =
            h * self.height - line_height * lines.len() as f32 / 2.0 + scaled.ascent();
        self.place(
            queue,
            &font,
            &lines,
            font_px,
            None,
            first_baseline,
            line_height,
            w,
        )
    }

    /// Small text, one line per `\n`: left-aligned from `top` (fraction of height) for the
    /// debug overlay, or centred near the bottom for the status line when `top` is None.
    fn layout_small(
        &mut self,
        queue: &wgpu::Queue,
        text: &str,
        size: (u32, u32),
        top: Option<f32>,
    ) -> Vec<Instance> {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let font_px = (h * DEBUG_SIZE_OF_HEIGHT).max(10.0);
        let font = self.font.clone();
        let scaled = font.as_scaled(PxScale::from(font_px));
        let lines: Vec<String> = text.lines().map(String::from).collect();
        let line_height = (scaled.height() + scaled.line_gap()) * LINE_SPACING;
        let first_baseline = match top {
            Some(t) => h * t + scaled.ascent(),
            None => h * STATUS_Y - line_height * (lines.len() as f32 - 1.0),
        };
        self.place(
            queue,
            &font,
            &lines,
            font_px,
            top.map(|_| font_px),
            first_baseline,
            line_height,
            w,
        )
    }

    /// Glyph quads for `lines`, centred horizontally or starting at `left` (pixels).
    #[allow(clippy::too_many_arguments)]
    fn place(
        &mut self,
        queue: &wgpu::Queue,
        font: &FontRef<'static>,
        lines: &[String],
        font_px: f32,
        left: Option<f32>,
        first_baseline: f32,
        line_height: f32,
        width: f32,
    ) -> Vec<Instance> {
        let scaled = font.as_scaled(PxScale::from(font_px));
        let s = font_px / SDF_PX;
        let shadow_offset = font_px * 0.05;
        let mut text_quads = Vec::new();
        let mut shadow_quads = Vec::new();
        let mut baseline = first_baseline;
        for line in lines {
            let mut x = left.unwrap_or_else(|| (width - line_width(&scaled, line)) / 2.0);
            let mut prev: Option<GlyphId> = None;
            for c in line.chars() {
                let id = font.glyph_id(c);
                if let Some(p) = prev {
                    x += scaled.kern(p, id);
                }
                if let Some(entry) = self.glyph(queue, id) {
                    let [ax, ay, aw, ah] = entry.atlas;
                    let rect = [
                        x + entry.offset[0] * s,
                        baseline + entry.offset[1] * s,
                        aw as f32 * s,
                        ah as f32 * s,
                    ];
                    let a = ATLAS_SIZE as f32;
                    let uv = [
                        ax as f32 / a,
                        ay as f32 / a,
                        (ax + aw) as f32 / a,
                        (ay + ah) as f32 / a,
                    ];
                    shadow_quads.push(Instance {
                        rect: [
                            rect[0] + shadow_offset,
                            rect[1] + shadow_offset,
                            rect[2],
                            rect[3],
                        ],
                        uv,
                        color: [0.0, 0.0, 0.0, 0.75],
                        params: [0.15, 0.0, 0.0, 0.0],
                    });
                    text_quads.push(Instance {
                        rect,
                        uv,
                        color: [1.0, 1.0, 1.0, 1.0],
                        params: [0.0; 4],
                    });
                }
                x += scaled.h_advance(id);
                prev = Some(id);
            }
            baseline += line_height;
        }
        // Shadows first so every glyph's shadow sits under all text.
        shadow_quads.extend(text_quads);
        shadow_quads
    }

    /// Cached SDF glyph, generating and uploading it on first use. `None` for blank glyphs.
    fn glyph(&mut self, queue: &wgpu::Queue, id: GlyphId) -> Option<GlyphEntry> {
        if let Some(e) = self.glyphs.get(&id) {
            return *e;
        }
        let entry = self.rasterize(queue, id);
        self.glyphs.insert(id, entry);
        entry
    }

    fn rasterize(&mut self, queue: &wgpu::Queue, id: GlyphId) -> Option<GlyphEntry> {
        let outlined = self.font.outline_glyph(id.with_scale(SDF_PX))?;
        let bounds = outlined.px_bounds();
        let pad = SPREAD as u32;
        let w = bounds.width().ceil() as u32 + 2 * pad;
        let h = bounds.height().ceil() as u32 + 2 * pad;
        let mut coverage = vec![0.0f32; (w * h) as usize];
        outlined.draw(|x, y, c| {
            let i = ((y + pad) * w + x + pad) as usize;
            if let Some(px) = coverage.get_mut(i) {
                *px = c;
            }
        });
        let sdf = sdf_from_coverage(w as usize, h as usize, &coverage, SPREAD);

        let (x, y) = match self.packer.alloc(w, h) {
            Some(p) => p,
            None => {
                // shortcut: start over when full; fine for Latin lyrics, revisit for CJK.
                tracing::debug!("glyph atlas full, clearing");
                self.packer.clear();
                self.glyphs.clear();
                self.layouts.clear();
                self.packer.alloc(w, h)?
            }
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &sdf,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        Some(GlyphEntry {
            atlas: [x, y, w, h],
            offset: [bounds.min.x - pad as f32, bounds.min.y - pad as f32],
        })
    }
}

fn line_width<F: Font>(scaled: &impl ScaleFont<F>, line: &str) -> f32 {
    let mut width = 0.0;
    let mut prev: Option<GlyphId> = None;
    for c in line.chars() {
        let id = scaled.glyph_id(c);
        if let Some(p) = prev {
            width += scaled.kern(p, id);
        }
        width += scaled.h_advance(id);
        prev = Some(id);
    }
    width
}
