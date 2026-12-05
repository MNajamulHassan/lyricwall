//! Desktop hosts: put a surface behind the desktop and drive its event loop.

use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

#[cfg(target_os = "linux")]
pub mod wayland;
#[cfg(target_os = "linux")]
pub mod x11;
#[cfg(target_os = "linux")]
pub use smithay_client_toolkit::shell::wlr_layer::Layer;

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("desktop host: {0}")]
    Platform(String),
}

/// One surface per monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SurfaceId(pub u32);

/// Raw handles for creating a wgpu surface. Valid until [`HostApp::closed`] for that id.
#[derive(Debug, Clone, Copy)]
pub struct RawTarget {
    pub display: RawDisplayHandle,
    pub window: RawWindowHandle,
}

/// Implemented by whatever draws into the host's surfaces. All calls happen on the
/// thread running [`DesktopHost::run`].
pub trait HostApp {
    /// A surface appeared or changed size/scale. `size_px` is in physical pixels.
    fn configure(&mut self, id: SurfaceId, target: RawTarget, size_px: (u32, u32));
    /// The surface is going away; drop anything created from its `RawTarget` now.
    fn closed(&mut self, id: SurfaceId);
    /// Draw and present one frame. Return true to be asked again on the next display
    /// frame (only while animating); false lets the loop sleep until woken.
    fn draw(&mut self, id: SurfaceId) -> bool;
    /// The pointer moved over the surface (`pos` in 0..=1 surface coordinates) or left
    /// it (`None`). Return true to get a redraw (e.g. for parallax).
    fn pointer(&mut self, _id: SurfaceId, _pos: Option<(f32, f32)>) -> bool {
        false
    }
    /// Return true to leave [`DesktopHost::run`].
    fn should_quit(&self) -> bool {
        false
    }
}

/// Wakes a host's event loop from another thread so it redraws.
#[derive(Clone)]
pub struct Waker(std::sync::Arc<dyn Fn() + Send + Sync>);

impl Waker {
    pub fn wake(&self) {
        (self.0)();
    }
}

pub trait DesktopHost {
    fn waker(&self) -> Waker;
    /// Runs the platform event loop on the calling thread until `app.should_quit()`
    /// or the compositor/window system goes away.
    fn run(self, app: Box<dyn HostApp>) -> Result<(), HostError>;
}
