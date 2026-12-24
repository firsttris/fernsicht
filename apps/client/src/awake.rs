//! Keeps this computer's screen on while the session window is open. Who
//! watches, or plays with a gamepad, touches neither keyboard nor mouse
//! here, and the desktop would dim, lock and sleep.
//!
//! - Wayland: `zwp_idle_inhibit_manager_v1` for the window's surface; the
//!   compositor heeds it while the window is visible.
//! - X11: `XScreenSaverSuspend` (MIT-SCREEN-SAVER 1.1), as SDL does
//!   (`X11_SuspendScreenSaver`); it ends with the connection.

use std::ffi::c_int;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1 as Manager,
    zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1 as Inhibitor,
};
use winit::window::Window;
use x11_dl::xlib::{Bool, Display, Xlib};

/// Held as long as the screen shall stay on. Like the shortcut lock it
/// uses winit's connection to the display and must go before the window.
pub struct KeepAwake {
    _wayland: Option<WaylandInhibitor>,
    _x11: Option<X11Suspend>,
}

impl KeepAwake {
    /// For `window`; `None` if the desktop offers no way to do it.
    pub fn new(window: &Window) -> Option<Self> {
        let display = window.display_handle().ok()?.as_raw();
        let handle = window.window_handle().ok()?.as_raw();
        let held = match (display, handle) {
            (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(w)) => {
                WaylandInhibitor::new(d.display.as_ptr(), w.surface.as_ptr()).map(|i| Self {
                    _wayland: Some(i),
                    _x11: None,
                })
            }
            (RawDisplayHandle::Xlib(d), _) => {
                X11Suspend::new(d.display?.as_ptr().cast()).map(|s| Self {
                    _wayland: None,
                    _x11: Some(s),
                })
            }
            _ => return None,
        };
        held.map_err(|e| log::info!("this screen may go dark during the session: {e}"))
            .ok()
    }
}

struct State;

impl Dispatch<WlRegistry, wayland_client::globals::GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &wayland_client::globals::GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

wayland_client::delegate_noop!(State: ignore WlSurface);
wayland_client::delegate_noop!(State: Manager);
wayland_client::delegate_noop!(State: Inhibitor);

struct WaylandInhibitor {
    conn: Connection,
    manager: Manager,
    inhibitor: Inhibitor,
}

impl WaylandInhibitor {
    fn new(display: *mut std::ffi::c_void, surface: *mut std::ffi::c_void) -> Result<Self, String> {
        // SAFETY: winit's display and this window's surface, both alive
        // until the window goes, which it does after this value (the field
        // order of the client's `App`).
        let (conn, surface) = unsafe { crate::wayland::on_winits(display, surface) }?;
        let (globals, queue) = wayland_client::globals::registry_queue_init::<State>(&conn)
            .map_err(|e| format!("Wayland registry: {e}"))?;
        let qh = queue.handle();
        let manager: Manager = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| "the compositor has no idle-inhibit".to_string())?;
        let inhibitor = manager.create_inhibitor(&surface, &qh, ());
        conn.flush().map_err(|e| format!("Wayland: {e}"))?;
        Ok(Self {
            conn,
            manager,
            inhibitor,
        })
    }
}

impl Drop for WaylandInhibitor {
    fn drop(&mut self) {
        self.inhibitor.destroy();
        self.manager.destroy();
        let _ = self.conn.flush();
    }
}

struct X11Suspend {
    suspend: unsafe extern "C" fn(*mut Display, Bool),
    /// Xlib's function table is large.
    xlib: Box<Xlib>,
    display: *mut Display,
    /// Where `suspend` lives.
    _xss: libloading::Library,
}

impl X11Suspend {
    fn new(display: *mut Display) -> Result<Self, String> {
        type Query = unsafe extern "C" fn(*mut Display, *mut c_int, *mut c_int) -> c_int;
        let xlib = Xlib::open().map_err(|e| e.to_string())?;
        // SAFETY: loading libXss, which runs no code of note; the functions
        // have the types of X11/extensions/scrnsaver.h. (x11-dl looks for
        // libXss.so.2, which Linux does not have.) The calls go to winit's
        // live display on the thread that runs the event loop; the
        // out-pointers are locals.
        unsafe {
            let xss = libloading::Library::new("libXss.so.1").map_err(|e| e.to_string())?;
            let find = |name: &str| xss.get::<Query>(name.as_bytes()).map_err(|e| e.to_string());
            let extension = find("XScreenSaverQueryExtension")?;
            let version = find("XScreenSaverQueryVersion")?;
            let suspend = *xss
                .get::<unsafe extern "C" fn(*mut Display, Bool)>(b"XScreenSaverSuspend")
                .map_err(|e| e.to_string())?;
            let (mut a, mut b) = (0, 0);
            // Version 1.1 brought the call.
            if extension(display, &mut a, &mut b) == 0
                || version(display, &mut a, &mut b) == 0
                || (a, b) < (1, 1)
            {
                return Err("the X server has no MIT-SCREEN-SAVER 1.1".into());
            }
            suspend(display, x11_dl::xlib::True);
            (xlib.XResetScreenSaver)(display);
            (xlib.XFlush)(display);
            Ok(Self {
                suspend,
                xlib: Box::new(xlib),
                display,
                _xss: xss,
            })
        }
    }
}

impl Drop for X11Suspend {
    fn drop(&mut self) {
        // SAFETY: as in `new`; the display outlives this value.
        unsafe {
            (self.suspend)(self.display, x11_dl::xlib::False);
            (self.xlib.XFlush)(self.display);
        }
    }
}
