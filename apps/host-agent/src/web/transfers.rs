//! The clipboard and files between the desktop and a browser, each on a
//! data channel of its own (`clipboard`, `files`), so that a copied word
//! does not wait behind a large file. On both, both ways:
//!
//! ```text
//! {"t":"begin","kind":"file","name":"a.pdf","size":n}   then n bytes in
//! binary messages of at most [`PIECE`]; {"t":"cancel"} instead of the rest
//! {"t":"end","state":"done"}   the other side's answer to each begin
//! ```
//!
//! The channels are reliable and ordered: nothing is numbered. Disks are
//! read and written on threads of their own ([`disk`]), never on the WebRTC
//! thread.

mod disk;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use fernsicht_clipboard::{Clipboard, Content, MAX_TEXT, Place};
use fernsicht_files::pictures::MAX_PICTURE;
use fernsicht_files::place::Folder;
use fernsicht_proto::MAX_FILE_LEN;
use serde::{Deserialize, Serialize};
use str0m::Rtc;
use str0m::channel::ChannelId;

use self::disk::{ToDisk, keeper, read_files};
use crate::files::{Connected, Outgoing, beside_picture};
use crate::shared::Shared;

/// Bytes of one binary message: every browser takes them, and between two
/// of them the pointer gets its turn.
const PIECE: usize = 16 * 1024;
/// Bytes that may wait in str0m for all channels together before more is
/// added. It holds 128 KiB (`DEFAULT_MAX_BUFFERED_AMOUNT` in sctp/mod.rs)
/// and refuses what goes beyond, the pointer too.
const WAITING: usize = 64 * 1024;

/// What a transfer carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub(crate) enum TransferKind {
    /// Text for the clipboard (UTF-8).
    Text,
    /// A picture for the clipboard (PNG).
    Picture,
    /// A file for the download folder.
    File,
}

/// How a transfer ended at its receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub(crate) enum TransferEnd {
    /// It is there; for the clipboard: a paste finds it.
    Done,
    /// Not taken (switched off, watching only, too large).
    Refused,
    /// It could not be written.
    Failed,
}

/// A text message of the channels `clipboard` and `files`, both ways.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub(crate) enum Transfer {
    Begin {
        kind: TransferKind,
        name: String,
        size: u64,
    },
    Cancel,
    End {
        state: TransferEnd,
    },
}

/// What waits for a channel.
enum Message {
    Text(Transfer),
    Piece(Vec<u8>),
}

/// What is arriving on a channel.
struct Arriving {
    left: u64,
    into: Into,
}

enum Into {
    Memory(TransferKind, Vec<u8>),
    Disk,
    /// Refused already: its bytes are thrown away.
    Nowhere,
}

/// One data channel and what goes over it.
#[derive(Default)]
struct Lane {
    channel: Option<ChannelId>,
    arriving: Option<Arriving>,
    leaving: VecDeque<Message>,
}

impl Lane {
    fn end(&mut self, state: TransferEnd) {
        self.leaving
            .push_back(Message::Text(Transfer::End { state }));
    }
}

/// A web session's clipboard and files.
#[derive(Default)]
pub(crate) struct Transfers {
    clip: Lane,
    files: Lane,
    clipboard: Option<Clipboard>,
    /// What both sides hold: not sent back when a desktop announces it
    /// again.
    held: Option<Content>,
    /// How many contents were set, for those the browser waits for.
    set: u32,
    unanswered: u32,
    /// Writes the browser's files, where this host takes them.
    keeper: Option<(Sender<ToDisk>, Receiver<TransferEnd>)>,
    /// The host's files, read and paced.
    outgoing: Option<(Receiver<Message>, Connected)>,
}

/// What a web session shares.
pub(crate) struct Share<'a> {
    pub(crate) clipboard: &'a Place,
    pub(crate) files: &'a Folder,
    pub(crate) outgoing: &'a Arc<Outgoing>,
    pub(crate) session_id: u32,
    /// The browser may control the desktop: else it gets neither the
    /// clipboard nor may it leave files here.
    pub(crate) controls: bool,
}

