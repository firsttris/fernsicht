//! The receiving side: a thread that writes what arrives and answers. The
//! thread that reads the socket only hands packets over; when the disk
//! cannot follow, pieces are dropped there and sent again later.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use fernsicht_proto::{
    FILE_CHUNK, FileAck, FileCancel, FileChunk, FileOffer, FileState, Gap, MAX_GAPS,
};

use crate::arrived::Arrived;
use crate::pictures::MAX_PICTURE;
use crate::place::{Folder, Unfinished, folder, harmless_path};
use crate::{Progress, State, Why, pieces};

/// Pieces between two answers, and the longest wait for one.
const ANSWER_EVERY: u32 = 32;
const ANSWER_WITHIN: Duration = Duration::from_millis(10);
/// Nothing of a file for this long: its sender gave up (after fifteen
/// seconds without an answer) and the word of it got lost.
const GIVE_UP: Duration = Duration::from_secs(20);
/// Pieces waiting for the disk: 2 MiB.
const QUEUE: usize = 2048;

/// Where what arrives goes.
pub enum Into {
    Folder(Folder),
    /// A picture for the clipboard, handed over whole.
    Memory(Sender<Vec<u8>>),
}

enum In {
    Offer {
        id: u32,
        size: u64,
        name: String,
    },
    Piece {
        chunk: FileChunk,
        arrived_us: u64,
        /// Copied off the socket thread's buffer: one small allocation per
        /// piece, only while a file is on its way.
        data: Vec<u8>,
    },
    Cancel(u32),
}

/// The session's receiver. Its thread ends when this is dropped; a file
/// not whole by then is deleted.
pub struct Inbox {
    tx: Sender<In>,
}

impl Inbox {
    /// `send` sends a packet to the other side; `tell` hears how it goes.
    pub fn start(
        session_id: u32,
        to: Into,
        send: impl Fn(&[u8]) + Send + 'static,
        tell: impl Fn(Progress) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = bounded(QUEUE);
        std::thread::Builder::new()
            .name("files-in".into())
            .spawn(move || {
                let answer = Answer {
                    session_id,
                    send: &send,
                };
                receive(&rx, &to, &answer, &tell);
            })?;
        Ok(Self { tx })
    }

    pub fn offered(&self, o: &FileOffer<'_>) {
        let _ = self.tx.try_send(In::Offer {
            id: o.id,
            size: o.size,
            name: o.name.to_owned(),
        });
    }

    pub fn piece(&self, chunk: FileChunk, data: &[u8], arrived_us: u64) {
        let _ = self.tx.try_send(In::Piece {
            chunk,
            arrived_us,
            data: data.to_vec(),
        });
    }

    pub fn cancelled(&self, c: &FileCancel) {
        let _ = self.tx.try_send(In::Cancel(c.id));
    }
}

/// Says no to an offer: this side takes no files from there.
pub fn refuse(o: &FileOffer<'_>, send: impl Fn(&[u8])) {
    let answer = Answer {
        session_id: o.session_id,
        send: &send,
    };
    answer.state(o.id, FileState::Refused);
}

struct Answer<'a> {
    session_id: u32,
    send: &'a dyn Fn(&[u8]),
}

impl Answer<'_> {
    fn send(&self, ack: &FileAck) {
        let mut buf = [0u8; FileAck::MAX_LEN];
        let n = ack.encode(&mut buf);
        (self.send)(&buf[..n]);
    }

    fn state(&self, id: u32, state: FileState) {
        self.send(&FileAck {
            session_id: self.session_id,
            id,
            state,
            upto: 0,
            echo_us: 0,
            arrived_us: 0,
            gap_count: 0,
            gaps: [Gap::default(); MAX_GAPS],
        });
    }
}

/// The file that is arriving.
struct Arriving {
    id: u32,
    name: String,
    size: u64,
    file: Growing,
    there: Arrived,
    /// Bytes there.
    bytes: u64,
    /// Pieces since the last answer; the newest's times.
    unanswered: u32,
    /// When something of it last came.
    heard: Instant,
    newest: (u32, u32),
}

impl Arriving {
    fn progress(&self, state: State) -> Progress {
        Progress {
            name: self.name.clone(),
            size: self.size,
            done: self.bytes,
            state,
        }
    }

    fn answer(&mut self, answer: &Answer<'_>) {
        let (upto, gap_count, gaps) = self.there.report();
        answer.send(&FileAck {
            session_id: answer.session_id,
            id: self.id,
            state: FileState::Receiving,
            upto,
            echo_us: self.newest.0,
            arrived_us: self.newest.1,
            gap_count,
            gaps,
        });
        self.unanswered = 0;
    }
}

/// The file as far as it is there.
enum Growing {
    File(Unfinished),
    Memory(Vec<u8>, Sender<Vec<u8>>),
}

impl Growing {
    fn write(&mut self, data: &[u8], offset: u64) -> std::io::Result<()> {
        match self {
            Growing::File(f) => f.write(data, offset),
            Growing::Memory(bytes, _) => {
                // Within the size it was made with (`piece_len`).
                bytes[offset as usize..][..data.len()].copy_from_slice(data);
                Ok(())
            }
        }
    }

