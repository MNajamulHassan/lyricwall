//! Wayland host: a full-screen wlr-layer-shell surface on the background layer.

use crate::{DesktopHost, HostApp, HostError, RawTarget, SurfaceId, Waker};
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            self,
            ping::{make_ping, PingSource},
            EventLoop,
        },
        calloop_wayland_source::WaylandSource,
        client::{
            globals::registry_queue_init,
            protocol::{wl_output, wl_surface},
            Connection, Proxy, QueueHandle,
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
};
use std::ptr::NonNull;
use std::sync::Arc;

// shortcut: one surface on the compositor's chosen output; multi-monitor is phase 6.
const ID: SurfaceId = SurfaceId(0);

pub struct WaylandHost {
    conn: Connection,
    ping: calloop::ping::Ping,
    ping_source: PingSource,
    layer: Layer,
}

impl WaylandHost {
    /// `layer` is normally `Layer::Background`; `Layer::Bottom` is a fallback if another
    /// background client draws over us.
    pub fn connect(layer: Layer) -> Result<Self, HostError> {
        let conn = Connection::connect_to_env().map_err(platform)?;
        let (ping, ping_source) = make_ping().map_err(platform)?;
        Ok(Self {
            conn,
            ping,
            ping_source,
            layer,
        })
    }
}

fn platform(e: impl std::fmt::Display) -> HostError {
    HostError::Platform(e.to_string())
}

impl DesktopHost for WaylandHost {
    fn waker(&self) -> Waker {
        let ping = self.ping.clone();
        Waker(Arc::new(move || ping.ping()))
    }

    fn run(self, app: Box<dyn HostApp>) -> Result<(), HostError> {
        let (globals, queue) = registry_queue_init(&self.conn).map_err(platform)?;
        let qh = queue.handle();
        let compositor = CompositorState::bind(&globals, &qh).map_err(platform)?;
        let layer_shell = LayerShell::bind(&globals, &qh)
            .map_err(|e| platform(format!("compositor has no wlr-layer-shell ({e})")))?;

        let surface = compositor.create_surface(&qh);
        let layer =
            layer_shell.create_layer_surface(&qh, surface, self.layer, Some("lyricwall"), None);
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        // -1: cover the whole output, ignoring bars' exclusive zones.
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();

        let mut state = State {
            registry: RegistryState::new(&globals),
            output: OutputState::new(&globals, &qh),
            display_ptr: self.conn.backend().display_ptr().cast(),
            layer,
            qh: qh.clone(),
            app,
            logical: (0, 0),
            scale: 1,
            configured: false,
            frame_pending: false,
            animating: false,
            closed: false,
        };

        let mut event_loop: EventLoop<State> = EventLoop::try_new().map_err(platform)?;
        let handle = event_loop.handle();
        WaylandSource::new(self.conn.clone(), queue)
            .insert(handle.clone())
            .map_err(|e| platform(e.error))?;
        handle
            .insert_source(self.ping_source, |_, _, state: &mut State| {
                state.request_draw()
            })
            .map_err(|e| platform(e.error))?;

        while !state.closed && !state.app.should_quit() {
            event_loop.dispatch(None, &mut state).map_err(platform)?;
        }
        if !state.closed {
            state.app.closed(ID);
        }
        Ok(())
    }
}

struct State {
    registry: RegistryState,
    output: OutputState,
    display_ptr: *mut std::ffi::c_void,
    layer: LayerSurface,
    qh: QueueHandle<State>,
    app: Box<dyn HostApp>,
    logical: (u32, u32),
    scale: i32,
    configured: bool,
    frame_pending: bool,
    animating: bool,
    closed: bool,
}

impl State {
    fn target(&self) -> Option<RawTarget> {
        let display = NonNull::new(self.display_ptr)?;
        let surface = NonNull::new(self.layer.wl_surface().id().as_ptr().cast())?;
        Some(RawTarget {
            display: RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display)),
            window: RawWindowHandle::Wayland(WaylandWindowHandle::new(surface)),
        })
    }

    fn reconfigure(&mut self) {
        if !self.configured || self.closed {
            return;
        }
        let Some(target) = self.target() else { return };
        let s = self.scale.max(1);
        self.layer.wl_surface().set_buffer_scale(s);
        let s = s as u32;
        self.app
            .configure(ID, target, (self.logical.0 * s, self.logical.1 * s));
        self.request_draw();
    }

    /// Draws now unless a frame callback is already pending (that callback will draw).
    fn request_draw(&mut self) {
        if !self.configured || self.closed {
            return;
        }
        if self.frame_pending {
            self.animating = true;
        } else {
            self.draw_frame();
        }
    }

    fn draw_frame(&mut self) {
        // Request the callback before drawing: wgpu's present commits the surface.
        let surface = self.layer.wl_surface();
        surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        self.frame_pending = true;
        self.animating = self.app.draw(ID);
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        factor: i32,
    ) {
        if factor != self.scale {
            self.scale = factor;
            self.reconfigure();
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
        if self.animating {
            self.draw_frame();
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        tracing::info!("compositor closed the wallpaper surface");
        self.app.closed(ID);
        self.closed = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let size = (configure.new_size.0.max(1), configure.new_size.1.max(1));
        if self.configured && size == self.logical {
            return;
        }
        self.logical = size;
        self.configured = true;
        self.reconfigure();
    }
}

delegate_registry!(State);

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

smithay_client_toolkit::delegate_dispatch2!(State);
