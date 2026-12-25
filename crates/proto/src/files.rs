//! Files on their way across, both directions: what is offered, its
//! pieces, what arrived, and giving up. The transfer itself is
//! `fernsicht-files`.

use crate::wire::{Reader, Writer};
use crate::{DecodeError, Kind, PREFIX_LEN};

/// Bytes of a file one [`FileChunk`] carries (the last carries the rest).
/// Fits every path a session crosses, a VPN's too.
pub const FILE_CHUNK: usize = 1024;

/// The longest file name, in bytes (Linux's `NAME_MAX`).
pub const MAX_FILE_NAME: usize = 255;
/// The longest name in an offer: a file in a folder comes with its way
/// there (`Photos/2024/a.jpg`). It fits into one packet.
pub const MAX_FILE_PATH: usize = 1000;

/// The largest file: its pieces are counted with 32 bits.
pub const MAX_FILE_LEN: u64 = u32::MAX as u64 * FILE_CHUNK as u64;

/// Gaps one [`FileAck`] names.
pub const MAX_GAPS: usize = 32;

/// Set in the prefix flags of a [`FileOffer`]: the file is a picture (PNG)
/// for the other side's clipboard, not for a folder. A peer from before
/// that refuses the packet and never answers.
pub(crate) const FLAG_PICTURE: u8 = 0x01;

/// A file one side would like to send, until the other says what it makes
/// of it. The name is what the sender calls it: the receiver decides where
/// it goes and never takes a path from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileOffer<'a> {
    pub session_id: u32,
    /// The sender's number for this transfer.
    pub id: u32,
    pub size: u64,
    /// The file's name, after its folders and `/` where it is in some.
    pub name: &'a str,
    /// For the clipboard, not for a folder.
    pub picture: bool,
}

impl<'a> FileOffer<'a> {
    pub const HEADER_LEN: usize = PREFIX_LEN + 16;

    /// Writes the offer; the name has at most [`MAX_FILE_PATH`] bytes.
    pub fn encode(&self, buf: &mut [u8]) -> usize {
        assert!(self.name.len() <= MAX_FILE_PATH, "file name too long");
        let len = Self::HEADER_LEN + self.name.len();
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::FileOffer, if self.picture { FLAG_PICTURE } else { 0 });
        w.u32(self.session_id);
        w.u32(self.id);
        w.u64(self.size);
        w.bytes(self.name.as_bytes());
        len
    }

    pub(crate) fn read(flags: u8, mut r: Reader<'a>) -> Result<Self, DecodeError> {
        let (session_id, id, size) = (r.u32()?, r.u32()?, r.u64()?);
        let name = r.rest();
        if size > MAX_FILE_LEN || name.is_empty() || name.len() > MAX_FILE_PATH {
            return Err(DecodeError::Invalid("file offer"));
        }
        let name = std::str::from_utf8(name).map_err(|_| DecodeError::Invalid("file name"))?;
        Ok(FileOffer {
            session_id,
            id,
            size,
            name,
            picture: flags & FLAG_PICTURE != 0,
        })
    }
}

/// Piece `index` of file `id`; its bytes start at `index` ×
/// [`FILE_CHUNK`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileChunk {
    pub session_id: u32,
    pub id: u32,
    pub index: u32,
    /// The sender's clock when it left, µs (wrapping): the answer brings it
    /// back.
    pub sent_us: u32,
}

impl FileChunk {
    pub const HEADER_LEN: usize = PREFIX_LEN + 16;

    /// Writes the header and `data` (1 to [`FILE_CHUNK`] bytes).
    pub fn encode(&self, data: &[u8], buf: &mut [u8]) -> usize {
        assert!(data.len() <= FILE_CHUNK, "file chunk too large");
        let len = Self::HEADER_LEN + data.len();
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::FileChunk, 0);
        w.u32(self.session_id);
        w.u32(self.id);
        w.u32(self.index);
        w.u32(self.sent_us);
        w.bytes(data);
        len
    }

    pub(crate) fn read<'a>(mut r: Reader<'a>) -> Result<(Self, &'a [u8]), DecodeError> {
        let c = FileChunk {
            session_id: r.u32()?,
            id: r.u32()?,
            index: r.u32()?,
            sent_us: r.u32()?,
        };
        let data = r.rest();
        if data.is_empty() || data.len() > FILE_CHUNK {
            return Err(DecodeError::Invalid("file chunk"));
        }
        Ok((c, data))
    }
}

/// How a file stands with its receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    /// Go on.
    Receiving,
    /// All of it is there, under its name.
    Done,
    /// This side takes no files (from this device).
    Refused,
    /// It could not be written (no space, no such folder).
    Failed,
}

impl FileState {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0 => FileState::Receiving,
            1 => FileState::Done,
            2 => FileState::Refused,
            3 => FileState::Failed,
            _ => return None,
        })
    }
}

/// Pieces that did not arrive though later ones did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gap {
    pub start: u32,
    pub count: u16,
}

/// What arrived of file `id`: every piece below `upto` but the gaps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileAck {
    pub session_id: u32,
    pub id: u32,
    pub state: FileState,
    pub upto: u32,
    /// `sent_us` of the newest piece, and the receiver's clock when it
    /// came (µs, wrapping): how long the way took, but for a constant.
    pub echo_us: u32,
    pub arrived_us: u32,
    pub gap_count: u8,
    pub gaps: [Gap; MAX_GAPS],
}

