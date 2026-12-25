//! Pictures of the clipboard between client and host: files that are kept
//! in memory and go to the clipboard instead of a folder. They have a
//! sender and a receiver of their own, so that one does not wait behind a
//! large file, and only the newest is worth sending.

use std::fs::File;
use std::io::Write;
use std::os::fd::FromRawFd;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, unbounded};
use fernsicht_proto::Packet;

use crate::Progress;
use crate::inbox::{Inbox, Into};
use crate::outbox::Outbox;

/// The largest picture that goes across (PNG): a 4K screenshot of a
/// photograph has about 15 MiB.
pub const MAX_PICTURE: usize = 32 * 1024 * 1024;

/// Transfers from this number on are pictures: their pieces and answers
/// carry only the number.
pub const FIRST_ID: u32 = 1 << 31;

/// A desktop that takes the clipboard over (Klipper) offers a picture just
/// set again, perhaps as other bytes: within this time it is not news.
const ECHO: Duration = Duration::from_secs(2);

/// One session's clipboard pictures, both ways.
pub struct Pictures {
    outbox: Outbox,
    inbox: Inbox,
    arrived: Receiver<Vec<u8>>,
    /// The one last exchanged, and when one last arrived.
    last: Option<Vec<u8>>,
    set_at: Option<Instant>,
}

impl Pictures {
    /// `send` sends a packet to the other side, `most` says how many bytes
    /// per second it may be.
    pub fn start(
        session_id: u32,
        send: impl Fn(&[u8]) + Clone + Send + 'static,
        most: impl Fn() -> f64 + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, arrived) = unbounded();
        let quiet = |_: Progress| {};
        Ok(Self {
            inbox: Inbox::start(session_id, Into::Memory(tx), send.clone(), quiet)?,
            outbox: Outbox::start_from(FIRST_ID, session_id, send, quiet, most)?,
            arrived,
            last: None,
            set_at: None,
        })
    }

    /// The clipboard here now holds this picture: it goes across, in place
    /// of one still on its way, unless it came from there. Whether it goes.
    pub fn copied(&mut self, png: Vec<u8>) -> bool {
        let echo = self.set_at.is_some_and(|t| t.elapsed() < ECHO);
        if echo || png.is_empty() || png.len() > MAX_PICTURE || self.last.as_ref() == Some(&png) {
            return false;
        }
        match in_memory(&png) {
            Ok(file) => self.outbox.add_only(file),
            Err(e) => {
                log::warn!("clipboard picture: {e}");
                return false;
            }
        }
        self.last = Some(png);
        true
    }

    /// The clipboard here holds something else now: a picture on its way
    /// must not replace that over there.
    pub fn outdated(&mut self) {
        self.outbox.drop_all();
        (self.last, self.set_at) = (None, None);
    }

    /// The picture that arrived last, for the clipboard here.
    pub fn arrived(&mut self) -> Option<Vec<u8>> {
        let png = self.arrived.try_iter().last()?;
        self.set_at = Some(Instant::now());
        self.last = Some(png.clone());
        Some(png)
    }

    /// Takes an authentic packet about a picture; `false`: it is about
    /// something else.
    pub fn on_packet(&self, packet: &Packet<'_>, recv_us: u64) -> bool {
        match packet {
            Packet::FileOffer(o) if o.picture => self.inbox.offered(o),
            Packet::FileChunk(c, data) if c.id >= FIRST_ID => self.inbox.piece(*c, data, recv_us),
            Packet::FileCancel(c) if c.id >= FIRST_ID => self.inbox.cancelled(c),
            Packet::FileAck(a) if a.id >= FIRST_ID => self.outbox.heard(*a),
            _ => return false,
        }
        true
    }
}

/// Bytes as an open file without a name, for the sender.
fn in_memory(bytes: &[u8]) -> std::io::Result<File> {
    // SAFETY: a plain system call with a constant name; what it returns is
    // a new descriptor nobody else owns.
    let mut file = unsafe {
        let fd = libc::memfd_create(c"fernsicht-picture".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        File::from_raw_fd(fd)
    };
    file.write_all(bytes)?;
    Ok(file)
}
