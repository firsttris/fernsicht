//! Files between this computer and the host ([`fernsicht_files`]): the
//! window and the app hand in what is dropped on them, what the host sends
//! goes into the download folder, and both hear how it goes.

use std::net::UdpSocket;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use fernsicht_files::inbox::{Inbox, Into};
use fernsicht_files::outbox::Outbox;
use fernsicht_files::place::Folder;
use fernsicht_files::{Progress, State, Why};
use fernsicht_net::socket::{Dscp, send_marked};
use fernsicht_proto::{MAX_DATAGRAM, SealedHeader};
use fernsicht_secure::session::Transport;
use serde::{Deserialize, Serialize};

/// How a file's way goes, as the app gets it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FileProgress {
    pub name: String,
    pub size: u64,
    /// Bytes that arrived.
    pub done: u64,
    pub state: FileStep,
    /// It comes from the host.
    pub incoming: bool,
}

/// Where a file stands: on its way, there, or why it did not get there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum FileStep {
    Moving,
    Done,
    /// Not a file, not readable, or a folder without files.
    Unreadable,
    /// It changed while it was sent.
    Changed,
    /// The host takes no files (from this device).
    Refused,
    /// The other side could not write it.
    NotWritten,
    /// The host's version knows no files.
    NoAnswer,
    /// The session ended first, or none was running.
    Cancelled,
}

fn step(s: State) -> FileStep {
    match s {
        State::Moving => FileStep::Moving,
        State::Done => FileStep::Done,
        State::Failed(Why::Unreadable) => FileStep::Unreadable,
        State::Failed(Why::Changed) => FileStep::Changed,
        State::Failed(Why::Refused) => FileStep::Refused,
        State::Failed(Why::NotWritten) => FileStep::NotWritten,
        State::Failed(Why::NoAnswer) => FileStep::NoAnswer,
        State::Failed(Why::Cancelled) => FileStep::Cancelled,
    }
}

type OnProgress = Box<dyn Fn(&FileProgress) + Send>;

/// Where files for the host are handed in, from any thread.
#[derive(Default)]
pub struct FileShare {
    /// The running session's sender.
    outbox: Mutex<Option<Outbox>>,
    listeners: Mutex<Vec<OnProgress>>,
}

impl std::fmt::Debug for FileShare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileShare").finish_non_exhaustive()
    }
}

impl FileShare {
    /// Sends the file at `path`, or the folder's, to the host, after those
    /// before it.
    pub fn send(&self, path: PathBuf) {
        let outbox = self.outbox.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(o) = &*outbox {
            o.add(path);
            return;
        }
        drop(outbox);
        let name = path.file_name().unwrap_or(path.as_os_str());
        self.tell(&FileProgress {
            name: name.to_string_lossy().into_owned(),
            size: 0,
            done: 0,
            state: FileStep::Cancelled,
            incoming: false,
        });
    }

    /// Tells `f` how each file goes, on the thread that sends them.
    pub fn on_progress(&self, f: impl Fn(&FileProgress) + Send + 'static) {
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Box::new(f));
    }

    fn tell(&self, p: &FileProgress) {
        let listeners = self
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for f in &*listeners {
            f(p);
        }
    }

    /// A session runs: files go to its host from now on.
    pub(crate) fn connect(self: &Arc<Self>, link: FileLink) {
        let session_id = link.session_id;
        // The picture goes the other way: the pace alone decides.
        let outbox = Outbox::start(
            session_id,
            move |p| link.send(p),
            self.teller(false),
            || f64::INFINITY,
        )
        .map_err(|e| log::warn!("files: {e}"))
        .ok();
        *self.outbox.lock().unwrap_or_else(PoisonError::into_inner) = outbox;
    }

    /// Hears how files go one way, for the listeners.
    fn teller(self: &Arc<Self>, incoming: bool) -> impl Fn(Progress) + Send + 'static {
        let share = self.clone();
        move |p: Progress| {
            share.tell(&FileProgress {
                name: p.name,
                size: p.size,
                done: p.done,
                state: step(p.state),
                incoming,
            });
        }
    }

    /// Takes the host's files into `folder` while what is returned lives.
    pub(crate) fn receive(self: &Arc<Self>, folder: &Folder, link: FileLink) -> Option<Inbox> {
        if *folder == Folder::Off {
            return None;
        }
        let id = link.session_id;
        Inbox::start(
            id,
            Into::Folder(folder.clone()),
            move |p| link.send(p),
            self.teller(true),
        )
        .map_err(|e| log::warn!("files: {e}"))
        .ok()
    }

    /// The session is over: what is on its way is given up.
    pub(crate) fn disconnect(&self) {
        *self.outbox.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// What the host says about a file.
    pub(crate) fn heard(&self, ack: fernsicht_proto::FileAck) {
        let outbox = self.outbox.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(o) = &*outbox {
            o.heard(ack);
        }
    }
}

/// The session's way to the host for other threads than the network's:
/// files, which wait behind everything else on Wi-Fi, and the microphone.
#[derive(Clone)]
pub(crate) struct FileLink {
    pub(crate) socket: Arc<UdpSocket>,
    pub(crate) session_id: u32,
    pub(crate) crypto: Option<Arc<Transport>>,
}

impl FileLink {
    pub(crate) fn send(&self, packet: &[u8]) {
        self.send_as(packet, Dscp::Background);
    }

    pub(crate) fn send_as(&self, packet: &[u8], dscp: Dscp) {
        let Ok(host) = self.socket.peer_addr() else {
            return;
        };
        // What does not go out is sent again like a lost packet.
        let send = |p: &[u8]| drop(send_marked(&self.socket, host, p, dscp));
        let Some(crypto) = &self.crypto else {
            return send(packet);
        };
        let mut buf = [0u8; MAX_DATAGRAM];
        if let Ok((counter, n)) = crypto.seal(packet, &mut buf[SealedHeader::LEN..]) {
            SealedHeader {
                session_id: self.session_id,
                counter,
            }
            .write(&mut buf);
            send(&buf[..SealedHeader::LEN + n]);
        }
    }
}

/// `send "/path/to/file"`: the app's command for a file dropped on it, the
/// path as a JSON string.
pub fn parse_send_command(line: &str) -> Option<PathBuf> {
    let path: String = serde_json::from_str(line.strip_prefix("send ")?).ok()?;
    Some(path.into())
}

/// The line [`parse_send_command`] reads.
pub fn send_command(path: &str) -> String {
    format!("send {}", serde_json::Value::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_apps_command_carries_any_name() {
        for path in ["/home/a/x y.txt", "/tmp/\"ü\"\nz", "/a\\b"] {
            let line = send_command(path);
            assert!(!line.contains('\n'));
            assert_eq!(parse_send_command(&line), Some(path.into()));
        }
        assert_eq!(parse_send_command("send /x"), None);
        assert_eq!(parse_send_command("mute"), None);
    }

    #[test]
    fn without_a_session_the_sender_hears_so() {
        let share = FileShare::default();
        let (tx, rx) = std::sync::mpsc::channel();
        share.on_progress(move |p| tx.send(p.clone()).unwrap());
        share.send("/tmp/a.txt".into());
        let p = rx.try_recv().unwrap();
        assert_eq!((p.name.as_str(), p.state), ("a.txt", FileStep::Cancelled));
    }
}
