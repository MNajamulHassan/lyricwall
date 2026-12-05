//! Static image wallpaper, drawn to cover the whole surface.

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct CoverParams {
    pub scale: [f32; 2],
    pub offset: [f32; 2],
}

/// UV transform that makes an `image`-sized texture cover a `target`-sized surface,
/// centred, cropping whichever axis overflows.
pub(crate) fn cover_params(image: (u32, u32), target: (u32, u32)) -> CoverParams {
    let (iw, ih) = (image.0.max(1) as f32, image.1.max(1) as f32);
    let (tw, th) = (target.0.max(1) as f32, target.1.max(1) as f32);
    let (img_aspect, tgt_aspect) = (iw / ih, tw / th);
    let scale = if img_aspect > tgt_aspect {
        [tgt_aspect / img_aspect, 1.0]
    } else {
        [1.0, img_aspect / tgt_aspect]
    };
    CoverParams {
        scale,
        offset: [(1.0 - scale[0]) / 2.0, (1.0 - scale[1]) / 2.0],
    }
}

pub(crate) struct Wallpaper {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    params: wgpu::Buffer,
    image_size: (u32, u32),
    target_size: (u32, u32),
}

impl Wallpaper {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        image: &image::RgbaImage,
        scene_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let image_size = image.dimensions();
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("wallpaper"),
                size: wgpu::Extent3d {
                    width: image_size.0,
                    height: image_size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            image.as_raw(),
        );
        let view = texture.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wallpaper"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wallpaper params"),
            contents: bytemuck::bytes_of(&cover_params(image_size, image_size)),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders/wallpaper.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wallpaper"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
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
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wallpaper"),
            layout: &layout,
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
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wallpaper"),
            bind_group_layouts: &[Some(&layout), Some(scene_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wallpaper"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        Self {
            pipeline,
            bind_group,
            params,
            image_size,
            target_size: image_size,
        }
    }

    pub fn draw(
        &mut self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'_>,
        target: (u32, u32),
        scene: &wgpu::BindGroup,
    ) {
        if target != self.target_size {
            self.target_size = target;
            let p = cover_params(self.image_size, target);
            queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&p));
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_bind_group(1, scene, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_aspect_uses_whole_image() {
        let p = cover_params((3840, 2160), (1920, 1080));
        assert_eq!(p.scale, [1.0, 1.0]);
        assert_eq!(p.offset, [0.0, 0.0]);
    }

    #[test]
    fn wider_image_crops_sides() {
        // 2:1 image on a 1:1 screen: show the middle half horizontally.
        let p = cover_params((2000, 1000), (1000, 1000));
        assert_eq!(p.scale, [0.5, 1.0]);
        assert_eq!(p.offset, [0.25, 0.0]);
    }

    #[test]
    fn taller_image_crops_top_and_bottom() {
        let p = cover_params((1000, 2000), (1000, 1000));
        assert_eq!(p.scale, [1.0, 0.5]);
        assert_eq!(p.offset, [0.0, 0.25]);
    }

    #[test]
    fn zero_sizes_do_not_divide_by_zero() {
        let p = cover_params((0, 0), (0, 0));
        assert!(p.scale.iter().chain(&p.offset).all(|v| v.is_finite()));
    }
}
