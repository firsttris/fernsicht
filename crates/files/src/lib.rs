//! Files between client and host, over the session's own packets.
//!
//! - [`pace`]: how fast pieces go: what the path carries without a queue,
//!   because the picture and the input share it.
//! - [`sending`]: which piece goes next, and again if it got lost.
//! - [`arrived`]: which pieces are there, and what to tell the sender.
//! - [`place`]: under which name and where a file is kept.
//! - [`tree`]: the files in a folder.
//! - [`pictures`]: the clipboard's pictures, sent the same way.
//! - [`outbox`] and [`inbox`]: the threads that read, send, receive and
//!   write, away from the threads that carry picture and input.

pub mod arrived;
pub mod inbox;
pub mod outbox;
pub mod pace;
pub mod pictures;
pub mod place;
pub mod sending;
#[cfg_attr(windows, path = "system/windows.rs")]
#[cfg_attr(not(windows), path = "system/unix.rs")]
mod system;
pub mod tree;

/// Pieces that may be on their way at once: 4 MiB, 60 MB/s over a round
/// trip of 70 ms.
pub const WINDOW: u32 = 4096;

/// The number of pieces of a file of `size` bytes.
pub fn pieces(size: u64) -> u32 {
    // Offers are checked against `MAX_FILE_LEN`.
    u32::try_from(size.div_ceil(fernsicht_proto::FILE_CHUNK as u64)).unwrap_or(u32::MAX)
}

/// Bytes in piece `index` of a file of `size` bytes; `None` past its end.
pub fn piece_len(size: u64, index: u32) -> Option<usize> {
    let start = u64::from(index) * fernsicht_proto::FILE_CHUNK as u64;
    let left = size.checked_sub(start).filter(|&l| l > 0)?;
    Some(left.min(fernsicht_proto::FILE_CHUNK as u64) as usize)
}

/// How a transfer goes, for the window and the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub name: String,
    pub size: u64,
    /// Bytes that arrived.
    pub done: u64,
    pub state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Moving,
    Done,
    Failed(Why),
}

/// Why a file did not get across.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Not a regular file, not readable, or a folder without files.
    Unreadable,
    /// It got shorter while it was sent.
    Changed,
    /// The other side takes none (from this device).
    Refused,
    /// The other side could not write it.
    NotWritten,
    /// The other side does not answer: a version without files.
    NoAnswer,
    /// The session ended first.
    Cancelled,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_cut_into_pieces() {
        assert_eq!(
            (pieces(0), pieces(1), pieces(1024), pieces(1025)),
            (0, 1, 1, 2)
        );
        assert_eq!(piece_len(0, 0), None);
        assert_eq!(piece_len(1025, 0), Some(1024));
        assert_eq!(piece_len(1025, 1), Some(1));
        assert_eq!(piece_len(1025, 2), None);
        assert_eq!(piece_len(1024, 1), None);
    }
}
