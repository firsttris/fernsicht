//! Input to the host: events from the window, queued and sent sealed,
//! key chords and the pointer's place in the stream.

use std::collections::BTreeMap;
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use fernsicht_input::{InputEvent, InputQueue, Rumble, RumbleOut};
use fernsicht_proto::{InputHeader, MAX_DATAGRAM, MAX_PADS, PadAxis, PadModel};
use fernsicht_secure::session::Transport;

use crate::network::send_packet;

/// The window's side of input: events go in here and out to the host at
/// once from the pushing thread; the network thread resends what the host
/// did not acknowledge.
#[derive(Debug, Default)]
pub struct InputHandle {
    pub(crate) queue: Mutex<InputQueue>,
    /// The streamed screen's size, once the host said it.
    stream: Mutex<Option<(u32, u32)>>,
    /// Where events go while a session runs.
    link: Mutex<Option<InputLink>>,
    /// What the pads here are: said once by each, told to every session.
    models: Mutex<[Option<PadModel>; MAX_PADS as usize]>,
    /// Where the host's rumble goes: the window's gamepads.
    rumble: Mutex<Option<RumbleTo>>,
}

/// [`RumbleOut`] with a `Debug` for [`InputHandle`]'s.
struct RumbleTo(RumbleOut);

impl std::fmt::Debug for RumbleTo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RumbleTo")
    }
}

/// The session's way to the host, for sending input from any thread
/// (the socket and the transport take `&self`; seal's counter is atomic).
#[derive(Clone)]
pub(crate) struct InputLink {
    pub(crate) socket: Arc<UdpSocket>,
    pub(crate) session_id: u32,
    pub(crate) crypto: Option<Arc<Transport>>,
}

impl std::fmt::Debug for InputLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputLink")
            .field("session_id", &self.session_id)
            .field("sealed", &self.crypto.is_some())
            .finish()
    }
}

impl InputLink {
    /// Sends an encoded input packet (sealed in a secure session).
    fn send(&self, packet: &[u8]) {
        send_packet(
            &self.socket,
            self.crypto.as_deref().map(|t| (t, self.session_id)),
            packet,
        );
    }
}

impl InputHandle {
    /// Rumble from the host goes to `out` (the window's gamepads).
    pub fn set_rumble(&self, out: RumbleOut) {
        if let Ok(mut r) = self.rumble.lock() {
            *r = Some(RumbleTo(out));
        }
    }

    /// The host's game rumbles pad `r.pad`.
    pub(crate) fn rumble(&self, r: Rumble) {
        if let Ok(slot) = self.rumble.lock()
            && let Some(RumbleTo(out)) = slot.as_ref()
        {
            out(r);
        }
    }

    /// Queues `event` and sends it right away: the network thread wakes
    /// only every few milliseconds. Without a session it is dropped: typed
    /// into a host that is away, a password would land in whatever has the
    /// focus there later.
    pub fn push(&self, event: InputEvent) {
        if let InputEvent::PadModel { pad, model } = event
            && let Ok(mut models) = self.models.lock()
            && let Some(m) = models.get_mut(usize::from(pad))
        {
            *m = Some(model);
        }
        let Some(link) = self.link.lock().ok().and_then(|l| l.clone()) else {
            return;
        };
        let mut out = [0u8; MAX_DATAGRAM];
        let n = self.queue.lock().ok().and_then(|mut q| {
            q.push(event);
            q.due(Instant::now())
                .map(|events| InputHeader::encode(link.session_id, events, &mut out))
        });
        // Sent after the queue is let go.
        if let Some(n) = n {
            link.send(&out[..n]);
        }
    }

    /// A session begins (`Some`): its host learns what the pads are first.
    /// Or it ends, and nothing goes out from here any more.
    pub(crate) fn connect(&self, link: Option<InputLink>) {
        if link.is_some()
            && let (Ok(models), Ok(mut q)) = (self.models.lock(), self.queue.lock())
        {
            (0..).zip(models.iter()).for_each(|(pad, model)| {
                if let &Some(model) = model {
                    q.push(InputEvent::PadModel { pad, model });
                }
            });
        }
        if let Ok(mut l) = self.link.lock() {
            *l = link;
        }
    }

    /// The session was lost: nothing goes out until the next one, and
    /// nothing from before it goes there. The host let go of everything.
    pub(crate) fn lost(&self) {
        self.connect(None);
        if let Ok(mut q) = self.queue.lock() {
            *q = InputQueue::default();
        }
    }

    /// Lets go of every key and button held (window lost focus or closes).
    pub fn release_all(&self) {
        if let Ok(mut q) = self.queue.lock() {
            q.release_all();
        }
    }

