//! The sending side: a thread that takes files one after the other, reads
//! them and sends their pieces at the pace the path carries.

use std::collections::VecDeque;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, bounded, unbounded};
use fernsicht_core::clock::now_us;
use fernsicht_proto::{
    FILE_CHUNK, FileAck, FileCancel, FileChunk, FileOffer, FileState, MAX_DATAGRAM, MAX_FILE_LEN,
};

use crate::sending::{Sending, arrived_bytes};
use crate::tree::{Found, files_at};
use crate::{Progress, State, Why, piece_len, pieces, place};

/// An offer goes again after this long, and this often in all: a host from
/// before files never answers.
const OFFER_EVERY_US: u64 = 250_000;
const OFFERS: u32 = 12;
/// The longest sleep between two looks at what is due.
const TICK: Duration = Duration::from_millis(1);
/// How often progress is told.
const TELL_EVERY_US: u64 = 200_000;
/// The receiver says nothing for this long: it is gone.
const GIVE_UP_US: u64 = 15_000_000;

/// What to send: a file or a folder, and the file itself with its name
/// where it is open already.
struct Waiting {
    path: PathBuf,
    name: Option<String>,
    file: Option<File>,
    /// Sent only while it is the newest: the turn it was added in.
    only: Option<u32>,
}

/// The session's sender. Its thread ends when this is dropped; a file on
/// its way is given up then.
pub struct Outbox {
    files: Sender<Waiting>,
    acks: Sender<FileAck>,
    /// Counts what replaces what is on its way ([`Self::add_only`]).
    turn: Arc<AtomicU32>,
}

impl Outbox {
    /// `send` sends a packet to the other side; `tell` hears how it goes;
    /// `most` says how many bytes per second it may be now.
    pub fn start(
        session_id: u32,
        send: impl Fn(&[u8]) + Send + 'static,
        tell: impl Fn(Progress) + Send + 'static,
        most: impl Fn() -> f64 + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_from(1, session_id, send, tell, most)
    }

    /// The same, numbering its transfers from `first` on.
    pub(crate) fn start_from(
        first: u32,
        session_id: u32,
        send: impl Fn(&[u8]) + Send + 'static,
        tell: impl Fn(Progress) + Send + 'static,
        most: impl Fn() -> f64 + Send + 'static,
    ) -> std::io::Result<Self> {
        let turn = Arc::new(AtomicU32::new(0));
        let now = turn.clone();
        let (files, waiting) = unbounded::<Waiting>();
        let (acks, heard) = bounded(1024);
        std::thread::Builder::new()
            .name("files-out".into())
            .spawn(move || {
                let mut id = first;
                for next in waiting {
                    let only = next.only;
                    let replaced = || only.is_some_and(|t| t != now.load(Ordering::Relaxed));
                    if replaced() {
                        continue;
                    }
                    let mut line = Line {
                        session_id,
                        id,
                        send: &send,
                        tell: &tell,
                        most: &most,
                        heard: &heard,
                        picture: only.is_some(),
                        replaced: &replaced,
                    };
                    send_all(&mut line, next);
                    id = line.id;
                }
            })?;
        Ok(Self { files, acks, turn })
    }

    /// Sends the file at `path`, or all those in the folder there, after
    /// those before it.
    pub fn add(&self, path: PathBuf) {
        let _ = self.files.send(Waiting {
            path,
            name: None,
            file: None,
            only: None,
        });
    }

    /// The same for a file someone opened at `path` already, to arrive as
    /// `name`.
    pub fn add_open(&self, path: PathBuf, name: String, file: File) {
        let _ = self.files.send(Waiting {
            path,
            name: Some(name),
            file: Some(file),
            only: None,
        });
    }

    /// How many wait for those before them.
    pub fn waiting(&self) -> usize {
        self.files.len()
    }

    /// Sends a picture for the clipboard in place of all before it.
    pub(crate) fn add_only(&self, file: File) {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.files.send(Waiting {
            path: "clipboard.png".into(),
            name: None,
            file: Some(file),
            only: Some(turn),
        });
    }

