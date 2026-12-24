//! winit's Wayland connection, for the protocols it does not speak itself.

use std::ffi::c_void;

use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy};

/// winit's connection and the window's surface, to make requests on.
///
/// # Safety
/// `display` is winit's live `wl_display` and `surface` a live `wl_surface`
/// on it; both stay so while the returned values are used. (A foreign
/// backend does not close the connection.)
pub unsafe fn on_winits(
    display: *mut c_void,
    surface: *mut c_void,
) -> Result<(Connection, WlSurface), String> {
    // SAFETY: the caller's promise.
    let backend = unsafe { wayland_backend::client::Backend::from_foreign_display(display.cast()) };
    let conn = Connection::from_backend(backend);
    // SAFETY: the caller's promise.
    let id = unsafe {
        wayland_backend::client::ObjectId::from_ptr(WlSurface::interface(), surface.cast())
    }
    .map_err(|e| format!("window surface: {e:?}"))?;
    let surface = WlSurface::from_id(&conn, id).map_err(|e| format!("window surface: {e}"))?;
    Ok((conn, surface))
}
