//! Files dropped on the window on Wayland, where winit has no drag and
//! drop: a `wl_data_device` of our own on winit's connection. A compositor
//! tells it about drags over any surface of this client.

use std::fs::File;
use std::io::Read;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{RecvTimeoutError, Sender, bounded};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, event_created_child};
use winit::window::Window;

/// What file managers offer files as.
const URI_LIST: &str = "text/uri-list";

/// How often the thread looks for events. It never reads the socket
/// itself: winit does, whenever there is something, and libwayland puts
/// what is ours into our queue. A second reader would make winit's wait
/// for it (`wl_display_read_events`), with every mouse move.
const LOOK_EVERY: Duration = Duration::from_millis(50);

/// The longest the other application may take to hand over its list, and
/// the longest list.
const LIST_WITHIN: Duration = Duration::from_secs(2);
const LONGEST_LIST: usize = 1 << 20;

/// Watches for files until it is dropped.
pub struct Drops {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drops {
    /// For `window`, if it is on Wayland. To be dropped before it.
    pub fn new(window: &Window, dropped: impl Fn(PathBuf) + Send + 'static) -> Option<Self> {
        let display = window.display_handle().ok()?.as_raw();
        let handle = window.window_handle().ok()?.as_raw();
        let (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(w)) = (display, handle) else {
            return None;
        };
        // SAFETY: winit's display and this window's surface, both alive
        // until the window goes; the thread has ended before that (the
        // field order of the client's `App`, and `Drop` below).
        let conn = unsafe { crate::wayland::on_winits(d.display.as_ptr(), w.surface.as_ptr()) };
        conn.and_then(|(conn, _)| Self::on(&conn, dropped))
            .map_err(|e| log::info!("no files by drag and drop: {e}"))
            .ok()
    }

    /// On a connection whose socket somebody else reads.
    fn on(conn: &Connection, dropped: impl Fn(PathBuf) + Send + 'static) -> Result<Self, String> {
        let (globals, mut queue) =
            registry_queue_init::<State>(conn).map_err(|e| format!("Wayland registry: {e}"))?;
        let qh = queue.handle();
        // Version 3 has the actions; the source learns that it is a copy.
        let manager: WlDataDeviceManager = globals
            .bind(&qh, 3..=3, ())
            .map_err(|e| format!("data device: {e}"))?;
        let seat: WlSeat = globals
            .bind(&qh, 1..=1, ())
            .map_err(|e| format!("no seat: {e}"))?;
        let device = manager.get_data_device(&seat, &qh, ());
        conn.flush().map_err(|e| format!("Wayland: {e}"))?;
        let (stop, stopped) = bounded(0);
        let thread = std::thread::Builder::new()
            .name("drops".into())
            .spawn(move || {
                let mut state = State::default();
                while stopped.recv_timeout(LOOK_EVERY) == Err(RecvTimeoutError::Timeout) {
                    if look(&mut queue, &mut state, &dropped).is_err() {
                        return;
                    }
                }
                device.release();
                let _ = queue.flush();
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Drops {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Handles what came, and fetches the files of a drop.
fn look(
    queue: &mut EventQueue<State>,
    state: &mut State,
    dropped: &dyn Fn(PathBuf),
) -> Result<(), String> {
    queue.dispatch_pending(state).map_err(|e| e.to_string())?;
    if let Some(offer) = state.dropped.take() {
        let list = fetch(queue, &offer)
            .inspect_err(|e| log::warn!("dropped files: {e}"))
            .unwrap_or_default();
        // Without an agreed action this is a protocol error, which would
        // end winit's connection.
        if state.copies {
            offer.finish();
        }
        offer.destroy();
        fernsicht_files::outbox::dropped_paths(&list)
            .into_iter()
            .for_each(dropped);
    }
    queue.flush().map_err(|e| e.to_string())
}

/// The list of what was dropped, from the application it comes from.
fn fetch(queue: &EventQueue<State>, offer: &WlDataOffer) -> std::io::Result<String> {
    let (read, write) = pipe()?;
    offer.receive(URI_LIST.into(), write.as_fd());
    queue.flush().map_err(std::io::Error::other)?;
    // Ours: the list ends when the other side closes its own.
    drop(write);
    read_within(read, LIST_WITHIN)
}

fn pipe() -> std::io::Result<(File, OwnedFd)> {
    let (read, write) = std::io::pipe()?;
    let (read, write): (OwnedFd, OwnedFd) = (read.into(), write.into());
    Ok((read.into(), write))
}

fn read_within(mut from: File, within: Duration) -> std::io::Result<String> {
    let until = Instant::now() + within;
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let mut fd = libc::pollfd {
            fd: from.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        if unsafe { libc::poll(&mut fd, 1, left.as_millis() as libc::c_int) } <= 0 {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        match from.read(&mut buf)? {
            0 => return String::from_utf8(out).map_err(std::io::Error::other),
            n if out.len() + n > LONGEST_LIST => {
                return Err(std::io::ErrorKind::FileTooLarge.into());
            }
            n => out.extend_from_slice(&buf[..n]),
        }
    }
}

#[derive(Default)]
struct State {
    /// The last offer announced, and whether it has files.
    announced: Option<(WlDataOffer, bool)>,
    /// The one dragged over the window, if it has files.
    over: Option<WlDataOffer>,
    /// The compositor agreed that dropping it is a copy.
    copies: bool,
    /// The one dropped.
    dropped: Option<WlDataOffer>,
}

impl State {
    /// Takes the announced offer `id` out: files or not.
    fn take(&mut self, id: &WlDataOffer) -> bool {
        self.announced
            .take_if(|(o, _)| o == id)
            .is_some_and(|(_, files)| files)
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                state.announced = Some((id, false));
                state.copies = false;
            }
            wl_data_device::Event::Enter {
                serial,
                id: Some(offer),
                ..
            } => {
                if state.take(&offer) {
                    offer.accept(serial, Some(URI_LIST.into()));
                    offer.set_actions(DndAction::Copy, DndAction::Copy);
                    state.over = Some(offer);
                } else {
                    offer.accept(serial, None);
                    offer.destroy();
                }
            }
            wl_data_device::Event::Leave => {
                if let Some(offer) = state.over.take() {
                    offer.destroy();
                }
            }
            wl_data_device::Event::Drop => state.dropped = state.over.take(),
            // The clipboard: `fernsicht-clipboard` has it.
            wl_data_device::Event::Selection { id: Some(offer) } => {
                state.take(&offer);
                offer.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(
        state: &mut Self,
        offer: &WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_offer::Event::Offer { mime_type } if mime_type == URI_LIST => {
                if let Some((_, files)) = state.announced.as_mut().filter(|(o, _)| o == offer) {
                    *files = true;
                }
            }
            wl_data_offer::Event::Action { dnd_action } if state.over.as_ref() == Some(offer) => {
                state.copies = dnd_action == WEnum::Value(DndAction::Copy);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

wayland_client::delegate_noop!(State: ignore WlSeat);
wayland_client::delegate_noop!(State: ignore WlDataDeviceManager);

#[cfg(test)]
mod tests;