    /// Gives up what [`Self::add_only`] added.
    pub(crate) fn drop_all(&self) {
        self.turn.fetch_add(1, Ordering::Relaxed);
    }

    /// What the receiver says.
    pub fn heard(&self, ack: FileAck) {
        // Full: a later one says more.
        let _ = self.acks.try_send(ack);
    }
}

/// One file's way to the other side.
struct Line<'a> {
    session_id: u32,
    id: u32,
    send: &'a dyn Fn(&[u8]),
    tell: &'a dyn Fn(Progress),
    most: &'a dyn Fn() -> f64,
    heard: &'a Receiver<FileAck>,
    /// For the clipboard.
    picture: bool,
    /// Something newer takes its place.
    replaced: &'a dyn Fn() -> bool,
}

/// Sends the file or the folder's files, each with a number of its own.
/// `line.id` is the next one's afterwards.
fn send_all(line: &mut Line<'_>, next: Waiting) {
    if next.file.is_some() || !next.path.is_dir() {
        let name = next
            .name
            .or_else(|| Some(next.path.file_name()?.to_string_lossy().into_owned()));
        let _ = send_file(line, &next.path, name.unwrap_or_default(), next.file);
        line.id += 1;
        return;
    }
    let unreadable = |name: String| {
        (line.tell)(Progress {
            name,
            size: 0,
            done: 0,
            state: State::Failed(Why::Unreadable),
        });
    };
    let mut any = false;
    for found in files_at(&next.path) {
        any = true;
        match found {
            Ok(Found { path, name }) => {
                let sent = send_file(line, &path, name, None);
                line.id += 1;
                // The others would fare no better.
                if let Err(Why::Refused | Why::NoAnswer | Why::Cancelled) = sent {
                    return;
                }
            }
            Err((folder, e)) => {
                log::warn!("files: {} cannot be read: {e}", folder.path.display());
                unreadable(folder.name);
            }
        }
    }
    if !any {
        let name = next.path.file_name().unwrap_or(next.path.as_os_str());
        unreadable(name.to_string_lossy().into_owned());
    }
}

fn send_file(line: &Line<'_>, path: &Path, name: String, file: Option<File>) -> Result<(), Why> {
    let mut progress = Progress {
        name,
        size: 0,
        done: 0,
        state: State::Moving,
    };
    let result = open(path, file).and_then(|(file, size)| {
        progress.size = size;
        (line.tell)(progress.clone());
        carry(line, &file, &mut progress)
    });
    progress.state = match result {
        Ok(()) => {
            progress.done = progress.size;
            State::Done
        }
        Err(why) => {
            let mut buf = [0u8; FileCancel::LEN];
            let n = FileCancel {
                session_id: line.session_id,
                id: line.id,
            }
            .encode(&mut buf);
            (line.send)(&buf[..n]);
            State::Failed(why)
        }
    };
    (line.tell)(progress);
    result
}

