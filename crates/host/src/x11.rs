//! X11 host: a full-screen window marked as the desktop, so window managers keep it
//! below everything else.

use crate::{DesktopHost, HostApp, HostError, RawTarget, SurfaceId, Waker};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle, XcbDisplayHandle, XcbWindowHandle};
use std::num::NonZeroU32;
use std::ptr::NonNull;
use std::sync::Arc;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, PropMode,
    WindowClass,
};
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::xcb_ffi::XCBConnection;

// shortcut: one window over the whole root, so it spans all monitors; per-monitor
// windows via RandR come with multi-monitor support (phase 6).
const ID: SurfaceId = SurfaceId(0);

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_STATE,
        _NET_WM_STATE_BELOW,
        _NET_WM_STATE_STICKY,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_NAME,
        UTF8_STRING,
        LYRICWALL_WAKE,
    }
}

pub struct X11Host {
    conn: Arc<XCBConnection>,
    screen: usize,
    window: u32,
    atoms: Atoms,
    size: (u32, u32),
}

fn platform(e: impl std::fmt::Display) -> HostError {
    HostError::Platform(e.to_string())
}

impl X11Host {
    /// Connects to `$DISPLAY` and creates (but doesn't map) the desktop window.
    pub fn connect() -> Result<Self, HostError> {
        let (conn, screen) = XCBConnection::connect(None).map_err(platform)?;
        let atoms = Atoms::new(&conn)
            .map_err(platform)?
            .reply()
            .map_err(platform)?;
        let root = &conn.setup().roots[screen];
        let (root_win, visual, black) = (root.root, root.root_visual, root.black_pixel);
        let size = (
            u32::from(root.width_in_pixels),
            u32::from(root.height_in_pixels),
        );
        let window = conn.generate_id().map_err(platform)?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            root_win,
            0,
            0,
            size.0 as u16,
            size.1 as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &CreateWindowAux::new().background_pixel(black).event_mask(
                EventMask::EXPOSURE
                    | EventMask::STRUCTURE_NOTIFY
                    | EventMask::POINTER_MOTION
                    | EventMask::ENTER_WINDOW
                    | EventMask::LEAVE_WINDOW,
            ),
        )
        .map_err(platform)?;
        conn.change_property32(
            PropMode::REPLACE,
            window,
            atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[atoms._NET_WM_WINDOW_TYPE_DESKTOP],
        )
        .map_err(platform)?;
        conn.change_property32(
            PropMode::REPLACE,
            window,
            atoms._NET_WM_STATE,
            AtomEnum::ATOM,
            &[
                atoms._NET_WM_STATE_BELOW,
                atoms._NET_WM_STATE_STICKY,
                atoms._NET_WM_STATE_SKIP_TASKBAR,
                atoms._NET_WM_STATE_SKIP_PAGER,
            ],
        )
        .map_err(platform)?;
        conn.change_property8(
            PropMode::REPLACE,
            window,
            atoms._NET_WM_NAME,
            atoms.UTF8_STRING,
            b"lyricwall",
        )
        .map_err(platform)?;
        conn.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            b"lyricwall",
        )
        .map_err(platform)?;
        conn.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"lyricwall\0lyricwall\0",
        )
        .map_err(platform)?;
        Ok(Self {
            conn: Arc::new(conn),
            screen,
            window,
            atoms,
            size,
        })
    }

    fn norm(&self, x: i16, y: i16) -> (f32, f32) {
        (
            f32::from(x) / self.size.0.max(1) as f32,
            f32::from(y) / self.size.1.max(1) as f32,
        )
    }

    fn target(&self) -> Option<RawTarget> {
        let display = NonNull::new(self.conn.get_raw_xcb_connection());
        Some(RawTarget {
            display: RawDisplayHandle::Xcb(XcbDisplayHandle::new(display, self.screen as i32)),
            window: RawWindowHandle::Xcb(XcbWindowHandle::new(NonZeroU32::new(self.window)?)),
        })
    }
}

impl DesktopHost for X11Host {
    fn waker(&self) -> Waker {
        let (conn, window, atom) = (self.conn.clone(), self.window, self.atoms.LYRICWALL_WAKE);
        Waker(Arc::new(move || {
            // A client message to our own window wakes `wait_for_event` on the host thread.
            let event = ClientMessageEvent::new(32, window, atom, [0u32; 5]);
            let sent = conn.send_event(false, window, EventMask::NO_EVENT, event);
            if sent.is_err() || conn.flush().is_err() {
                tracing::debug!("X11 wake failed");
            }
        }))
    }

    fn run(mut self, mut app: Box<dyn HostApp>) -> Result<(), HostError> {
        self.conn.map_window(self.window).map_err(platform)?;
        self.conn.flush().map_err(platform)?;
        let target = self
            .target()
            .ok_or_else(|| platform("invalid X11 window"))?;
        app.configure(ID, target, self.size);
        let mut animating = app.draw(ID);

        while !app.should_quit() {
            // While animating, FIFO presentation paces us to the refresh rate; otherwise
            // sleep until the server or the engine (via the waker) has something for us.
            let mut redraw = animating;
            let first = if animating {
                self.conn.poll_for_event().map_err(platform)?
            } else {
                Some(self.conn.wait_for_event().map_err(platform)?)
            };
            let mut next = first;
            while let Some(event) = next {
                match event {
                    Event::Expose(e) if e.count == 0 => redraw = true,
                    Event::ConfigureNotify(e) if e.window == self.window => {
                        let size = (u32::from(e.width), u32::from(e.height));
                        if size != self.size {
                            self.size = size;
                            app.configure(ID, target, size);
                            redraw = true;
                        }
                    }
                    Event::ClientMessage(e) if e.type_ == self.atoms.LYRICWALL_WAKE => {
                        redraw = true
                    }
                    Event::MotionNotify(e) => {
                        redraw |= app.pointer(ID, Some(self.norm(e.event_x, e.event_y)));
                    }
                    Event::EnterNotify(e) => {
                        redraw |= app.pointer(ID, Some(self.norm(e.event_x, e.event_y)));
                    }
                    Event::LeaveNotify(_) => redraw |= app.pointer(ID, None),
                    Event::DestroyNotify(e) if e.window == self.window => {
                        app.closed(ID);
                        return Ok(());
                    }
                    _ => {}
                }
                next = self.conn.poll_for_event().map_err(platform)?;
            }
            if redraw {
                animating = app.draw(ID);
            }
        }
        app.closed(ID);
        Ok(())
    }
}