impl FileAck {
    const HEADER_LEN: usize = PREFIX_LEN + 21;
    pub const MAX_LEN: usize = Self::HEADER_LEN + MAX_GAPS * 6;

    /// The gaps named, in order.
    pub fn gaps(&self) -> &[Gap] {
        &self.gaps[..usize::from(self.gap_count).min(MAX_GAPS)]
    }

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let gaps = self.gaps();
        let len = Self::HEADER_LEN + gaps.len() * 6;
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::FileAck, 0);
        w.u32(self.session_id);
        w.u32(self.id);
        w.u8(self.state as u8);
        w.u32(self.upto);
        w.u32(self.echo_us);
        w.u32(self.arrived_us);
        for g in gaps {
            w.u32(g.start);
            w.u16(g.count);
        }
        len
    }

    pub(crate) fn read(mut r: Reader<'_>) -> Result<Self, DecodeError> {
        let (session_id, id) = (r.u32()?, r.u32()?);
        let state = FileState::from_u8(r.u8()?).ok_or(DecodeError::Invalid("file state"))?;
        let mut a = FileAck {
            session_id,
            id,
            state,
            upto: r.u32()?,
            echo_us: r.u32()?,
            arrived_us: r.u32()?,
            gap_count: 0,
            gaps: [Gap::default(); MAX_GAPS],
        };
        // In order, apart from each other and below `upto`.
        let mut from = 0u64;
        while !r.is_empty() {
            let gap = Gap {
                start: r.u32()?,
                count: r.u16()?,
            };
            let end = u64::from(gap.start) + u64::from(gap.count);
            let slot = a.gaps.get_mut(usize::from(a.gap_count));
            let Some(slot) = slot.filter(|_| {
                gap.count > 0 && u64::from(gap.start) >= from && end <= u64::from(a.upto)
            }) else {
                return Err(DecodeError::Invalid("file gap"));
            };
            *slot = gap;
            a.gap_count += 1;
            from = end;
        }
        Ok(a)
    }
}

/// The sender gave file `id` up: the receiver drops what it has of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileCancel {
    pub session_id: u32,
    pub id: u32,
}

impl FileCancel {
    pub const LEN: usize = PREFIX_LEN + 8;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::FileCancel, 0);
        w.u32(self.session_id);
        w.u32(self.id);
        Self::LEN
    }

    pub(crate) fn read(mut r: Reader<'_>) -> Result<Self, DecodeError> {
        let c = FileCancel {
            session_id: r.u32()?,
            id: r.u32()?,
        };
        if !r.is_empty() {
            return Err(DecodeError::Invalid("trailing bytes after file cancel"));
        }
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MAX_DATAGRAM, Packet, SEALED_OVERHEAD};

    #[test]
    fn offers_and_pieces_roundtrip_and_are_checked() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let offer = FileOffer {
            session_id: 7,
            id: 1,
            size: 5_000_000_000,
            name: "Überblick.pdf",
            picture: false,
        };
        let n = offer.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::FileOffer(offer)));
        assert!(Packet::decode(&buf[..FileOffer::HEADER_LEN]).is_err());
        let picture = FileOffer {
            picture: true,
            ..offer
        };
        let n = picture.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::FileOffer(picture)));
        offer.encode(&mut buf);
        assert!(Packet::decode(&buf[..FileOffer::HEADER_LEN + 1]).is_err());
        let huge = FileOffer {
            size: MAX_FILE_LEN + 1,
            ..offer
        };
        let n = huge.encode(&mut buf);
        assert!(Packet::decode(&buf[..n]).is_err());

        let chunk = FileChunk {
            session_id: 7,
            id: 1,
            index: 4_000_000,
            sent_us: 9,
        };
        let data = [3u8; FILE_CHUNK];
        let n = chunk.encode(&data, &mut buf);
        // Through WireGuard over IPv6 (1280) as well.
        assert!(n + SEALED_OVERHEAD + 48 <= 1280);
        assert_eq!(
            Packet::decode(&buf[..n]),
            Ok(Packet::FileChunk(chunk, &data))
        );
        assert!(Packet::decode(&buf[..FileChunk::HEADER_LEN]).is_err());

        let cancel = FileCancel {
            session_id: 7,
            id: 1,
        };
        let n = cancel.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::FileCancel(cancel)));
        assert!(Packet::decode(&buf[..n + 1]).is_err());
    }

    #[test]
    fn gaps_are_in_order_and_below_what_arrived() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let mut ack = FileAck {
            session_id: 7,
            id: 1,
            state: FileState::Receiving,
            upto: 100,
            echo_us: 5,
            arrived_us: 6,
            gap_count: 2,
            gaps: [Gap::default(); MAX_GAPS],
        };
        let gap = |start, count| Gap { start, count };
        (ack.gaps[0], ack.gaps[1]) = (gap(3, 2), gap(98, 2));
        let n = ack.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::FileAck(ack)));
        for (a, b) in [
            (gap(3, 2), gap(4, 1)),
            (gap(3, 2), gap(99, 2)),
            (gap(3, 0), gap(9, 1)),
            (gap(u32::MAX, 9), gap(9, 1)),
        ] {
            (ack.gaps[0], ack.gaps[1]) = (a, b);
            let n = ack.encode(&mut buf);
            assert!(Packet::decode(&buf[..n]).is_err(), "{a:?} {b:?}");
        }
        const { assert!(FileAck::MAX_LEN <= MAX_DATAGRAM - SEALED_OVERHEAD) };
    }
}