impl Transfers {
    pub(crate) fn new(share: &Share<'_>, shared: &Arc<Shared>) -> Self {
        let (tx, rx) = bounded(4);
        let (files, waiting) = unbounded();
        let most = beside_picture(shared);
        let reader = std::thread::Builder::new()
            .name("web-files-out".into())
            .spawn(move || read_files(&waiting, &tx, &most));
        Self {
            clipboard: share
                .controls
                .then(|| crate::clipboard::desktop(share.clipboard))
                .flatten(),
            keeper: (share.controls && *share.files != Folder::Off)
                .then(|| keeper(share.files.clone()))
                .flatten(),
            outgoing: reader
                .map_err(|e| log::warn!("files: {e}"))
                .ok()
                .map(|_| (rx, share.outgoing.connect_web(share.session_id, files))),
            ..Self::default()
        }
    }

    /// A channel opened; whether it is one of these.
    pub(crate) fn opened(&mut self, id: ChannelId, label: &str) -> bool {
        let lane = match label {
            "clipboard" => &mut self.clip,
            "files" => &mut self.files,
            _ => return false,
        };
        lane.channel = Some(id);
        true
    }

    /// A message from the browser; whether it came on one of these.
    pub(crate) fn received(&mut self, id: ChannelId, binary: bool, data: &[u8]) -> bool {
        let clip = self.clip.channel == Some(id);
        if !clip && self.files.channel != Some(id) {
            return false;
        }
        if binary {
            self.piece(clip, data);
        } else if let Ok(m) = serde_json::from_slice(data) {
            self.told(clip, m);
        }
        true
    }

    fn lane(&mut self, clip: bool) -> &mut Lane {
        if clip {
            &mut self.clip
        } else {
            &mut self.files
        }
    }

    fn told(&mut self, clip: bool, m: Transfer) {
        match m {
            Transfer::Begin { kind, name, size } => {
                self.cancel(clip);
                let into = self.place(clip, kind, name, size);
                if matches!(into, Into::Nowhere) {
                    self.lane(clip).end(TransferEnd::Refused);
                }
                self.lane(clip).arriving = Some(Arriving { left: size, into });
                // Nothing in it: whole already.
                self.piece(clip, &[]);
            }
            Transfer::Cancel => self.cancel(clip),
            Transfer::End { state } => {
                if !clip && state != TransferEnd::Done {
                    log::warn!("files: the browser did not take a file ({state:?})");
                }
            }
        }
    }

    /// Where a transfer that begins goes.
    fn place(&self, clip: bool, kind: TransferKind, name: String, size: u64) -> Into {
        let fits = |most: usize| self.clipboard.is_some() && size <= most as u64;
        match kind {
            TransferKind::Text if clip && fits(MAX_TEXT) => Into::Memory(kind, Vec::new()),
            TransferKind::Picture if clip && fits(MAX_PICTURE) => Into::Memory(kind, Vec::new()),
            TransferKind::File if !clip && size <= MAX_FILE_LEN => match &self.keeper {
                Some((disk, _)) if disk.try_send(ToDisk::Begin(name)).is_ok() => Into::Disk,
                _ => Into::Nowhere,
            },
            _ => Into::Nowhere,
        }
    }

    fn cancel(&mut self, clip: bool) {
        if let Some(a) = self.lane(clip).arriving.take()
            && let (Into::Disk, Some((disk, _))) = (a.into, &self.keeper)
        {
            // Full: the next begin says it, too.
            let _ = disk.try_send(ToDisk::Cancel);
        }
    }

    fn piece(&mut self, clip: bool, data: &[u8]) {
        let Some(mut a) = self.lane(clip).arriving.take() else {
            return;
        };
        let Some(left) = a.left.checked_sub(data.len() as u64) else {
            // More than it said.
            self.lane(clip).arriving = Some(a);
            self.cancel(clip);
            return;
        };
        a.left = left;
        match &mut a.into {
            Into::Memory(_, bytes) => bytes.extend_from_slice(data),
            Into::Disk => {
                let Some((disk, _)) = &self.keeper else {
                    return;
                };
                if disk.try_send(ToDisk::Piece(data.to_vec())).is_err() {
                    // The disk cannot follow; this thread must not wait.
                    log::warn!("files: the disk is too slow for what the browser sends");
                    let _ = disk.send_timeout(ToDisk::Cancel, Duration::ZERO);
                    a.into = Into::Nowhere;
                    self.lane(clip).end(TransferEnd::Failed);
                }
            }
            Into::Nowhere => {}
        }
        if left > 0 {
            self.lane(clip).arriving = Some(a);
            return;
        }
        match a.into {
            Into::Memory(kind, bytes) => self.set_clipboard(kind, bytes),
            Into::Disk => {
                if let Some((disk, _)) = &self.keeper
                    && disk.try_send(ToDisk::Whole).is_err()
                {
                    self.lane(clip).end(TransferEnd::Failed);
                }
            }
            Into::Nowhere => {}
        }
    }

