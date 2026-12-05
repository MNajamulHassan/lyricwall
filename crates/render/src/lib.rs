//! wgpu renderer: wallpaper and (later) lyrics text.

mod atlas;
mod scene;
mod sdf;
mod text;
mod wallpaper;

use lyricwall_core::anim::LineTransition;
use lyricwall_core::parallax::Parallax;
use scene::Scene;
pub use scene::SceneSettings;
use std::path::Path;
use std::time::Instant;
use text::Text;
use wallpaper::Wallpaper;

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("could not load image {path}: {source}")]
    Image {
        path: String,
        source: image::ImageError,
    },
    #[error("no suitable GPU adapter: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("could not open GPU device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("GPU readback failed: {0}")]
    Readback(String),
}

/// Shared GPU objects. One per process; surfaces come and go.
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    /// Pass the first surface if there is one so the adapter is guaranteed to present to it.
    pub async fn new(
        instance: wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Self, RenderError> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                // A wallpaper should never wake a discrete GPU.
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: surface,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await?;
        tracing::info!("GPU: {:?}", adapter.get_info());
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("lyricwall"),
                required_limits: wgpu::Limits::downlevel_defaults()
                    .using_resolution(adapter.limits()),
                ..Default::default()
            })
            .await?;
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
        })
    }

    pub fn max_texture_size(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }
}

/// Loads a wallpaper image, shrinking it if it exceeds the GPU's texture size limit.
pub fn load_image(path: &Path, max_size: u32) -> Result<image::RgbaImage, RenderError> {
    let img = image::open(path).map_err(|source| RenderError::Image {
        path: path.display().to_string(),
        source,
    })?;
    let img = if img.width() > max_size || img.height() > max_size {
        tracing::info!("wallpaper is larger than {max_size}px, downscaling");
        img.resize(max_size, max_size, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    Ok(img.to_rgba8())
}

pub struct Renderer {
    wallpaper: Wallpaper,
    scene: Scene,
    text: Text,
    lyric: LineTransition,
    parallax: Parallax,
    debug: Option<String>,
    status: Option<String>,
}

impl Renderer {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, image: &image::RgbaImage) -> Self {
        let scene = Scene::new(&gpu.device, &gpu.queue, image.dimensions());
        Self {
            wallpaper: Wallpaper::new(&gpu.device, &gpu.queue, format, image, &scene.layout),
            text: Text::new(&gpu.device, format, &scene.layout),
            scene,
            lyric: LineTransition::default(),
            parallax: Parallax::default(),
            debug: None,
            status: None,
        }
    }

    /// The line to show from `now` on; `None` or blank fades the text out.
    pub fn set_lyric(&mut self, line: Option<&str>, now: Instant) {
        self.lyric.set(line, now);
    }

    /// Enables Scene mode with a depth map (0 = far, 65535 = near) for the wallpaper.
    pub fn set_depth(&mut self, gpu: &Gpu, width: u32, height: u32, data: &[u16]) {
        self.scene
            .set_depth(&gpu.device, &gpu.queue, width, height, data);
    }

    pub fn set_scene_settings(&mut self, gpu: &Gpu, settings: SceneSettings) {
        self.scene.set_settings(&gpu.queue, settings);
    }

    /// Pointer position in 0..=1 surface coordinates, or `None` when it left. Returns
    /// true if parallax is active, i.e. the caller should redraw.
    pub fn set_pointer(&mut self, pos: Option<(f32, f32)>) -> bool {
        self.parallax.set_pointer(pos);
        self.scene.parallax_active()
    }

    /// Vertical centre of the lyric block: 0 = top of the screen, 1 = bottom.
    pub fn set_text_height(&mut self, height: f32) {
        self.text.set_height(height);
    }

    /// Small status line near the bottom (e.g. depth model progress), or `None`.
    pub fn set_status(&mut self, text: Option<&str>) {
        self.status = text.map(String::from);
    }

    /// Debug overlay text (one item per line), or `None` to hide it.
    pub fn set_debug(&mut self, text: Option<&str>) {
        self.debug = text.map(String::from);
    }

    /// Draws the frame for time `now` into `target` (`size` pixels). Returns true while
    /// an animation is running and another frame should follow.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        target: &wgpu::TextureView,
        size: (u32, u32),
        now: Instant,
    ) -> bool {
        let lines = self.lyric.visible(now);
        self.scene.set_target(&gpu.queue, size);
        let offset = self.parallax.step(now);
        self.scene.set_parallax(&gpu.queue, offset);
        self.text.prepare(
            &gpu.device,
            &gpu.queue,
            &lines,
            self.debug.as_deref(),
            self.status.as_deref(),
            size,
        );
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.wallpaper
                .draw(&gpu.queue, &mut pass, size, &self.scene.bind_group);
            self.text.draw(&mut pass, &self.scene.bind_group);
        }
        gpu.queue.submit([encoder.finish()]);
        self.lyric.animating(now) || (self.scene.parallax_active() && !self.parallax.settled())
    }
}

/// Renders one frame offscreen at `size` and saves it as a PNG. Used to check visuals
/// without a desktop surface.
/// Depth map plus placement for a Scene-mode snapshot.
pub struct SnapshotDepth<'a> {
    pub width: u32,
    pub height: u32,
    pub data: &'a [u16],
    pub settings: SceneSettings,
    /// Pointer position (0..=1) to render the settled parallax for.
    pub pointer: Option<(f32, f32)>,
}

/// Vertical position used when no `--height` is given.
pub const DEFAULT_TEXT_HEIGHT: f32 = text::DEFAULT_HEIGHT;

pub async fn snapshot(
    image: &image::RgbaImage,
    lyric: Option<&str>,
    debug: Option<&str>,
    depth: Option<SnapshotDepth<'_>>,
    text_height: f32,
    size: (u32, u32),
    out: &Path,
) -> Result<(), RenderError> {
    let gpu = Gpu::new(
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env()),
        None,
    )
    .await?;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("snapshot"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let mut renderer = Renderer::new(&gpu, format, image);
    // Draw as if the fade-in had already finished.
    let now = Instant::now();
    renderer.set_lyric(lyric, now);
    renderer.set_debug(debug);
    renderer.set_text_height(text_height);
    let mut settle = false;
    if let Some(d) = depth {
        renderer.set_depth(&gpu, d.width, d.height, d.data);
        renderer.set_scene_settings(&gpu, d.settings);
        settle = renderer.set_pointer(d.pointer);
    }
    let view = texture.create_view(&Default::default());
    if settle {
        // Starts the parallax easing clock; the frame we keep is long after, fully settled.
        renderer.draw(&gpu, &view, size, now);
    }
    renderer.draw(&gpu, &view, size, now + std::time::Duration::from_secs(5));

    // Rows in a texture-to-buffer copy must be 256-byte aligned.
    let unpadded = size.0 * 4;
    let padded =
        unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("snapshot readback"),
        size: u64::from(padded) * u64::from(size.1),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(size.1),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([encoder.finish()]);

    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| RenderError::Readback(e.to_string()))?;
    let data = slice
        .get_mapped_range()
        .map_err(|e| RenderError::Readback(e.to_string()))?;
    let mut pixels = Vec::with_capacity((unpadded * size.1) as usize);
    for row in data.chunks(padded as usize) {
        pixels.extend_from_slice(&row[..unpadded as usize]);
    }
    let img = image::RgbaImage::from_raw(size.0, size.1, pixels)
        .ok_or_else(|| RenderError::Readback("pixel buffer size mismatch".into()))?;
    img.save(out).map_err(|source| RenderError::Image {
        path: out.display().to_string(),
        source,
    })
}
