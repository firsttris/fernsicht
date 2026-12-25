//! Files to and from the client: what it sends goes into the download
//! folder of the user at the desktop ([`fernsicht_files`]), if it may
//! control the desktop anyway. The control socket hands in files for it.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};

use crossbeam_channel::Sender;
use fernsicht_files::inbox::{Inbox, Into, refuse};
use fernsicht_files::outbox::Outbox;
use fernsicht_files::place::Folder;
use fernsicht_files::{Progress, State};
use fernsicht_proto::Packet;

use crate::link::Link;
use crate::session::Session;
use crate::shared::Shared;

/// The session's receiver, unless this host takes no files.
pub(crate) fn open(to: &Folder, link: &Link, session_id: u32) -> Option<Inbox> {
    if *to == Folder::Off {
        return None;
    }
    let tell = |p: Progress| note("from", &p);
    Inbox::start(session_id, Into::Folder(to.clone()), sender(link), tell)
        .map_err(|e| log::warn!("files: {e}"))
        .ok()
}

pub(crate) fn sender(link: &Link) -> impl Fn(&[u8]) + Clone + Send + 'static + use<> {
    let link = link.clone();
    // What does not go out is sent again like a lost packet.
    move |p: &[u8]| drop(link.send_background(p))
}

/// The log has what went across and what did not.
fn note(way: &str, p: &Progress) {
    match p.state {
        State::Moving => {}
        State::Done => log::info!("{:?} {way} the client: {} bytes", p.name, p.size),
        State::Failed(why) => log::warn!("{:?} {way} the client failed: {why:?}", p.name),
    }
}

/// Why the control socket takes no file.
pub(crate) const NOBODY: &str = "no device is connected";
pub(crate) const NOT_OPEN: &str = "the open file must come with the request";
pub(crate) const NOT_WHOLE: &str = "the file's whole path is needed";
/// Those before it have to go first ([`crate::control::send_path`] waits).
pub(crate) const LATER: &str = "too many files are waiting";

/// Files that may wait for their turn: each is held open.
const WAITING: usize = 64;

/// Where files for the connected device are handed in: the running
/// session's sender.
#[derive(Default)]
pub struct Outgoing(Mutex<Option<(u32, Way)>>);

/// A file on its way: where its owner opened it, and its name there.
pub(crate) struct Open {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) file: File,
}

/// The way to the connected device.
enum Way {
    Client(Outbox),
    /// A web session's thread that reads them.
    Browser(Sender<Open>),
}

impl Outgoing {
    /// Sends `file`, which its owner opened at `path`, after those before
    /// it; it arrives as `name`, or as it is called here.
    pub(crate) fn send(
        &self,
        path: PathBuf,
        name: Option<String>,
        file: Option<File>,
    ) -> Result<(), &'static str> {
        if !path.is_absolute() {
            return Err(NOT_WHOLE);
        }
        let file = file.ok_or(NOT_OPEN)?;
        let session = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (_, way) = session.as_ref().ok_or(NOBODY)?;
        let waiting = match way {
            Way::Client(outbox) => outbox.waiting(),
            Way::Browser(tx) => tx.len(),
        };
        if waiting >= WAITING {
            return Err(LATER);
        }
        let name = name.unwrap_or_else(|| last_name(&path));
        match way {
            Way::Client(outbox) => outbox.add_open(path, name, file),
            Way::Browser(tx) => (tx.send(Open { path, name, file })).map_err(|_| NOBODY)?,
        }
        Ok(())
    }

    /// The session's sender, until what is returned is dropped.
    pub(crate) fn connect(
        self: &Arc<Self>,
        link: &Link,
        session_id: u32,
        shared: &Arc<Shared>,
    ) -> Connected {
        let tell = |p: Progress| note("to", &p);
        let outbox = Outbox::start(session_id, sender(link), tell, beside_picture(shared))
            .map_err(|e| log::warn!("files: {e}"))
            .ok();
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) =
            outbox.map(|o| (session_id, Way::Client(o)));
        Connected(self.clone(), session_id)
    }

    /// The same for a browser, whose session reads the files itself.
    pub(crate) fn connect_web(self: &Arc<Self>, session_id: u32, to: Sender<Open>) -> Connected {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((session_id, Way::Browser(to)));
        Connected(self.clone(), session_id)
    }

    fn heard(&self, ack: fernsicht_proto::FileAck) {
        let session = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, Way::Client(outbox))) = session.as_ref() {
            outbox.heard(ack);
        }
    }
}

fn last_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// [`room`] of the running session.
pub(crate) fn beside_picture(shared: &Arc<Shared>) -> impl Fn() -> f64 + Send + 'static + use<> {
    let shared = shared.clone();
    move || {
        room(
            shared.delivery_kbps.load(Ordering::Relaxed),
            shared.target_kbps.load(Ordering::Relaxed),
        )
    }
}

/// Bytes per second a file may take beside a picture of `video_kbps` on a
/// path that delivers `delivery_kbps` (0: not measured, no limit): what is
/// left of the part of it that is safe to use. The picture comes with its
/// recovery shards, 30 % at most as a rule; a fifth of the path stays for the
/// file, however wrong the measurement is.
fn room(delivery_kbps: u32, video_kbps: u32) -> f64 {
    if delivery_kbps == 0 {
        return f64::INFINITY;
    }
    let path = f64::from(delivery_kbps);
    let left = path * fernsicht_net::rate::KNOWN_GOOD - f64::from(video_kbps) * 1.3;
    left.max(path * 0.2) * 125.0
}

/// A session files can be sent in.
pub(crate) struct Connected(Arc<Outgoing>, u32);

impl Drop for Connected {
    fn drop(&mut self) {
        // Not another session's that began meanwhile.
        let mut session = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        session.take_if(|(id, _)| *id == self.1);
    }
}

/// An authentic packet about files.
pub(crate) fn on_packet(s: &Session, packet: &Packet<'_>, recv_us: u64) {
    let ours = |id: u32| id == s.params.session_id;
    let picture = s.clipboard.as_ref();
    let about = match packet {
        Packet::FileOffer(o) => o.session_id,
        Packet::FileChunk(c, _) => c.session_id,
        Packet::FileCancel(c) => c.session_id,
        Packet::FileAck(a) => a.session_id,
        _ => return,
    };
    if ours(about) && picture.is_some_and(|c| c.on_picture(packet, recv_us)) {
        return;
    }
    match (packet, &s.files) {
        // No clipboard here to take it.
        (Packet::FileOffer(o), _) if o.picture && ours(about) => refuse(o, sender(&s.link)),
        (Packet::FileAck(a), _) if ours(a.session_id) => {
            if let Some(Connected(outgoing, _)) = &s.outgoing {
                outgoing.heard(*a);
            }
        }
        (Packet::FileOffer(o), None) if ours(o.session_id) => refuse(o, sender(&s.link)),
        (Packet::FileOffer(o), Some(inbox)) if ours(o.session_id) => inbox.offered(o),
        (Packet::FileChunk(c, data), Some(inbox)) if ours(c.session_id) => {
            inbox.piece(*c, data, recv_us);
        }
        (Packet::FileCancel(c), Some(inbox)) if ours(c.session_id) => inbox.cancelled(c),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_gets_what_the_picture_leaves() {
        assert_eq!(room(0, 20_000), f64::INFINITY);
        // 100 Mbit/s: 85 less 26 for the picture.
        assert_eq!(room(100_000, 20_000).round(), 59_000.0 * 125.0);
        assert_eq!(room(20_000, 20_000), 4_000.0 * 125.0, "always some");
    }
}