/// A regular file (a pipe would block, a folder has no bytes) and its size.
fn open(path: &Path, file: Option<File>) -> Result<(File, u64), Why> {
    let opened = || -> std::io::Result<(File, u64)> {
        let file = match file {
            Some(f) => f,
            // Looked at before: opening a pipe waits for its other end.
            None if std::fs::metadata(path)?.is_file() => File::open(path)?,
            None => return Err(std::io::ErrorKind::InvalidInput.into()),
        };
        let about = file.metadata()?;
        if !about.is_file() || about.len() > MAX_FILE_LEN {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        Ok((file, about.len()))
    };
    opened().map_err(|e| {
        log::warn!("files: {} cannot be read: {e}", path.display());
        Why::Unreadable
    })
}

fn carry(line: &Line<'_>, file: &File, progress: &mut Progress) -> Result<(), Why> {
    offer(line, progress)?;
    let size = progress.size;
    let mut s = Sending::new(pieces(size), now_us());
    let mut last_heard = now_us();
    let mut told = now_us();
    let mut asked = now_us();
    let mut data = [0u8; FILE_CHUNK];
    let mut buf = [0u8; MAX_DATAGRAM];
    loop {
        let most = (line.most)();
        while let Some(index) = s.due(now_us(), most) {
            let len = piece_len(size, index).unwrap_or(0);
            let at = u64::from(index) * FILE_CHUNK as u64;
            (file.read_exact_at(&mut data[..len], at)).map_err(|_| Why::Changed)?;
            let chunk = FileChunk {
                session_id: line.session_id,
                id: line.id,
                index,
                sent_us: now_us() as u32,
            };
            let n = chunk.encode(&data[..len], &mut buf);
            (line.send)(&buf[..n]);
        }
        let mut next = match line.heard.recv_timeout(TICK) {
            Ok(a) => Some(a),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Err(Why::Cancelled),
        };
        if (line.replaced)() {
            return Err(Why::Cancelled);
        }
        let now = now_us();
        while let Some(ack) = next {
            if ack.id == line.id {
                last_heard = now;
                if over(&ack)? {
                    return Ok(());
                }
                s.heard(&ack, now);
                progress.done = progress.done.max(arrived_bytes(&ack, size));
            }
            next = match line.heard.try_recv() {
                Ok(a) => Some(a),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return Err(Why::Cancelled),
            };
        }
        s.check_silence(now);
        // The receiver's last word got lost: an offer makes it say it again.
        if s.all_there() && now.saturating_sub(asked) > OFFER_EVERY_US {
            asked = now;
            send_offer(line, progress);
        }
        if now.saturating_sub(last_heard) > GIVE_UP_US {
            return Err(Why::NoAnswer);
        }
        if now.saturating_sub(told) > TELL_EVERY_US {
            told = now;
            (line.tell)(progress.clone());
        }
    }
}

fn send_offer(line: &Line<'_>, p: &Progress) {
    let mut buf = [0u8; MAX_DATAGRAM];
    let name = place::harmless_path(&p.name);
    let n = FileOffer {
        session_id: line.session_id,
        id: line.id,
        size: p.size,
        name: &name,
        picture: line.picture,
    }
    .encode(&mut buf);
    (line.send)(&buf[..n]);
}

/// Offers the file until the other side says what it makes of it.
fn offer(line: &Line<'_>, p: &Progress) -> Result<(), Why> {
    for _ in 0..OFFERS {
        send_offer(line, p);
        let until = now_us() + OFFER_EVERY_US;
        while let Some(left) = until.checked_sub(now_us()).filter(|&l| l > 0) {
            match line.heard.recv_timeout(Duration::from_micros(left)) {
                Ok(a) if a.id == line.id => {
                    // An empty file is there at once: `carry` hears it.
                    return over(&a).map(|_| ());
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Why::Cancelled);
                }
            }
        }
    }
    Err(Why::NoAnswer)
}

/// Whether the receiver has it all; an error when it will not.
fn over(a: &FileAck) -> Result<bool, Why> {
    match a.state {
        FileState::Receiving => Ok(false),
        FileState::Done => Ok(true),
        FileState::Refused => Err(Why::Refused),
        FileState::Failed => Err(Why::NotWritten),
    }
}

/// The paths in a `text/uri-list` (RFC 2483), as a file manager drops
/// them: `file:///home/a/x%20y.txt`, percent-encoded, one a line.
pub fn dropped_paths(uri_list: &str) -> VecDeque<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    uri_list
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("file://")?;
            // A host name may stand before the path: ours, or none.
            let path = &rest[rest.find('/')?..];
            Some(PathBuf::from(std::ffi::OsString::from_vec(decoded(path))))
        })
        .collect()
}

fn decoded(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let hex = |i: usize| b.get(i).and_then(|c| (*c as char).to_digit(16));
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_files_are_paths() {
        let list = "# x\r\nfile:///home/a/x%20y%25.txt\r\nhttp://z/\r\nfile://pc/tmp/%C3%BC\r\n";
        let want: Vec<PathBuf> = vec!["/home/a/x y%.txt".into(), "/tmp/ü".into()];
        assert_eq!(dropped_paths(list), want);
        assert_eq!(dropped_paths("file:///a%2"), [PathBuf::from("/a%2")]);
    }
}
