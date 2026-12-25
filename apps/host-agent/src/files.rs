//! Files to and from the client: what it sends goes into the download
//! folder of the user at the desktop ([`fernsicht_files`]), if it may
//! control the desktop anyway. The control socket hands in files for it.

use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use fernsicht_files::inbox::{Inbox, refuse};
use fernsicht_files::outbox::Outbox;
use fernsicht_files::place::Folder;
use fernsicht_files::{Progress, State};
use fernsicht_proto::Packet;

use crate::link::Link;
use crate::session::Session;

/// The session's receiver, unless this host takes no files.
pub(crate) fn open(to: &Folder, link: &Link, session_id: u32) -> Option<Inbox> {
    if *to == Folder::Off {
        return None;
    }
    let tell = |p: Progress| note("from", &p);
    Inbox::start(session_id, to.clone(), sender(link), tell)
        .map_err(|e| log::warn!("files: {e}"))
        .ok()
}

fn sender(link: &Link) -> impl Fn(&[u8]) + Send + 'static {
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
pub(crate) const NOBODY: &str = "no device is connected that takes files (a browser takes none)";
pub(crate) const NOT_OPEN: &str = "the open file must come with the request";
pub(crate) const NOT_WHOLE: &str = "the file's whole path is needed";

/// Where files for the connected device are handed in: the running
/// session's sender.
#[derive(Default)]
pub struct Outgoing(Mutex<Option<(u32, Outbox)>>);

impl Outgoing {
    /// Sends `file`, which its owner opened at `path`, after those before
    /// it.
    pub(crate) fn send(&self, path: PathBuf, file: Option<File>) -> Result<(), &'static str> {
        if !path.is_absolute() {
            return Err(NOT_WHOLE);
        }
        let file = file.ok_or(NOT_OPEN)?;
        let session = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (_, outbox) = session.as_ref().ok_or(NOBODY)?;
        outbox.add(path, Some(file));
        Ok(())
    }

    /// The session's sender, until what is returned is dropped.
    pub(crate) fn connect(self: &Arc<Self>, link: &Link, session_id: u32) -> Connected {
        let tell = |p: Progress| note("to", &p);
        let outbox = Outbox::start(session_id, sender(link), tell)
            .map_err(|e| log::warn!("files: {e}"))
            .ok();
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = outbox.map(|o| (session_id, o));
        Connected(self.clone(), session_id)
    }

    fn heard(&self, ack: fernsicht_proto::FileAck) {
        let session = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, outbox)) = session.as_ref() {
            outbox.heard(ack);
        }
    }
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
    match (packet, &s.files) {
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