    fn set_clipboard(&mut self, kind: TransferKind, bytes: Vec<u8>) {
        let content = match kind {
            TransferKind::Picture => Content::Picture(bytes),
            _ => Content::Text(String::from_utf8_lossy(&bytes).into_owned()),
        };
        if let Some(c) = &self.clipboard {
            c.set(content.clone());
            self.held = Some(content);
            self.set += 1;
            self.unanswered += 1;
        }
    }

    /// Whether something is on its way that cannot wait for the next
    /// frame.
    pub(crate) fn busy(&self) -> bool {
        self.unanswered > 0
            || !self.clip.leaving.is_empty()
            || !self.files.leaving.is_empty()
            || self.outgoing.as_ref().is_some_and(|(rx, _)| !rx.is_empty())
    }

    /// Hands on what is new here, and to str0m what it has room for.
    pub(crate) fn pump(&mut self, rtc: &mut Rtc) {
        self.look();
        let mut buffered: usize = [self.clip.channel, self.files.channel]
            .into_iter()
            .flatten()
            .filter_map(|id| rtc.channel(id).map(|mut c| c.buffered_amount()))
            .sum();
        for lane in [&mut self.clip, &mut self.files] {
            let Some(id) = lane.channel else { continue };
            while buffered < WAITING
                && let Some(m) = lane.leaving.front()
            {
                let Some(mut c) = rtc.channel(id) else { break };
                let sent = match m {
                    Message::Text(t) => {
                        let json = serde_json::to_string(t).expect("plain data");
                        buffered += json.len();
                        c.write(false, json.as_bytes())
                    }
                    Message::Piece(p) => {
                        buffered += p.len();
                        c.write(true, p)
                    }
                };
                if !matches!(sent, Ok(true)) {
                    break;
                }
                lane.leaving.pop_front();
            }
        }
    }

    /// What was copied, written and read since the last look.
    fn look(&mut self) {
        if let Some(c) = &self.clipboard {
            let copied = c.changes().try_iter().last();
            // Set, and taken by the compositor: a paste finds it.
            let open = self.set - c.taken().min(self.set);
            while self.unanswered > open {
                self.unanswered -= 1;
                self.clip.end(TransferEnd::Done);
            }
            if let Some(content) = copied.filter(|c| self.held.as_ref() != Some(c)) {
                self.copied(content);
            }
        }
        if let Some((_, ended)) = &self.keeper {
            for state in ended.try_iter() {
                self.files.end(state);
            }
        }
        // One at a time: the reader keeps the pace.
        if let Some((rx, _)) = &self.outgoing
            && self.files.leaving.is_empty()
            && let Ok(m) = rx.try_recv()
        {
            self.files.leaving.push_back(m);
        }
    }

