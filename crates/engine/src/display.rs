//! Glue between the desktop host (event loop + surface) and the wgpu renderer.
//! Runs on its own thread; the tokio side only wakes it.

use lyricwall_host::{HostApp, RawTarget, SurfaceId};
use lyricwall_render::{Gpu, Renderer};
use std::sync::{Arc, Mutex};

/// What the wallpaper should show. Written by the engine, read on each draw.
#[derive(Debug, Default)]
pub struct ScreenState {
    pub lyric: Option<String>,
    /// Debug overlay text; `None` hides it. The display adds its own FPS line.
    pub debug: Option<String>,
    /// Status line near the bottom (depth model progress, errors).
    pub status: Option<String>,
    /// Scene mode depth map, once ready.
    pub depth: Option<Arc<lyricwall_depth::DepthMap>>,
}

pub type SharedState = Arc<Mutex<ScreenState>>;

struct Target {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
}

pub struct Display {
    rt: tokio::runtime::Handle,
    image: image::RgbaImage,
    gpu: Option<Gpu>,
    renderer: Option<Renderer>,
    // shortcut: one surface; multi-monitor (phase 6) turns this into a map by SurfaceId.
    target: Option<Target>,
    lyric: SharedState,
    /// Draw times in the last second, for the debug overlay's FPS.
    frames: std::collections::VecDeque<std::time::Instant>,
    scene: lyricwall_render::SceneSettings,
    text_height: f32,
    /// The depth map currently on the GPU, to notice when a new one arrives.
    uploaded_depth: Option<Arc<lyricwall_depth::DepthMap>>,
    failed: bool,
}

impl Display {
    pub fn new(
        rt: tokio::runtime::Handle,
        image: image::RgbaImage,
        lyric: SharedState,
        scene: lyricwall_render::SceneSettings,
        text_height: f32,
    ) -> Self {
        Self {
            rt,
            image,
            gpu: None,
            renderer: None,
            target: None,
            lyric,
            frames: Default::default(),
            scene,
            text_height,
            uploaded_depth: None,
            failed: false,
        }
    }

    fn fail(&mut self, msg: impl std::fmt::Display) {
        tracing::error!("display: {msg}");
        self.failed = true;
    }

    fn setup(&mut self, raw: RawTarget, size: (u32, u32)) -> anyhow::Result<()> {
        if self.target.is_none() {
            let instance = match &self.gpu {
                Some(gpu) => gpu.instance.clone(),
                None => wgpu::Instance::new(
                    wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
                ),
            };
            // SAFETY: the host keeps the display and surface alive until `closed`, where
            // we drop this wgpu surface first.
            let surface = unsafe {
                instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: Some(raw.display),
                    raw_window_handle: raw.window,
                })
            }?;
            if self.gpu.is_none() {
                self.gpu = Some(self.rt.block_on(Gpu::new(instance, Some(&surface)))?);
            }
            let gpu = self.gpu.as_ref().ok_or_else(|| anyhow::anyhow!("no GPU"))?;
            let caps = surface.get_capabilities(&gpu.adapter);
            // An sRGB format keeps colours identical to the snapshot path.
            let format = caps
                .formats
                .iter()
                .copied()
                .find(|f| f.remove_srgb_suffix() != *f)
                .or_else(|| caps.formats.first().copied())
                .ok_or_else(|| anyhow::anyhow!("surface supports no formats"))?;
            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format,
                width: size.0,
                height: size.1,
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 2,
                alpha_mode: if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
                    wgpu::CompositeAlphaMode::Opaque
                } else {
                    caps.alpha_modes[0]
                },
                view_formats: vec![],
                color_space: wgpu::SurfaceColorSpace::Auto,
            };
            if self.renderer.is_none() {
                let mut renderer = Renderer::new(gpu, format, &self.image);
                renderer.set_text_height(self.text_height);
                self.renderer = Some(renderer);
            }
            self.target = Some(Target { surface, config });
        }
        let (Some(gpu), Some(t)) = (&self.gpu, &mut self.target) else {
            return Ok(());
        };
        t.config.width = size.0;
        t.config.height = size.1;
        t.surface.configure(&gpu.device, &t.config);
        tracing::info!("surface configured at {}x{}", size.0, size.1);
        Ok(())
    }
}

impl HostApp for Display {
    fn configure(&mut self, _id: SurfaceId, target: RawTarget, size_px: (u32, u32)) {
        if let Err(e) = self.setup(target, size_px) {
            self.fail(format!("{e:#}"));
        }
    }

    fn closed(&mut self, _id: SurfaceId) {
        self.target = None;
    }

    fn draw(&mut self, _id: SurfaceId) -> bool {
        let (Some(gpu), Some(renderer), Some(t)) = (&self.gpu, &mut self.renderer, &self.target)
        else {
            return false;
        };
        let frame = match t.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                t.surface.configure(&gpu.device, &t.config);
                return true;
            }
            other => {
                tracing::debug!("skipping frame: {other:?}");
                return false;
            }
        };
        let now = std::time::Instant::now();
        self.frames.push_back(now);
        while self
            .frames
            .front()
            .is_some_and(|t| now.duration_since(*t).as_secs_f32() > 1.0)
        {
            self.frames.pop_front();
        }
        if let Ok(state) = self.lyric.lock() {
            renderer.set_lyric(state.lyric.as_deref(), now);
            let debug = state
                .debug
                .as_ref()
                .map(|d| format!("fps: {}\n{d}", self.frames.len()));
            renderer.set_debug(debug.as_deref());
            renderer.set_status(state.status.as_deref());
            if let Some(depth) = &state.depth {
                let fresh = self
                    .uploaded_depth
                    .as_ref()
                    .is_none_or(|d| !Arc::ptr_eq(d, depth));
                if fresh {
                    renderer.set_depth(gpu, depth.width, depth.height, &depth.data);
                    renderer.set_scene_settings(gpu, self.scene);
                    self.uploaded_depth = Some(depth.clone());
                }
            }
        }
        let view = frame.texture.create_view(&Default::default());
        let animating = renderer.draw(gpu, &view, (t.config.width, t.config.height), now);
        gpu.queue.present(frame);
        animating
    }

    fn pointer(&mut self, _id: SurfaceId, pos: Option<(f32, f32)>) -> bool {
        self.renderer.as_mut().is_some_and(|r| r.set_pointer(pos))
    }

    fn should_quit(&self) -> bool {
        self.failed
    }
}