    /// The pointer at `pos` in a window of `window` pixels, if it is on
    /// the picture.
    pub fn pointer_at(&self, pos: (f64, f64), window: (u32, u32)) -> Option<InputEvent> {
        let stream = (*self.stream.lock().ok()?)?;
        let (x, y) = window_to_stream(pos, window, stream)?;
        Some(InputEvent::MouseAbs { x, y })
    }

    /// The streamed screen's size, once the host said it.
    pub fn stream_size(&self) -> Option<(u32, u32)> {
        *self.stream.lock().ok()?
    }

    pub(crate) fn set_stream(&self, size: (u32, u32)) {
        if let Ok(mut s) = self.stream.lock() {
            *s = Some(size);
        }
    }
}

/// Gamepad events for the host while `focused` says the window has the
/// focus, dropped otherwise: pads follow the focus like keyboard and
/// mouse (losing it releases everything; a pad must not play on the host
/// while the user does something else here). What a pad is goes on either
/// way: it is said once, usually before the window has the focus. A stick
/// held since before the focus came is where it is with the next event.
pub fn pad_events_while_focused(
    input: Arc<InputHandle>,
    focused: Arc<AtomicBool>,
) -> impl FnMut(InputEvent) + Send + 'static {
    let mut away: BTreeMap<(u8, PadAxis), i32> = BTreeMap::new();
    move |e| {
        if focused.load(Ordering::Acquire) {
            while let Some(((pad, axis), value)) = away.pop_first() {
                input.push(InputEvent::PadAxis { pad, axis, value });
            }
            input.push(e);
            return;
        }
        match e {
            InputEvent::PadModel { .. } => input.push(e),
            InputEvent::PadAxis { pad, axis, value } => {
                away.insert((pad, axis), value);
            }
            _ => {}
        }
    }
}

/// Window pixels per pixel of the host's screen, as the picture is shown:
/// the stream (`stream`, scaled from the host's `screen`) letterboxed into
/// `window`.
pub fn picture_scale(window: (u32, u32), stream: (u32, u32), screen: (u32, u32)) -> f64 {
    if stream.0 == 0 || stream.1 == 0 || screen.0 == 0 {
        return 1.0;
    }
    let fit =
        (f64::from(window.0) / f64::from(stream.0)).min(f64::from(window.1) / f64::from(stream.1));
    fit * f64::from(stream.0) / f64::from(screen.0)
}

/// Where a window position falls on the stream (shown letterboxed in the
/// window), as 0..=65535 each way; `None` on the black bars.
pub fn window_to_stream(
    pos: (f64, f64),
    window: (u32, u32),
    stream: (u32, u32),
) -> Option<(u16, u16)> {
    let [sx, sy] = fernsicht_render::letterbox_size(stream, window);
    let (ww, wh) = (f64::from(window.0.max(1)), f64::from(window.1.max(1)));
    // The picture's size and top-left corner in window pixels.
    let (pw, ph) = (ww * f64::from(sx), wh * f64::from(sy));
    let (left, top) = ((ww - pw) / 2.0, (wh - ph) / 2.0);
    let (u, v) = ((pos.0 - left) / pw, (pos.1 - top) / ph);
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return None;
    }
    let q = |t: f64| (t * f64::from(u16::MAX)).round() as u16;
    Some((q(u), q(v)))
}

/// Most keys in one combination sent from a menu.
pub const MAX_CHORD: usize = 6;

/// A key combination as events: pressed in order, released in reverse
/// (Ctrl, Alt, Del → Del, Alt, Ctrl up).
pub fn chord_events(codes: &[u16]) -> Vec<InputEvent> {
    let press = codes.iter().map(|&code| InputEvent::Key {
        code,
        pressed: true,
    });
    let release = codes.iter().rev().map(|&code| InputEvent::Key {
        code,
        pressed: false,
    });
    press.chain(release).collect()
}

/// The app's "keys 29,56,111" command (Linux key codes, at most
/// [`MAX_CHORD`], no repeats).
pub fn parse_keys_command(line: &str) -> Option<Vec<u16>> {
    let list = line.strip_prefix("keys ")?;
    let codes: Vec<u16> = list
        .split(',')
        .map(|c| c.trim().parse().ok())
        .collect::<Option<_>>()?;
    let valid = !codes.is_empty()
        && codes.len() <= MAX_CHORD
        && codes.iter().all(|&code| {
            InputEvent::Key {
                code,
                pressed: true,
            }
            .validate()
            .is_ok()
        })
        && codes
            .iter()
            .enumerate()
            .all(|(i, c)| !codes[..i].contains(c));
    valid.then_some(codes)
}