    /// The desktop's clipboard changed: the browser gets it, in place of
    /// what is still on its way.
    fn copied(&mut self, content: Content) {
        let (kind, bytes) = match &content {
            Content::Text(t) => (TransferKind::Text, t.as_bytes()),
            Content::Picture(p) => (TransferKind::Picture, p.as_slice()),
        };
        let cut_off = self
            .clip
            .leaving
            .iter()
            .any(|m| matches!(m, Message::Piece(_)));
        self.clip
            .leaving
            .retain(|m| matches!(m, Message::Text(Transfer::End { .. })));
        if cut_off {
            self.clip.leaving.push_back(Message::Text(Transfer::Cancel));
        }
        self.clip.leaving.push_back(Message::Text(Transfer::Begin {
            kind,
            name: String::new(),
            size: bytes.len() as u64,
        }));
        let pieces = bytes.chunks(PIECE).map(|p| Message::Piece(p.to_vec()));
        self.clip.leaving.extend(pieces);
        self.held = Some(content);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use super::*;

    fn begin(kind: TransferKind, size: u64) -> Transfer {
        Transfer::Begin {
            kind,
            name: "a.txt".into(),
            size,
        }
    }

    fn answers(lane: &Lane) -> Vec<TransferEnd> {
        lane.leaving
            .iter()
            .filter_map(|m| match m {
                Message::Text(Transfer::End { state }) => Some(*state),
                _ => None,
            })
            .collect()
    }

    /// A session that takes files into a folder of its own.
    fn taking(name: &str) -> (Transfers, PathBuf) {
        let dir = std::env::temp_dir().join(format!("fs-web-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let t = Transfers {
            keeper: keeper(Folder::At(dir.clone())),
            ..Transfers::default()
        };
        (t, dir)
    }

    fn wait_for_answers(t: &mut Transfers, n: usize) -> Vec<TransferEnd> {
        let until = Instant::now() + Duration::from_secs(20);
        while answers(&t.files).len() < n {
            assert!(Instant::now() < until);
            t.look();
            std::thread::sleep(Duration::from_millis(2));
        }
        answers(&t.files)
    }

    #[test]
    fn messages_are_tagged_json() {
        let json = r#"{"t":"begin","kind":"file","name":"a.txt","size":3}"#;
        let m: Transfer = serde_json::from_str(json).unwrap();
        assert_eq!(m, begin(TransferKind::File, 3));
        assert_eq!(serde_json::to_string(&m).unwrap(), json);
        let end = Transfer::End {
            state: TransferEnd::Done,
        };
        assert_eq!(
            serde_json::to_string(&end).unwrap(),
            r#"{"t":"end","state":"done"}"#
        );
        for bad in [
            r#"{"t":"begin","kind":"file","name":"a","size":-1}"#,
            r#"{"t":"begin","kind":"x","name":"a","size":1}"#,
            r#"{"t":"x"}"#,
        ] {
            assert!(serde_json::from_str::<Transfer>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_browsers_files_are_written_whole_or_not_at_all() {
        let (mut t, dir) = taking("whole");
        t.told(false, begin(TransferKind::File, 5));
        t.piece(false, b"hel");
        t.piece(false, b"lo");
        t.told(false, begin(TransferKind::File, 0));
        // Cut off by the user, then by more bytes than it said.
        t.told(false, begin(TransferKind::File, 9));
        t.piece(false, b"x");
        t.told(false, Transfer::Cancel);
        t.told(false, begin(TransferKind::File, 2));
        t.piece(false, b"xyz");
        t.told(false, begin(TransferKind::File, 1));
        t.piece(false, b"z");
        assert_eq!(wait_for_answers(&mut t, 3), [TransferEnd::Done; 3]);
        let read = |n: &str| std::fs::read(dir.join(n)).unwrap();
        assert_eq!(read("a.txt"), b"hello");
        assert_eq!(read("a (1).txt"), b"");
        assert_eq!(read("a (2).txt"), b"z");
        drop(t);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn who_may_only_watch_is_refused() {
        let mut t = Transfers::default();
        t.told(false, begin(TransferKind::File, 5));
        t.piece(false, b"hello");
        t.told(true, begin(TransferKind::Text, 5));
        t.piece(true, b"hello");
        assert_eq!(answers(&t.files), [TransferEnd::Refused]);
        assert_eq!(answers(&t.clip), [TransferEnd::Refused]);
    }

    #[test]
    fn a_file_is_no_clipboard_and_the_other_way() {
        let (mut t, dir) = taking("mixed");
        t.told(true, begin(TransferKind::File, 1));
        t.told(false, begin(TransferKind::Text, 1));
        assert_eq!(answers(&t.files), [TransferEnd::Refused]);
        assert_eq!(answers(&t.clip), [TransferEnd::Refused]);
        assert!(!dir.exists());
    }

    #[test]
    fn what_is_copied_replaces_what_is_on_its_way() {
        let mut t = Transfers::default();
        t.copied(Content::Picture(vec![1; PIECE * 3]));
        t.clip.leaving.pop_front();
        t.clip.end(TransferEnd::Done);
        t.copied("neu".into());
        let left: Vec<String> = (t.clip.leaving.iter())
            .map(|m| match m {
                Message::Text(t) => serde_json::to_string(t).unwrap(),
                Message::Piece(p) => String::from_utf8(p.clone()).unwrap(),
            })
            .collect();
        assert_eq!(
            left,
            [
                r#"{"t":"end","state":"done"}"#,
                r#"{"t":"cancel"}"#,
                r#"{"t":"begin","kind":"text","name":"","size":3}"#,
                "neu"
            ]
        );
    }
}