    /// It is whole: the path it has now, if it has one.
    fn finish(self) -> std::io::Result<Option<PathBuf>> {
        match self {
            Growing::File(f) => f.finish().map(Some),
            Growing::Memory(bytes, to) => {
                let _ = to.send(bytes);
                Ok(None)
            }
        }
    }
}

fn receive(rx: &Receiver<In>, to: &Into, answer: &Answer<'_>, tell: &dyn Fn(Progress)) {
    let mut now: Option<Arriving> = None;
    // How the last file ended: the sender asks until it hears it.
    let mut ended: Option<(u32, FileState)> = None;
    loop {
        let got = match rx.recv_timeout(ANSWER_WITHIN) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => {
                if let Some(a) = now.take_if(|a| a.heard.elapsed() > GIVE_UP) {
                    tell(a.progress(State::Failed(Why::NoAnswer)));
                }
                if let Some(a) = now.as_mut().filter(|a| a.unanswered > 0) {
                    a.answer(answer);
                    tell(a.progress(State::Moving));
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match got {
            In::Offer { id, size, name } => {
                if let Some((_, state)) = ended.filter(|(e, _)| *e == id) {
                    answer.state(id, state);
                } else if let Some(a) = now.as_mut().filter(|a| a.id == id) {
                    a.heard = Instant::now();
                    a.answer(answer);
                } else {
                    // The sender sends one after the other: what was
                    // arriving is not coming any more.
                    if let Some(old) = now.take() {
                        tell(old.progress(State::Failed(Why::Cancelled)));
                    }
                    match open(to, id, size, &name) {
                        Ok(mut a) => {
                            a.answer(answer);
                            tell(a.progress(State::Moving));
                            now = Some(a);
                        }
                        Err(e) => {
                            log::warn!("files: {name:?} cannot be written: {e}");
                            answer.state(id, FileState::Failed);
                            ended = Some((id, FileState::Failed));
                        }
                    }
                }
            }
            In::Piece {
                chunk,
                arrived_us,
                data,
            } => {
                let Some(a) = now.as_mut().filter(|a| a.id == chunk.id) else {
                    if let Some((id, state)) = ended.filter(|(e, _)| *e == chunk.id) {
                        answer.state(id, state);
                    }
                    continue;
                };
                a.newest = (chunk.sent_us, arrived_us as u32);
                a.unanswered += 1;
                a.heard = Instant::now();
                if let Err(e) = keep(a, chunk.index, &data) {
                    log::warn!("files: {:?} cannot be written: {e}", a.name);
                    answer.state(a.id, FileState::Failed);
                    ended = Some((a.id, FileState::Failed));
                    tell(a.progress(State::Failed(Why::NotWritten)));
                    now = None;
                    continue;
                }
                if a.unanswered >= ANSWER_EVERY {
                    a.answer(answer);
                }
            }
            In::Cancel(id) => {
                if let Some(a) = now.take_if(|a| a.id == id) {
                    tell(a.progress(State::Failed(Why::Cancelled)));
                }
            }
        }
        if let Some(a) = now.take_if(|a| a.there.complete()) {
            let mut end = a.progress(State::Done);
            let state = match a.file.finish() {
                Ok(None) => FileState::Done,
                Ok(Some(path)) => {
                    log::info!("files: {} arrived", path.display());
                    if let Some(n) = path.file_name() {
                        // The last part may have become "a (1).txt".
                        let folders = a.name.rfind('/').map_or(0, |at| at + 1);
                        end.name = format!("{}{}", &a.name[..folders], n.to_string_lossy());
                    }
                    FileState::Done
                }
                Err(e) => {
                    log::warn!("files: {:?} cannot be written: {e}", a.name);
                    end.state = State::Failed(Why::NotWritten);
                    FileState::Failed
                }
            };
            answer.state(a.id, state);
            ended = Some((a.id, state));
            tell(end);
        }
    }
    if let Some(a) = now {
        tell(a.progress(State::Failed(Why::Cancelled)));
    }
}

fn open(to: &Into, id: u32, size: u64, name: &str) -> std::io::Result<Arriving> {
    let file = match to {
        Into::Folder(to) => Growing::File(Unfinished::create(&folder(to)?, name)?),
        Into::Memory(_) if size > MAX_PICTURE as u64 => {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        Into::Memory(tx) => Growing::Memory(vec![0; size as usize], tx.clone()),
    };
    Ok(Arriving {
        id,
        name: harmless_path(name),
        size,
        file,
        there: Arrived::new(pieces(size)),
        bytes: 0,
        unanswered: 0,
        heard: Instant::now(),
        newest: (0, 0),
    })
}

/// Writes a piece that is wanted and as long as it should be.
fn keep(a: &mut Arriving, index: u32, data: &[u8]) -> std::io::Result<()> {
    if a.there.wants(index) && crate::piece_len(a.size, index) == Some(data.len()) {
        a.file.write(data, u64::from(index) * FILE_CHUNK as u64)?;
        a.there.add(index);
        a.bytes += data.len() as u64;
    }
    Ok(())
}
