//! A drag against a compositor of a few lines.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;

use wayland_server::protocol::wl_compositor::{self, WlCompositor};
use wayland_server::protocol::wl_data_device::{self, WlDataDevice};
use wayland_server::protocol::wl_data_device_manager::{self, WlDataDeviceManager};
use wayland_server::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_server::protocol::wl_seat::{self, WlSeat};
use wayland_server::protocol::wl_surface::{self, WlSurface};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::*;

/// The compositor: drags `mimes` over the client's surface as soon as
/// there are a data device and a surface, and drops once they are taken.
#[derive(Default)]
struct Server {
    mimes: Vec<&'static str>,
    list: &'static str,
    surface: Option<WlSurface>,
    device: Option<WlDataDevice>,
    dragging: bool,
    accepted: Vec<Option<String>>,
    finished: bool,
    destroyed: bool,
}

impl Server {
    fn drag(&mut self, dh: &DisplayHandle) {
        let (Some(device), Some(surface), false) = (&self.device, &self.surface, self.dragging)
        else {
            return;
        };
        self.dragging = true;
        let client = device.client().unwrap();
        let offer = client
            .create_resource::<WlDataOffer, _, Self>(dh, device.version(), ())
            .unwrap();
        device.data_offer(&offer);
        for mime in &self.mimes {
            offer.offer((*mime).into());
        }
        device.enter(7, surface, 1.0, 1.0, Some(&offer));
    }
}

macro_rules! global {
    ($($t:ty),*) => {$(
        impl GlobalDispatch<$t, ()> for Server {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                new: New<$t>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                init.init(new, ());
            }
        }
    )*};
}
global!(WlSeat, WlCompositor, WlDataDeviceManager);

macro_rules! requests {
    ($t:ty, $r:ty, |$state:ident, $resource:ident, $dh:ident, $init:ident| $($arm:tt)*) => {
        impl Dispatch<$t, ()> for Server {
            fn request(
                $state: &mut Self,
                _: &Client,
                $resource: &$t,
                request: $r,
                _: &(),
                $dh: &DisplayHandle,
                $init: &mut DataInit<'_, Self>,
            ) {
                #[allow(clippy::single_match)]
                match request { $($arm)* _ => {} }
            }
        }
    };
}
requests!(WlSeat, wl_seat::Request, |_s, _r, _dh, _i|);
requests!(WlSurface, wl_surface::Request, |_s, _r, _dh, _i|);
requests!(WlDataDevice, wl_data_device::Request, |_s, _r, _dh, _i|);
requests!(WlCompositor, wl_compositor::Request, |s, _r, dh, init|
    wl_compositor::Request::CreateSurface { id } => {
        s.surface = Some(init.init(id, ()));
        s.drag(dh);
    }
);
requests!(WlDataDeviceManager, wl_data_device_manager::Request, |s, _r, dh, init|
    wl_data_device_manager::Request::GetDataDevice { id, .. } => {
        s.device = Some(init.init(id, ()));
        s.drag(dh);
    }
);
requests!(WlDataOffer, wl_data_offer::Request, |s, r, _dh, _i|
    wl_data_offer::Request::Accept { mime_type, .. } => {
        s.accepted.push(mime_type);
    }
    wl_data_offer::Request::SetActions { .. } => {
        r.action(wl_data_device_manager::DndAction::Copy);
        s.device.as_ref().unwrap().drop();
    }
    wl_data_offer::Request::Receive { fd, .. } => {
        File::from(fd).write_all(s.list.as_bytes()).unwrap();
    }
    wl_data_offer::Request::Finish => s.finished = true,
    wl_data_offer::Request::Destroy => s.destroyed = true,
);

/// Runs a drag of `mimes` until the offer is given back: the paths
/// dropped, and the compositor's state.
fn drag(mimes: Vec<&'static str>, list: &'static str) -> (Vec<PathBuf>, Server) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let server = std::thread::spawn(move || {
        let mut display = Display::<Server>::new().unwrap();
        let mut dh = display.handle();
        dh.create_global::<Server, WlSeat, _>(1, ());
        dh.create_global::<Server, WlCompositor, _>(4, ());
        dh.create_global::<Server, WlDataDeviceManager, _>(3, ());
        dh.insert_client(theirs, Arc::new(())).unwrap();
        let mut state = Server {
            mimes,
            list,
            ..Server::default()
        };
        let until = Instant::now() + Duration::from_secs(20);
        while !state.destroyed {
            assert!(Instant::now() < until, "the offer was not given back");
            display.dispatch_clients(&mut state).unwrap();
            display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        (state, display)
    });
    let conn = Connection::from_socket(ours).unwrap();
    let (globals, queue) = registry_queue_init::<Window>(&conn).unwrap();
    let compositor: wayland_client::protocol::wl_compositor::WlCompositor =
        globals.bind(&queue.handle(), 1..=1, ()).unwrap();
    let _surface = compositor.create_surface(&queue.handle(), ());

    let (tx, rx) = channel();
    let drops = Drops::on(&conn, move |p| tx.send(p).unwrap()).unwrap();
    // Reads the socket, as winit does.
    let stop = Arc::new(AtomicBool::new(false));
    let (reader, stopped) = (conn.clone(), stop.clone());
    let reader = std::thread::spawn(move || {
        while !stopped.load(Ordering::Relaxed) {
            if let Some(guard) = reader.prepare_read() {
                let _ = guard.read();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    let (state, _display) = server.join().unwrap();
    stop.store(true, Ordering::Relaxed);
    reader.join().unwrap();
    drop(drops);
    (rx.iter().collect(), state)
}

/// The client's side with the surface.
struct Window;

impl wayland_client::Dispatch<wl_registry::WlRegistry, GlobalListContents> for Window {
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
wayland_client::delegate_noop!(Window: ignore wayland_client::protocol::wl_compositor::WlCompositor);
wayland_client::delegate_noop!(Window: ignore wayland_client::protocol::wl_surface::WlSurface);

#[test]
fn files_dragged_onto_the_window_are_taken() {
    let (paths, server) = drag(
        vec!["text/plain", URI_LIST],
        "file:///home/a/x%20y.txt\r\nfile:///tmp/z\r\n",
    );
    assert_eq!(
        paths,
        [PathBuf::from("/home/a/x y.txt"), PathBuf::from("/tmp/z")]
    );
    assert_eq!(server.accepted, [Some(URI_LIST.to_owned())]);
    assert!(server.finished, "the source learns that it is done");
}

#[test]
fn anything_but_files_is_turned_down() {
    let (paths, server) = drag(vec!["text/plain"], "");
    assert!(paths.is_empty());
    assert_eq!(server.accepted, [None]);
    assert!(!server.finished);
}
