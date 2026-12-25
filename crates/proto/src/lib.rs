//! Fernsicht wire format.
//!
//! Every datagram starts with a 4-byte prefix: magic, protocol version,
//! packet kind and flags. All integers are little-endian. Parsing never
//! panics and never allocates; malformed input yields a [`DecodeError`].

mod files;
mod wire;

use std::net::{Ipv4Addr, SocketAddrV4};

pub use files::{
    FILE_CHUNK, FileAck, FileCancel, FileChunk, FileOffer, FileState, Gap, MAX_FILE_LEN,
    MAX_FILE_NAME, MAX_FILE_PATH, MAX_GAPS,
};
use thiserror::Error;
use wire::{Reader, Writer};

pub const MAGIC: u8 = 0xF5;
pub const VERSION: u8 = 1;
pub const PREFIX_LEN: usize = 4;

/// Largest datagram we ever send. Stays below a 1500-byte Ethernet MTU with
/// IPv6 + UDP headers, sealed (the AEAD header and tag, `SEALED_OVERHEAD`)
/// included.
pub const MAX_DATAGRAM: usize = 1400;

/// Largest encoded frame accepted (8 MiB). A 4K keyframe at 80 Mbit/s is
/// about 1 MB; the bound keeps a spoofed header from making the receiver
/// allocate gigabytes.
pub const MAX_FRAME_LEN: u32 = 8 * 1024 * 1024;

/// Largest FEC group (data + recovery shards).
pub const MAX_GROUP_SHARDS: u32 = 1024;

/// Default shard size: largest even payload whose video packet still fits
/// a datagram once sealed ([`MAX_PLAIN`]).
pub const DEFAULT_SHARD_SIZE: usize = (MAX_PLAIN - VideoHeader::LEN) & !1;

const _: () = assert!(DEFAULT_SHARD_SIZE.is_multiple_of(2));
const _: () = assert!(VideoHeader::LEN + DEFAULT_SHARD_SIZE <= MAX_PLAIN);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Video = 1,
    Feedback = 2,
    ClockPing = 3,
    ClockPong = 4,
    Hello = 5,
    HelloAck = 6,
    Bye = 7,
    Cursor = 8,
    CursorShape = 9,
    Input = 10,
    InputAck = 11,
    Audio = 12,
    Handshake = 13,
    Sealed = 14,
    Pair = 15,
    Reject = 16,
    Discover = 17,
    Announce = 18,
    Monitors = 19,
    SelectMonitor = 20,
    KeyframeRequest = 21,
    Nack = 22,
    Rumble = 23,
    Clipboard = 24,
    ClipboardAck = 25,
    HostAddress = 26,
    FileOffer = 27,
    FileChunk = 28,
    FileAck = 29,
    FileCancel = 30,
}

impl Kind {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Kind::Video,
            2 => Kind::Feedback,
            3 => Kind::ClockPing,
            4 => Kind::ClockPong,
            5 => Kind::Hello,
            6 => Kind::HelloAck,
            7 => Kind::Bye,
            8 => Kind::Cursor,
            9 => Kind::CursorShape,
            10 => Kind::Input,
            11 => Kind::InputAck,
            12 => Kind::Audio,
            13 => Kind::Handshake,
            14 => Kind::Sealed,
            15 => Kind::Pair,
            16 => Kind::Reject,
            17 => Kind::Discover,
            18 => Kind::Announce,
            19 => Kind::Monitors,
            20 => Kind::SelectMonitor,
            21 => Kind::KeyframeRequest,
            22 => Kind::Nack,
            23 => Kind::Rumble,
            24 => Kind::Clipboard,
            25 => Kind::ClipboardAck,
            26 => Kind::HostAddress,
            27 => Kind::FileOffer,
            28 => Kind::FileChunk,
            29 => Kind::FileAck,
            30 => Kind::FileCancel,
            _ => return None,
        })
    }

    /// The prefix flag bits this kind gives a meaning; a packet with any
    /// other bit set is refused, the same for every kind. Hello (the codec
    /// set), Pair (the step) and Monitors (the count) use the whole byte
    /// and check it themselves.
    fn known_flags(self) -> u8 {
        match self {
            Kind::Video => FLAG_KEYFRAME | FLAG_RETRANSMIT,
            Kind::Feedback => FLAG_REQUEST_KEYFRAME | FLAG_REQUEST_CURSOR,
            Kind::Cursor => FLAG_CURSOR_VISIBLE | FLAG_CURSOR_HOTSPOT,
            Kind::Handshake => FLAG_REPLY,
            Kind::Announce => FLAG_PAIRING | FLAG_BUSY,
            Kind::KeyframeRequest => FLAG_HAS_FRAME,
            Kind::FileOffer => files::FLAG_PICTURE,
            // Later hosts may say more: what this client does not know, it
            // ignores instead of refusing the session.
            Kind::HelloAck => 0xFF,
            Kind::Hello | Kind::Pair | Kind::Monitors => 0xFF,
            Kind::ClockPing
            | Kind::ClockPong
            | Kind::Bye
            | Kind::CursorShape
            | Kind::Input
            | Kind::InputAck
            | Kind::Audio
            | Kind::Sealed
            | Kind::Reject
            | Kind::Discover
            | Kind::SelectMonitor
            | Kind::Nack
            | Kind::Rumble
            | Kind::Clipboard
            | Kind::ClipboardAck
            | Kind::HostAddress
            | Kind::FileChunk
            | Kind::FileAck
            | Kind::FileCancel => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum DecodeError {
    #[error("datagram too short")]
    Truncated,
    #[error("bad magic byte")]
    BadMagic,
    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u8),
    #[error("unknown packet kind {0}")]
    UnknownKind(u8),
    #[error("invalid field: {0}")]
    Invalid(&'static str),
}

/// Header of one video shard. The shard bytes follow directly.
///
/// Frame ids start at 0 in every session and increase by one per frame
/// (wrapping), so gaps tell the receiver how many frames it missed.
///
/// A frame of `frame_len` bytes is split into `group_count` FEC groups.
/// Group `group_index` covers the bytes starting at `group_offset` and is
/// carried by `data_shards` data shards plus `recovery_shards`
/// Reed-Solomon recovery shards, all of the same (even) size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoHeader {
    pub keyframe: bool,
    /// Sent again on the client's request ([`Nack`]): not counted as a
    /// packet that arrived the first time.
    pub retransmit: bool,
    pub session_id: u32,
    pub frame_id: u32,
    pub frame_len: u32,
    /// Host clock, microseconds: when the frame was captured.
    pub capture_us: u64,
    /// Microseconds after `capture_us` at which the captured frame was ready.
    pub capture_ready_delta_us: u32,
    /// Microseconds after `capture_us` at which encoding finished.
    pub encoded_delta_us: u32,
    pub group_offset: u32,
    pub group_index: u16,
    pub group_count: u16,
    pub shard_index: u16,
    pub data_shards: u16,
    pub recovery_shards: u16,
    pub slice_index: u8,
    pub slice_count: u8,
}

const FLAG_KEYFRAME: u8 = 0x01;
const FLAG_RETRANSMIT: u8 = 0x02;
const FLAG_REQUEST_KEYFRAME: u8 = 0x01;
const FLAG_REQUEST_CURSOR: u8 = 0x02;

impl VideoHeader {
    pub const LEN: usize = PREFIX_LEN + 44;

    /// Writes the header into `buf[..Self::LEN]`.
    pub fn write(&self, buf: &mut [u8]) {
        let flags = if self.keyframe { FLAG_KEYFRAME } else { 0 }
            | if self.retransmit { FLAG_RETRANSMIT } else { 0 };
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::Video, flags);
        w.u32(self.session_id);
        w.u32(self.frame_id);
        w.u32(self.frame_len);
        w.u64(self.capture_us);
        w.u32(self.capture_ready_delta_us);
        w.u32(self.encoded_delta_us);
        w.u32(self.group_offset);
        w.u16(self.group_index);
        w.u16(self.group_count);
        w.u16(self.shard_index);
        w.u16(self.data_shards);
        w.u16(self.recovery_shards);
        w.u8(self.slice_index);
        w.u8(self.slice_count);
    }

    /// Marks an encoded video packet a retransmission, in place (its
    /// flags); `false` for anything else.
    pub fn mark_retransmit(packet: &mut [u8]) -> bool {
        let video = packet.len() >= Self::LEN && packet[..3] == [MAGIC, VERSION, Kind::Video as u8];
        if video {
            packet[3] |= FLAG_RETRANSMIT;
        }
        video
    }

    fn read(flags: u8, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let h = VideoHeader {
            keyframe: flags & FLAG_KEYFRAME != 0,
            retransmit: flags & FLAG_RETRANSMIT != 0,
            session_id: r.u32()?,
            frame_id: r.u32()?,
            frame_len: r.u32()?,
            capture_us: r.u64()?,
            capture_ready_delta_us: r.u32()?,
            encoded_delta_us: r.u32()?,
            group_offset: r.u32()?,
            group_index: r.u16()?,
            group_count: r.u16()?,
            shard_index: r.u16()?,
            data_shards: r.u16()?,
            recovery_shards: r.u16()?,
            slice_index: r.u8()?,
            slice_count: r.u8()?,
        };
        h.validate()?;
        Ok(h)
    }

    fn validate(&self) -> Result<(), DecodeError> {
        use DecodeError::Invalid;
        if self.frame_len == 0 {
            return Err(Invalid("frame_len is zero"));
        }
        if self.frame_len > MAX_FRAME_LEN {
            return Err(Invalid("frame too large"));
        }
        if u32::from(self.data_shards) + u32::from(self.recovery_shards) > MAX_GROUP_SHARDS {
            return Err(Invalid("FEC group too large"));
        }
        if self.group_count == 0 || self.group_index >= self.group_count {
            return Err(Invalid("group_index out of range"));
        }
        if self.group_offset >= self.frame_len {
            return Err(Invalid("group_offset beyond frame"));
        }
        if self.data_shards == 0 {
            return Err(Invalid("no data shards"));
        }
        if u32::from(self.shard_index)
            >= u32::from(self.data_shards) + u32::from(self.recovery_shards)
        {
            return Err(Invalid("shard_index out of range"));
        }
        if self.slice_count == 0 || self.slice_index >= self.slice_count {
            return Err(Invalid("slice_index out of range"));
        }
        Ok(())
    }

    pub fn is_recovery(&self) -> bool {
        self.shard_index >= self.data_shards
    }
}

/// Periodic receiver report, client → host. Counters cover the interval
/// since the previous report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Feedback {
    pub session_id: u32,
    pub request_keyframe: bool,
    /// The client lacks the current pointer image: send it now.
    pub request_cursor: bool,
    pub highest_frame_id: u32,
    pub frames_completed: u32,
    pub frames_dropped: u32,
    pub packets_received: u32,
    pub packets_lost: u32,
    pub packets_recovered: u32,
    /// How long the interval's frames waited in queues on the way, µs:
    /// their first packet's one-way delay above the lowest of the last
    /// seconds. Grows before packets are lost.
    pub queue_delay_us: u32,
    /// Packets that arrived marked CE (a router's "congestion" instead of
    /// a drop, ECN).
    pub ce_packets: u32,
    /// The highest rate a frame's back-to-back packets arrived at, kbit/s
    /// (0: none measured): what the path carries.
    pub delivery_kbps: u32,
}

impl Feedback {
    pub const LEN: usize = PREFIX_LEN + 40;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut flags = 0;
        if self.request_keyframe {
            flags |= FLAG_REQUEST_KEYFRAME;
        }
        if self.request_cursor {
            flags |= FLAG_REQUEST_CURSOR;
        }
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::Feedback, flags);
        w.u32(self.session_id);
        w.u32(self.highest_frame_id);
        w.u32(self.frames_completed);
        w.u32(self.frames_dropped);
        w.u32(self.packets_received);
        w.u32(self.packets_lost);
        w.u32(self.packets_recovered);
        w.u32(self.queue_delay_us);
        w.u32(self.ce_packets);
        w.u32(self.delivery_kbps);
        Self::LEN
    }

    fn read(flags: u8, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Feedback {
            request_keyframe: flags & FLAG_REQUEST_KEYFRAME != 0,
            request_cursor: flags & FLAG_REQUEST_CURSOR != 0,
            session_id: r.u32()?,
            highest_frame_id: r.u32()?,
            frames_completed: r.u32()?,
            frames_dropped: r.u32()?,
            packets_received: r.u32()?,
            packets_lost: r.u32()?,
            packets_recovered: r.u32()?,
            queue_delay_us: r.u32()?,
            ce_packets: r.u32()?,
            delivery_kbps: r.u32()?,
        })
    }

    /// Fraction of packets lost on the wire in this interval (0.0–1.0).
    pub fn loss_ratio(&self) -> f32 {
        let total = self.packets_received as u64 + self.packets_lost as u64;
        if total == 0 {
            0.0
        } else {
            self.packets_lost as f32 / total as f32
        }
    }
}

/// Clock-sync request, client → host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClockPing {
    pub seq: u32,
    pub client_send_us: u64,
}

impl ClockPing {
    pub const LEN: usize = PREFIX_LEN + 12;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::ClockPing, 0);
        w.u32(self.seq);
        w.u64(self.client_send_us);
        Self::LEN
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(ClockPing {
            seq: r.u32()?,
            client_send_us: r.u64()?,
        })
    }
}

/// Clock-sync reply, host → client.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClockPong {
    pub seq: u32,
    pub client_send_us: u64,
    pub host_recv_us: u64,
    pub host_send_us: u64,
}

impl ClockPong {
    pub const LEN: usize = PREFIX_LEN + 28;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::ClockPong, 0);
        w.u32(self.seq);
        w.u64(self.client_send_us);
        w.u64(self.host_recv_us);
        w.u64(self.host_send_us);
        Self::LEN
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(ClockPong {
            seq: r.u32()?,
            client_send_us: r.u64()?,
            host_recv_us: r.u64()?,
            host_send_us: r.u64()?,
        })
    }
}

/// Session request, client → host. Repeated until a [`HelloAck`] arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hello {
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub bitrate_kbps: u32,
    /// What the client can decode (carried in the prefix flags, which
    /// clients before codec choice left at 0: H.264 only).
    pub codecs: CodecSet,
    /// After a loss, keep the picture going and let the encoder's intra
    /// refresh heal it, instead of waiting for a keyframe (where the host's
    /// encoder can).
    pub refresh: bool,
    /// The codecs of `codecs` the client also decodes in 10 bit (HEVC
    /// Main 10, AV1 Main at 10 bit; H.264 never): a 10-bit or HDR desktop
    /// comes in 10 bit then (D4).
    pub ten_bit: CodecSet,
    /// End another device's session for this one. Without it the host
    /// answers [`RejectReason::Busy`]; it is set only when the user said so,
    /// so hosts that do not know the bit yet still take a usual Hello.
    pub take_over: bool,
}

/// A set of real video codecs, e.g. what a client can decode.
///
/// On the wire (the flags byte of [`Hello`]): bit 7 says the set is
/// listed, bits 0–2 are H.264, HEVC, AV1. Without bit 7 the set is H.264
/// alone, which is what clients before codec choice meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CodecSet(u8);

impl CodecSet {
    const LISTED: u8 = 0x80;
    const KNOWN: u8 = 0b111;

    pub const EMPTY: CodecSet = CodecSet(0);
    pub const H264: CodecSet = CodecSet(1);

    pub fn of(codecs: &[Codec]) -> Self {
        codecs.iter().fold(Self::EMPTY, |s, &c| s.with(c))
    }

    fn bit(codec: Codec) -> u8 {
        match codec {
            Codec::Synthetic => 0,
            Codec::H264 => 1,
            Codec::Hevc => 2,
            Codec::Av1 => 4,
        }
    }

    pub fn with(self, codec: Codec) -> Self {
        CodecSet(self.0 | Self::bit(codec))
    }

    pub fn contains(self, codec: Codec) -> bool {
        let b = Self::bit(codec);
        b != 0 && self.0 & b != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn to_flags(self) -> u8 {
        Self::LISTED | self.0
    }

    pub fn from_flags(flags: u8) -> Result<Self, DecodeError> {
        if flags & Self::LISTED == 0 {
            return if flags == 0 {
                Ok(Self::H264)
            } else {
                Err(DecodeError::Invalid("hello flags without a codec list"))
            };
        }
        let set = flags & !Self::LISTED;
        if set & !Self::KNOWN != 0 {
            return Err(DecodeError::Invalid("unknown codec in hello"));
        }
        Ok(CodecSet(set))
    }

    /// The codecs in both sets.
    pub fn and(self, other: CodecSet) -> Self {
        CodecSet(self.0 & other.0)
    }

    /// The best of `preference` (best first) in this set.
    pub fn best(self, preference: &[Codec]) -> Option<Codec> {
        preference.iter().copied().find(|&c| self.contains(c))
    }
}

impl Default for CodecSet {
    /// H.264 alone: what every client can decode.
    fn default() -> Self {
        Self::H264
    }
}

impl Default for Hello {
    fn default() -> Self {
        Hello {
            width: 0,
            height: 0,
            fps: 0,
            bitrate_kbps: 0,
            codecs: CodecSet::default(),
            refresh: false,
            ten_bit: CodecSet::EMPTY,
            take_over: false,
        }
    }
}

/// The bits of Hello's options byte that carry [`Hello::ten_bit`]: HEVC's
/// and AV1's of a [`CodecSet`].
const HELLO_TEN_BIT: u8 = 0b110;
/// The bit of Hello's options byte for [`Hello::take_over`].
const HELLO_TAKE_OVER: u8 = 0b1000;

impl Hello {
    pub const LEN: usize = PREFIX_LEN + 11;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::Hello, self.codecs.to_flags());
        w.u16(self.width);
        w.u16(self.height);
        w.u16(self.fps);
        w.u32(self.bitrate_kbps);
        let take_over = if self.take_over { HELLO_TAKE_OVER } else { 0 };
        w.u8(u8::from(self.refresh) | (self.ten_bit.0 & HELLO_TEN_BIT) | take_over);
        Self::LEN
    }

    fn read(flags: u8, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let h = Hello {
            width: r.u16()?,
            height: r.u16()?,
            fps: r.u16()?,
            bitrate_kbps: r.u32()?,
            codecs: CodecSet::from_flags(flags)?,
            refresh: false,
            ten_bit: CodecSet::EMPTY,
            take_over: false,
        };
        // Bit 0: refresh; the HEVC and AV1 bits of a codec set: those
        // decoded in 10 bit; bit 3: take over. The others are ignored: a
        // later client may ask for what this host does not know (hosts up
        // to 0.1.9 refuse the whole Hello for them).
        let options = r.u8()?;
        let h = Hello {
            refresh: options & 1 != 0,
            ten_bit: CodecSet(options & HELLO_TEN_BIT).and(h.codecs),
            take_over: options & HELLO_TAKE_OVER != 0,
            ..h
        };
        if h.fps == 0 {
            return Err(DecodeError::Invalid("fps is zero"));
        }
        Ok(h)
    }
}

impl Hello {
    /// The first handshake message's payload: this Hello and the client's
    /// wall clock (ms), so the host can tell a replayed recording (older
    /// than the last accepted) from a new connection.
    pub fn encode_with_time(&self, unix_ms: u64) -> [u8; Hello::LEN + 8] {
        let mut b = [0u8; Hello::LEN + 8];
        self.encode(&mut b);
        b[Hello::LEN..].copy_from_slice(&unix_ms.to_le_bytes());
        b
    }

    pub fn decode_with_time(b: &[u8]) -> Option<(Hello, u64)> {
        if b.len() != Hello::LEN + 8 {
            return None;
        }
        let Ok(Packet::Hello(hello)) = Packet::decode(&b[..Hello::LEN]) else {
            return None;
        };
        let ms = u64::from_le_bytes(b[Hello::LEN..].try_into().ok()?);
        Some((hello, ms))
    }
}

/// Session acceptance, host → client.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HelloAck {
    pub session_id: u32,
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub codec: Codec,
    /// The encoder heals losses by intra refresh (the client asked, and
    /// the host's encoder can): the client keeps decoding after a gap.
    pub refresh: bool,
    /// This device may only watch: the host takes no input from it and
    /// shares no clipboard.
    pub view_only: bool,
}

/// Video codec carried in the session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Codec {
    /// Synthetic test payload (no real video): tests, and hosts without a
    /// hardware encoder.
    #[default]
    Synthetic = 0,
    H264 = 1,
    Hevc = 2,
    Av1 = 3,
}

impl Codec {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0 => Codec::Synthetic,
            1 => Codec::H264,
            2 => Codec::Hevc,
            3 => Codec::Av1,
            _ => return None,
        })
    }
}

impl HelloAck {
    pub const LEN: usize = PREFIX_LEN + 11;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        let flag = |on: bool, bit: u8| if on { bit } else { 0 };
        w.prefix(
            Kind::HelloAck,
            flag(self.refresh, FLAG_ACK_REFRESH) | flag(self.view_only, FLAG_ACK_VIEW_ONLY),
        );
        w.u32(self.session_id);
        w.u16(self.width);
        w.u16(self.height);
        w.u16(self.fps);
        w.u8(self.codec as u8);
        Self::LEN
    }

    fn read(flags: u8, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(HelloAck {
            refresh: flags & FLAG_ACK_REFRESH != 0,
            view_only: flags & FLAG_ACK_VIEW_ONLY != 0,
            session_id: r.u32()?,
            width: r.u16()?,
            height: r.u16()?,
            fps: r.u16()?,
            codec: Codec::from_u8(r.u8()?).ok_or(DecodeError::Invalid("unknown codec"))?,
        })
    }
}

/// Why the host ends a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ByeReason {
    /// The user at the host ended it.
    EndedHere = 1,
    /// Another device took over.
    TakenOver = 2,
    /// The device is not paired any more.
    Unpaired = 3,
    /// The device has other rights now: the next session starts with them.
    AccessChanged = 4,
    /// The stream broke, or the host stops or starts anew.
    Stopped = 5,
}

impl ByeReason {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => ByeReason::EndedHere,
            2 => ByeReason::TakenOver,
            3 => ByeReason::Unpaired,
            4 => ByeReason::AccessChanged,
            5 => ByeReason::Stopped,
            _ => return None,
        })
    }
}

/// Session teardown, either direction. The host says why in one more byte;
/// clients up to 0.1.9 do not read that packet, so it sends one without
/// the reason after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bye {
    pub session_id: u32,
    pub reason: Option<ByeReason>,
}

impl Bye {
    pub const LEN: usize = PREFIX_LEN + 4;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let len = Self::LEN + usize::from(self.reason.is_some());
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::Bye, 0);
        w.u32(self.session_id);
        if let Some(reason) = self.reason {
            w.u8(reason as u8);
        }
        len
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Bye {
            session_id: r.u32()?,
            // One this side does not know: a goodbye all the same.
            reason: if r.is_empty() {
                None
            } else {
                ByeReason::from_u8(r.u8()?)
            },
        })
    }
}

/// Largest cursor image side, in pixels (KMS cursor planes are at most
/// 256×256).
pub const MAX_CURSOR_SIZE: u16 = 256;

/// Bytes of cursor image per [`CursorShape`] packet (the last one may be
/// shorter). Fixed, so the receiver knows which pieces it has.
pub const CURSOR_CHUNK: usize = 1024;

const FLAG_ACK_REFRESH: u8 = 0x01;
const FLAG_ACK_VIEW_ONLY: u8 = 0x02;
const FLAG_CURSOR_VISIBLE: u8 = 0x01;
const FLAG_CURSOR_HOTSPOT: u8 = 0x02;

/// Where the pointer is, host → client, with every captured frame.
///
/// The pointer is not part of the video: it lives on its own hardware
/// plane, and the client draws it on top (later also moved locally for
/// instant feedback).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub session_id: u32,
    pub visible: bool,
    /// Which shape is shown ([`CursorShape::serial`]); 0 = none yet.
    pub shape_serial: u32,
    /// Top-left corner of the cursor image on the captured screen, in
    /// screen pixels; may be negative at the screen edges.
    pub x: i32,
    pub y: i32,
    /// Size of the captured screen, to place the cursor on a scaled video.
    pub screen_width: u16,
    pub screen_height: u16,
    /// Where in the image the pointer is, once the host learnt it: the
    /// client can then show the image as its own pointer (D6).
    pub hotspot: Option<(u16, u16)>,
}

impl Cursor {
    pub const LEN: usize = PREFIX_LEN + 24;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        let mut flags = if self.visible { FLAG_CURSOR_VISIBLE } else { 0 };
        if self.hotspot.is_some() {
            flags |= FLAG_CURSOR_HOTSPOT;
        }
        w.prefix(Kind::Cursor, flags);
        w.u32(self.session_id);
        w.u32(self.shape_serial);
        w.u32(self.x as u32);
        w.u32(self.y as u32);
        w.u16(self.screen_width);
        w.u16(self.screen_height);
        let (hx, hy) = self.hotspot.unwrap_or((0, 0));
        w.u16(hx);
        w.u16(hy);
        Self::LEN
    }

    fn read(flags: u8, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Cursor {
            visible: flags & FLAG_CURSOR_VISIBLE != 0,
            session_id: r.u32()?,
            shape_serial: r.u32()?,
            x: r.u32()? as i32,
            y: r.u32()? as i32,
            screen_width: r.u16()?,
            screen_height: r.u16()?,
            hotspot: {
                let h = (r.u16()?, r.u16()?);
                (flags & FLAG_CURSOR_HOTSPOT != 0).then_some(h)
            },
        })
    }
}

/// A piece of a cursor image, host → client. The image is `width`×`height`
/// pixels, 4 bytes each in DRM `ARGB8888` order (B, G, R, A in memory),
/// premultiplied alpha, rows without padding; this packet carries the bytes
/// from `offset` on (a multiple of [`CURSOR_CHUNK`]). Sent when the shape
/// changes and repeated now and then, so a lost piece heals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorShape {
    pub session_id: u32,
    /// Increases with every new shape; never 0.
    pub serial: u32,
    pub width: u16,
    pub height: u16,
    pub offset: u32,
}

impl CursorShape {
    pub const HEADER_LEN: usize = PREFIX_LEN + 16;

    /// Size of the whole image in bytes.
    pub fn image_len(&self) -> usize {
        usize::from(self.width) * usize::from(self.height) * 4
    }

    /// Writes the header and `data` (at most [`CURSOR_CHUNK`] bytes).
    pub fn encode(&self, data: &[u8], buf: &mut [u8]) -> usize {
        assert!(data.len() <= CURSOR_CHUNK, "cursor chunk too large");
        let len = Self::HEADER_LEN + data.len();
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::CursorShape, 0);
        w.u32(self.session_id);
        w.u32(self.serial);
        w.u16(self.width);
        w.u16(self.height);
        w.u32(self.offset);
        w.bytes(data);
        len
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let s = CursorShape {
            session_id: r.u32()?,
            serial: r.u32()?,
            width: r.u16()?,
            height: r.u16()?,
            offset: r.u32()?,
        };
        if s.serial == 0 {
            return Err(DecodeError::Invalid("cursor shape serial 0"));
        }
        if s.width == 0 || s.height == 0 || s.width > MAX_CURSOR_SIZE || s.height > MAX_CURSOR_SIZE
        {
            return Err(DecodeError::Invalid("cursor size"));
        }
        if !(s.offset as usize).is_multiple_of(CURSOR_CHUNK) || s.offset as usize >= s.image_len() {
            return Err(DecodeError::Invalid("cursor chunk offset"));
        }
        Ok(s)
    }
}

/// Most input events in one [`Packet::Input`].
pub const MAX_INPUT_EVENTS: usize = 64;

/// Highest Linux key code (`KEY_MAX`).
pub const KEY_MAX: u16 = 0x2ff;
/// Mouse buttons are Linux codes `BTN_LEFT` (0x110) to `BTN_TASK` (0x117).
pub const BTN_MOUSE_FIRST: u16 = 0x110;
pub const BTN_MOUSE_LAST: u16 = 0x117;

/// Gamepad buttons are Linux codes `BTN_SOUTH` (0x130) to `BTN_THUMBR`
/// (0x13e), meant by position as in the kernel's gamepad documentation:
/// `BTN_SOUTH` the bottom face button (Xbox A), `BTN_EAST` the right (B),
/// `BTN_NORTH` (0x133) the top (Y), `BTN_WEST` (0x134) the left (X).
pub const BTN_PAD_FIRST: u16 = 0x130;
pub const BTN_PAD_LAST: u16 = 0x13e;
/// A touchpad's click (`BTN_TOUCH`), on pads that have one (DualSense).
pub const BTN_PAD_TOUCHPAD: u16 = 0x14a;
/// Gamepads one session may use.
pub const MAX_PADS: u8 = 4;
/// Fingers a pad's touchpad tells apart.
pub const MAX_TOUCH_FINGERS: u8 = 2;

/// What a gamepad becomes on the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
pub enum PadModel {
    /// An Xbox 360 pad (uinput): buttons, sticks, triggers, rumble.
    Xbox360 = 0,
    /// A DualSense (uhid): also motion sensors and the touchpad.
    DualSense = 1,
}

impl PadModel {
    pub fn from_code(code: u16) -> Option<Self> {
        [PadModel::Xbox360, PadModel::DualSense]
            .into_iter()
            .find(|m| *m as u16 == code)
    }
}

/// A gamepad's motion sensors, in the axes of SDL and the DualSense:
/// x to the right, y up, z towards the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
pub enum PadSensor {
    /// Rotation, 1/16 °/s (±2048 °/s), counter-clockwise positive.
    Gyro = 0,
    /// Acceleration including gravity, 1/8192 g (±4 g).
    Accel = 1,
}

impl PadSensor {
    pub fn from_code(code: u16) -> Option<Self> {
        [PadSensor::Gyro, PadSensor::Accel]
            .into_iter()
            .find(|s| *s as u16 == code)
    }
}

/// A gamepad's axes, with the Linux `ABS_*` codes they travel as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
pub enum PadAxis {
    /// Sticks: -32768..=32767, negative = left / up.
    LeftX = 0x00,
    LeftY = 0x01,
    RightX = 0x03,
    RightY = 0x04,
    /// Triggers: 0..=255 (released..=fully pressed).
    LeftTrigger = 0x02,
    RightTrigger = 0x05,
    /// D-pad: -1, 0, 1 (left/up = -1).
    DpadX = 0x10,
    DpadY = 0x11,
}

impl PadAxis {
    pub const ALL: [PadAxis; 8] = [
        PadAxis::LeftX,
        PadAxis::LeftY,
        PadAxis::RightX,
        PadAxis::RightY,
        PadAxis::LeftTrigger,
        PadAxis::RightTrigger,
        PadAxis::DpadX,
        PadAxis::DpadY,
    ];

    pub fn from_code(code: u16) -> Option<Self> {
        Self::ALL.into_iter().find(|a| *a as u16 == code)
    }

    /// The values the axis takes.
    pub fn range(self) -> std::ops::RangeInclusive<i32> {
        match self {
            PadAxis::LeftTrigger | PadAxis::RightTrigger => 0..=255,
            PadAxis::DpadX | PadAxis::DpadY => -1..=1,
            _ => -32768..=32767,
        }
    }
}

/// One input event from the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    /// Pointer at a position on the streamed screen, 0..=65535 across its
    /// width and height (desktop use).
    MouseAbs { x: u16, y: u16 },
    /// Pointer moved by this many pixels (games with the pointer captured).
    MouseRel { dx: i32, dy: i32 },
    /// Linux button code, `BTN_LEFT` ..= `BTN_TASK`.
    Button { code: u16, pressed: bool },
    /// Wheel, 120 units per notch (Linux hi-res wheel); positive = up/right.
    Scroll { dx: i32, dy: i32 },
    /// Linux key code (`KEY_*`): the physical key, layout-independent.
    Key { code: u16, pressed: bool },
    /// A gamepad button ([`BTN_PAD_FIRST`]..=[`BTN_PAD_LAST`]) of gamepad
    /// `pad` (0..[`MAX_PADS`]).
    PadButton { pad: u8, code: u16, pressed: bool },
    /// A gamepad axis at `value` (in [`PadAxis::range`]).
    PadAxis { pad: u8, axis: PadAxis, value: i32 },
    /// What gamepad `pad` is: sent before its first other event, so the
    /// host makes the right device (without it: an Xbox 360 pad).
    PadModel { pad: u8, model: PadModel },
    /// A motion sensor of gamepad `pad` reads `x`, `y`, `z`.
    PadMotion {
        pad: u8,
        sensor: PadSensor,
        x: i16,
        y: i16,
        z: i16,
    },
    /// Finger `finger` (0..[`MAX_TOUCH_FINGERS`]) on the touchpad of
    /// gamepad `pad`, at 0..=65535 across and down; `down: false` lifts it.
    PadTouch {
        pad: u8,
        finger: u8,
        down: bool,
        x: u16,
        y: u16,
    },
}

const INPUT_EVENT_LEN: usize = 16;
const _: () = assert!(InputHeader::LEN + MAX_INPUT_EVENTS * INPUT_EVENT_LEN <= MAX_DATAGRAM);
const FLAG_PRESSED: u8 = 0x01;

impl InputEvent {
    fn write(&self, seq: u32, w: &mut Writer<'_>) {
        let (kind, flags, code, a, b) = match *self {
            InputEvent::MouseAbs { x, y } => (1, 0, 0, i32::from(x), i32::from(y)),
            InputEvent::MouseRel { dx, dy } => (2, 0, 0, dx, dy),
            InputEvent::Button { code, pressed } => (3, u8::from(pressed), code, 0, 0),
            InputEvent::Scroll { dx, dy } => (4, 0, 0, dx, dy),
            InputEvent::Key { code, pressed } => (5, u8::from(pressed), code, 0, 0),
            InputEvent::PadButton { pad, code, pressed } => {
                (6, u8::from(pressed), code, i32::from(pad), 0)
            }
            InputEvent::PadAxis { pad, axis, value } => (7, 0, axis as u16, i32::from(pad), value),
            InputEvent::PadModel { pad, model } => (8, 0, model as u16, i32::from(pad), 0),
            InputEvent::PadMotion {
                pad,
                sensor,
                x,
                y,
                z,
            } => (
                9,
                0,
                sensor as u16,
                (u32::from(x as u16) | u32::from(y as u16) << 16) as i32,
                (u32::from(z as u16) | u32::from(pad) << 16) as i32,
            ),
            InputEvent::PadTouch {
                pad,
                finger,
                down,
                x,
                y,
            } => (
                10,
                u8::from(down),
                u16::from(finger),
                i32::from(pad),
                (u32::from(x) | u32::from(y) << 16) as i32,
            ),
        };
        w.u32(seq);
        w.u8(kind);
        w.u8(flags);
        w.u16(code);
        w.u32(a as u32);
        w.u32(b as u32);
    }

    fn read(r: &mut Reader<'_>) -> Result<(u32, Self), DecodeError> {
        let seq = r.u32()?;
        let kind = r.u8()?;
        let flags = r.u8()?;
        let code = r.u16()?;
        let a = r.u32()? as i32;
        let b = r.u32()? as i32;
        let pressed = flags & FLAG_PRESSED != 0;
        // Fields a kind does not use must be zero: one meaning per byte
        // sequence (what parses re-encodes to the same bytes).
        let unused_ok = match kind {
            1 | 2 | 4 => flags == 0 && code == 0,
            3 | 5 => flags & !FLAG_PRESSED == 0 && a == 0 && b == 0,
            6 | 10 => flags & !FLAG_PRESSED == 0 && (kind == 10 || b == 0),
            7 | 9 => flags == 0,
            8 => flags == 0 && b == 0,
            _ => true,
        };
        if !unused_ok {
            return Err(DecodeError::Invalid("unused input event field set"));
        }
        let event = match kind {
            1 => InputEvent::MouseAbs {
                x: u16::try_from(a).map_err(|_| DecodeError::Invalid("pointer x"))?,
                y: u16::try_from(b).map_err(|_| DecodeError::Invalid("pointer y"))?,
            },
            2 => InputEvent::MouseRel { dx: a, dy: b },
            3 => InputEvent::Button { code, pressed },
            4 => InputEvent::Scroll { dx: a, dy: b },
            5 => InputEvent::Key { code, pressed },
            6 | 7 | 8 | 10 if !(0..i32::from(MAX_PADS)).contains(&a) => {
                return Err(DecodeError::Invalid("gamepad number"));
            }
            9 if (b as u32) >> 16 >= u32::from(MAX_PADS) => {
                return Err(DecodeError::Invalid("gamepad number"));
            }
            6 => InputEvent::PadButton {
                pad: a as u8,
                code,
                pressed,
            },
            7 => InputEvent::PadAxis {
                pad: a as u8,
                axis: PadAxis::from_code(code).ok_or(DecodeError::Invalid("gamepad axis"))?,
                value: b,
            },
            8 => InputEvent::PadModel {
                pad: a as u8,
                model: PadModel::from_code(code).ok_or(DecodeError::Invalid("gamepad model"))?,
            },
            9 => InputEvent::PadMotion {
                pad: ((b as u32) >> 16) as u8,
                sensor: PadSensor::from_code(code).ok_or(DecodeError::Invalid("gamepad sensor"))?,
                x: a as u16 as i16,
                y: ((a as u32) >> 16) as u16 as i16,
                z: b as u16 as i16,
            },
            10 => InputEvent::PadTouch {
                pad: a as u8,
                finger: u8::try_from(code).map_err(|_| DecodeError::Invalid("finger"))?,
                down: pressed,
                x: b as u16,
                y: ((b as u32) >> 16) as u16,
            },
            _ => return Err(DecodeError::Invalid("unknown input event")),
        };
        event.validate().map_err(DecodeError::Invalid)?;
        Ok((seq, event))
    }

    /// Whether the host accepts this event: codes in their ranges (a key is
    /// no mouse button and the other way round), gamepads and axis values
    /// in range. The parser applies it, and a client checks before it
    /// queues an event: one the host refuses would hold up all after it.
    pub fn validate(&self) -> Result<(), &'static str> {
        let mouse = BTN_MOUSE_FIRST..=BTN_MOUSE_LAST;
        match *self {
            InputEvent::Button { code, .. } if !mouse.contains(&code) => Err("mouse button code"),
            InputEvent::Key { code, .. }
                if !(1..=KEY_MAX).contains(&code) || mouse.contains(&code) =>
            {
                Err("key code")
            }
            InputEvent::PadButton { pad, .. }
            | InputEvent::PadAxis { pad, .. }
            | InputEvent::PadModel { pad, .. }
            | InputEvent::PadMotion { pad, .. }
            | InputEvent::PadTouch { pad, .. }
                if pad >= MAX_PADS =>
            {
                Err("gamepad number")
            }
            InputEvent::PadButton { code, .. }
                if !(BTN_PAD_FIRST..=BTN_PAD_LAST).contains(&code) && code != BTN_PAD_TOUCHPAD =>
            {
                Err("gamepad button code")
            }
            InputEvent::PadTouch { finger, .. } if finger >= MAX_TOUCH_FINGERS => Err("finger"),
            InputEvent::PadAxis { axis, value, .. } if !axis.range().contains(&value) => {
                Err("gamepad axis")
            }
            _ => Ok(()),
        }
    }
}

/// Input events, client → host. Every packet carries all events the host
/// has not acknowledged yet ([`InputAck`]), oldest first, each with its
/// sequence number, so a lost packet costs no key press; the host applies
/// each sequence number once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputHeader {
    pub session_id: u32,
    pub count: u8,
}

impl InputHeader {
    pub const LEN: usize = PREFIX_LEN + 5;

    /// Encodes `events` (at most [`MAX_INPUT_EVENTS`]) into `buf`.
    pub fn encode(session_id: u32, events: &[(u32, InputEvent)], buf: &mut [u8]) -> usize {
        assert!(events.len() <= MAX_INPUT_EVENTS, "too many input events");
        let len = Self::LEN + events.len() * INPUT_EVENT_LEN;
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::Input, 0);
        w.u32(session_id);
        w.u8(events.len() as u8);
        for (seq, e) in events {
            e.write(*seq, &mut w);
        }
        len
    }

    /// The events of a packet that [`Packet::decode`] accepted.
    pub fn events(body: &[u8]) -> impl Iterator<Item = (u32, InputEvent)> + '_ {
        body.as_chunks::<INPUT_EVENT_LEN>()
            .0
            .iter()
            .filter_map(|c| InputEvent::read(&mut Reader::new(c)).ok())
    }

    fn read<'a>(r: &mut Reader<'a>) -> Result<(Self, &'a [u8]), DecodeError> {
        let h = InputHeader {
            session_id: r.u32()?,
            count: r.u8()?,
        };
        if h.count == 0 || usize::from(h.count) > MAX_INPUT_EVENTS {
            return Err(DecodeError::Invalid("input event count"));
        }
        let body = r.take_slice(usize::from(h.count) * INPUT_EVENT_LEN)?;
        // Check every event now, so iterating later cannot fail.
        for c in body.as_chunks::<INPUT_EVENT_LEN>().0 {
            InputEvent::read(&mut Reader::new(c))?;
        }
        if !r.is_empty() {
            return Err(DecodeError::Invalid("trailing bytes after input events"));
        }
        Ok((h, body))
    }
}

/// The highest input sequence number the host has applied, host → client.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputAck {
    pub session_id: u32,
    pub seq: u32,
}

impl InputAck {
    pub const LEN: usize = PREFIX_LEN + 8;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::InputAck, 0);
        w.u32(self.session_id);
        w.u32(self.seq);
        Self::LEN
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(InputAck {
            session_id: r.u32()?,
            seq: r.u32()?,
        })
    }
}

/// Largest encoded audio frame (Opus at up to ~500 kbit/s, 5 ms).
pub const MAX_AUDIO_FRAME: usize = 400;

/// Audio, host → client: Opus frame `seq` and, again, frame `seq - 1`, so
/// one lost packet leaves no gap. Frames are 5 ms; `capture_us` (host
/// clock) is when frame `seq` was played on the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioHeader {
    pub session_id: u32,
    pub seq: u32,
    pub capture_us: u64,
}

impl AudioHeader {
    pub const LEN: usize = PREFIX_LEN + 16;

    /// Header, then `frame` and `previous` (may be empty), each with a
    /// 16-bit length.
    pub fn encode(&self, frame: &[u8], previous: &[u8], buf: &mut [u8]) -> usize {
        assert!(
            !frame.is_empty()
                && frame.len() <= MAX_AUDIO_FRAME
                && previous.len() <= MAX_AUDIO_FRAME,
            "audio frame size"
        );
        let len = Self::LEN + 4 + frame.len() + previous.len();
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::Audio, 0);
        w.u32(self.session_id);
        w.u32(self.seq);
        w.u64(self.capture_us);
        w.u16(frame.len() as u16);
        w.bytes(frame);
        w.u16(previous.len() as u16);
        w.bytes(previous);
        len
    }

    #[allow(clippy::type_complexity)]
    fn read<'a>(r: &mut Reader<'a>) -> Result<(Self, &'a [u8], &'a [u8]), DecodeError> {
        let h = AudioHeader {
            session_id: r.u32()?,
            seq: r.u32()?,
            capture_us: r.u64()?,
        };
        let mut frame = || -> Result<&'a [u8], DecodeError> {
            let n = usize::from(r.u16()?);
            if n > MAX_AUDIO_FRAME {
                return Err(DecodeError::Invalid("audio frame too large"));
            }
            r.take_slice(n)
        };
        let current = frame()?;
        let previous = frame()?;
        if current.is_empty() {
            return Err(DecodeError::Invalid("empty audio frame"));
        }
        if !r.is_empty() {
            return Err(DecodeError::Invalid("trailing bytes after audio"));
        }
        Ok((h, current, previous))
    }
}

/// Largest Noise handshake message carried.
pub const MAX_HANDSHAKE: usize = 1024;
/// Largest pairing message carried.
pub const MAX_PAIR: usize = 256;

/// One step of a Noise handshake (see the `fernsicht-secure` crate):
/// `reply` false for the client's first message, true for the host's
/// answer. The bytes are opaque here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handshake<'a> {
    pub reply: bool,
    pub message: &'a [u8],
}

const FLAG_REPLY: u8 = 0x01;

impl Handshake<'_> {
    pub fn encode(&self, buf: &mut [u8]) -> usize {
        assert!(
            !self.message.is_empty() && self.message.len() <= MAX_HANDSHAKE,
            "handshake size"
        );
        let len = PREFIX_LEN + self.message.len();
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::Handshake, if self.reply { FLAG_REPLY } else { 0 });
        w.bytes(self.message);
        len
    }
}

/// An encrypted packet of a session: `counter` is its nonce; the opened
/// contents are a whole packet of another kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SealedHeader {
    pub session_id: u32,
    pub counter: u64,
}

impl SealedHeader {
    pub const LEN: usize = PREFIX_LEN + 12;

    /// Writes the header; the sealed bytes go right after it.
    pub fn write(&self, buf: &mut [u8]) {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::Sealed, 0);
        w.u32(self.session_id);
        w.u64(self.counter);
    }
}

/// Bytes sealing adds to a packet: header and the 16-byte tag.
pub const SEALED_OVERHEAD: usize = SealedHeader::LEN + 16;
/// Largest packet that still fits a datagram once sealed.
pub const MAX_PLAIN: usize = MAX_DATAGRAM - SEALED_OVERHEAD;

/// One step (1–4) of pairing with a PIN; the bytes are opaque here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair<'a> {
    pub step: u8,
    pub message: &'a [u8],
}

impl Pair<'_> {
    pub fn encode(&self, buf: &mut [u8]) -> usize {
        assert!(
            (1..=4).contains(&self.step)
                && !self.message.is_empty()
                && self.message.len() <= MAX_PAIR,
            "pairing message"
        );
        let len = PREFIX_LEN + self.message.len();
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::Pair, self.step);
        w.bytes(self.message);
        len
    }
}

/// Why the host turned a request down, host → client, unauthenticated: a
/// hint for the user, never trusted for anything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RejectReason {
    /// This client is not paired with the host.
    NotPaired = 1,
    /// The host is not in pairing mode.
    PairingClosed = 2,
    /// Too many wrong PINs: pairing mode was closed.
    TooManyAttempts = 3,
    /// The host could not start a session (no picture, no encoder); its
    /// log says why. Older clients ignore the unknown reason.
    Unavailable = 4,
    /// Another device has a session; a Hello with `take_over` ends it.
    Busy = 5,
}

impl RejectReason {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => RejectReason::NotPaired,
            2 => RejectReason::PairingClosed,
            3 => RejectReason::TooManyAttempts,
            4 => RejectReason::Unavailable,
            5 => RejectReason::Busy,
            _ => return None,
        })
    }

    pub fn encode(self, buf: &mut [u8]) -> usize {
        let len = PREFIX_LEN + 1;
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::Reject, 0);
        w.u8(self as u8);
        len
    }
}

/// "Which hosts are there?", client → broadcast, unauthenticated. Padded
/// to [`Discover::LEN`], longer than any [`Announce`], so answering never
/// sends more than was asked (no use for reflection attacks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Discover {
    /// Echoed in the answer, to tell answers to this question apart.
    pub nonce: u64,
}

impl Discover {
    pub const LEN: usize = 256;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::Discover, 0);
        w.u64(self.nonce);
        w.bytes(&[0; Self::LEN - PREFIX_LEN - 8]);
        Self::LEN
    }
}

/// Longest host name in an [`Announce`].
pub const MAX_ANNOUNCE_NAME: usize = 64;
/// Longest OS and GPU description in an [`Announce`].
pub const MAX_ANNOUNCE_INFO: usize = 48;

/// A host's answer to [`Discover`], unauthenticated: what it says it is.
/// Its key is proven only by the handshake when connecting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Announce<'a> {
    pub nonce: u64,
    /// The host's public key (match it against paired hosts).
    pub key: [u8; 32],
    /// Pairing is open: a PIN is shown on the host.
    pub pairing: bool,
    /// A client is connected.
    pub busy: bool,
    pub name: &'a str,
    /// E.g. "Bazzite".
    pub os: &'a str,
    /// GPU and encoder, e.g. "Radeon RX 7800 XT · H.264".
    pub gpu: &'a str,
}

const FLAG_PAIRING: u8 = 0x01;
const FLAG_BUSY: u8 = 0x02;

/// The longest start of `s` that fits `max` bytes, cut at a character.
pub fn clip(s: &str, max: usize) -> &str {
    let mut n = s.len().min(max);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}

impl Announce<'_> {
    pub const MAX_LEN: usize = PREFIX_LEN + 8 + 32 + 3 + MAX_ANNOUNCE_NAME + 2 * MAX_ANNOUNCE_INFO;

    /// Panics if a text is too long (see [`clip`]) or the name is empty.
    pub fn encode(&self, buf: &mut [u8]) -> usize {
        assert!(
            !self.name.is_empty()
                && self.name.len() <= MAX_ANNOUNCE_NAME
                && self.os.len() <= MAX_ANNOUNCE_INFO
                && self.gpu.len() <= MAX_ANNOUNCE_INFO,
            "announce texts"
        );
        let len = PREFIX_LEN + 8 + 32 + 3 + self.name.len() + self.os.len() + self.gpu.len();
        let mut w = Writer::new(&mut buf[..len]);
        let flags =
            if self.pairing { FLAG_PAIRING } else { 0 } | if self.busy { FLAG_BUSY } else { 0 };
        w.prefix(Kind::Announce, flags);
        w.u64(self.nonce);
        w.bytes(&self.key);
        for s in [self.name, self.os, self.gpu] {
            w.u8(s.len() as u8);
            w.bytes(s.as_bytes());
        }
        len
    }
}

const _: () = assert!(Announce::MAX_LEN < Discover::LEN);

fn read_text<'a>(r: &mut Reader<'a>, max: usize) -> Result<&'a str, DecodeError> {
    let n = usize::from(r.u8()?);
    if n > max {
        return Err(DecodeError::Invalid("announce text too long"));
    }
    std::str::from_utf8(r.take_slice(n)?).map_err(|_| DecodeError::Invalid("announce text"))
}

/// Most monitors a host lists.
pub const MAX_MONITORS: usize = 8;
/// Longest monitor (connector) name, e.g. `HDMI-A-1`.
pub const MAX_MONITOR_NAME: usize = 16;

/// One of the host's monitors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor<'a> {
    /// Connector name, e.g. `DP-1`.
    pub name: &'a str,
    pub width: u16,
    pub height: u16,
}

/// The host's monitors and which one the session shows, host → client.
/// Sent when the session starts and after every switch. Entries are
/// checked when the packet is parsed; iterate with [`Monitors::iter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitors<'a> {
    pub session_id: u32,
    /// Index of the monitor shown.
    pub current: u8,
    count: u8,
    entries: &'a [u8],
}

impl<'a> Monitors<'a> {
    /// Encodes the list; panics on more than [`MAX_MONITORS`] monitors, an
    /// empty or too long name, or `current` out of range.
    pub fn encode(session_id: u32, current: u8, monitors: &[Monitor<'_>], buf: &mut [u8]) -> usize {
        assert!(
            !monitors.is_empty()
                && monitors.len() <= MAX_MONITORS
                && usize::from(current) < monitors.len()
                && monitors
                    .iter()
                    .all(|m| !m.name.is_empty() && m.name.len() <= MAX_MONITOR_NAME),
            "monitor list out of range"
        );
        let len = PREFIX_LEN + 5 + monitors.iter().map(|m| 1 + m.name.len() + 4).sum::<usize>();
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::Monitors, monitors.len() as u8);
        w.u32(session_id);
        w.u8(current);
        for m in monitors {
            w.u8(m.name.len() as u8);
            w.bytes(m.name.as_bytes());
            w.u16(m.width);
            w.u16(m.height);
        }
        len
    }

    fn read(count: u8, mut r: Reader<'a>) -> Result<Self, DecodeError> {
        let session_id = r.u32()?;
        let current = r.u8()?;
        let entries = r.rest();
        if count == 0 || usize::from(count) > MAX_MONITORS || current >= count {
            return Err(DecodeError::Invalid("monitor count"));
        }
        let m = Monitors {
            session_id,
            current,
            count,
            entries,
        };
        // Walk the entries once: what iter() later trusts.
        let mut e = Reader::new(entries);
        for _ in 0..count {
            read_monitor(&mut e)?;
        }
        if !e.is_empty() {
            return Err(DecodeError::Invalid("trailing bytes after monitors"));
        }
        Ok(m)
    }

    pub fn len(&self) -> usize {
        usize::from(self.count)
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = Monitor<'a>> + 'a {
        let mut r = Reader::new(self.entries);
        (0..self.count).map(move |_| read_monitor(&mut r).expect("checked when parsed"))
    }
}

fn read_monitor<'a>(r: &mut Reader<'a>) -> Result<Monitor<'a>, DecodeError> {
    let n = usize::from(r.u8()?);
    if n == 0 || n > MAX_MONITOR_NAME {
        return Err(DecodeError::Invalid("monitor name length"));
    }
    let name =
        std::str::from_utf8(r.take_slice(n)?).map_err(|_| DecodeError::Invalid("monitor name"))?;
    Ok(Monitor {
        name,
        width: r.u16()?,
        height: r.u16()?,
    })
}

/// Show another monitor, client → host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectMonitor {
    pub session_id: u32,
    /// Index in the host's last [`Monitors`] list.
    pub index: u8,
}

impl SelectMonitor {
    pub const LEN: usize = PREFIX_LEN + 5;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::SelectMonitor, 0);
        w.u32(self.session_id);
        w.u8(self.index);
        Self::LEN
    }

    fn read(flags: u8, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let m = SelectMonitor {
            session_id: r.u32()?,
            index: r.u8()?,
        };
        if flags != 0 || usize::from(m.index) >= MAX_MONITORS {
            return Err(DecodeError::Invalid("select monitor"));
        }
        Ok(m)
    }
}

/// Bytes of clipboard text one [`ClipboardChunk`] carries.
pub const CLIPBOARD_CHUNK: usize = 1024;

/// The longest clipboard text that goes across.
pub const MAX_CLIPBOARD_TEXT: usize = 256 * 1024;

/// A piece of a clipboard text, both ways: text `serial` (newer replaces
/// older) of `total` bytes, these at `offset` (a multiple of
/// [`CLIPBOARD_CHUNK`]). Every piece but the last is a whole chunk; an
/// emptied clipboard is one empty piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardChunk {
    pub session_id: u32,
    pub serial: u32,
    pub total: u32,
    pub offset: u32,
}

impl ClipboardChunk {
    pub const HEADER_LEN: usize = PREFIX_LEN + 16;

    /// Writes the header and `data` (at most [`CLIPBOARD_CHUNK`] bytes).
    pub fn encode(&self, data: &[u8], buf: &mut [u8]) -> usize {
        assert!(data.len() <= CLIPBOARD_CHUNK, "clipboard chunk too large");
        let len = Self::HEADER_LEN + data.len();
        let mut w = Writer::new(&mut buf[..len]);
        w.prefix(Kind::Clipboard, 0);
        w.u32(self.session_id);
        w.u32(self.serial);
        w.u32(self.total);
        w.u32(self.offset);
        w.bytes(data);
        len
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(ClipboardChunk {
            session_id: r.u32()?,
            serial: r.u32()?,
            total: r.u32()?,
            offset: r.u32()?,
        })
    }

    /// Whether `len` bytes at its offset make a piece of its text.
    fn fits(&self, len: usize) -> bool {
        let (total, offset) = (self.total as usize, self.offset as usize);
        total <= MAX_CLIPBOARD_TEXT
            && offset.is_multiple_of(CLIPBOARD_CHUNK)
            && offset <= total
            && len == CLIPBOARD_CHUNK.min(total - offset)
            && (len > 0 || total == 0)
    }
}

/// How much of clipboard text `serial` arrived without gaps (`upto`
/// bytes), both ways: the sender sends again from there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardAck {
    pub session_id: u32,
    pub serial: u32,
    pub upto: u32,
}

impl ClipboardAck {
    pub const LEN: usize = PREFIX_LEN + 12;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::ClipboardAck, 0);
        w.u32(self.session_id);
        w.u32(self.serial);
        w.u32(self.upto);
        Self::LEN
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(ClipboardAck {
            session_id: r.u32()?,
            serial: r.u32()?,
            upto: r.u32()?,
        })
    }
}

/// A gamepad's motors, host → client (D9): what a game on the host plays
/// on the virtual pad `pad`, for the client's pad. `low` is the big,
/// low-frequency motor, `high` the small one (0..65535), for
/// `duration_ms`; all 0 stops them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rumble {
    pub session_id: u32,
    pub pad: u8,
    pub low: u16,
    pub high: u16,
    pub duration_ms: u16,
}

impl Rumble {
    pub const LEN: usize = PREFIX_LEN + 11;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::Rumble, 0);
        w.u32(self.session_id);
        w.u8(self.pad);
        w.u16(self.low);
        w.u16(self.high);
        w.u16(self.duration_ms);
        Self::LEN
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let m = Rumble {
            session_id: r.u32()?,
            pad: r.u8()?,
            low: r.u16()?,
            high: r.u16()?,
            duration_ms: r.u16()?,
        };
        if m.pad >= MAX_PADS {
            return Err(DecodeError::Invalid("rumble pad"));
        }
        Ok(m)
    }
}

/// Where else the host is reached, host → client: its address in a VPN
/// (Tailscale) both may be in. The client keeps it and asks there when the
/// host does not answer in its own network. Sent when the session starts
/// and again now and then (one may get lost).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostAddress {
    pub session_id: u32,
    pub addr: SocketAddrV4,
}

impl HostAddress {
    pub const LEN: usize = PREFIX_LEN + 10;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        w.prefix(Kind::HostAddress, 0);
        w.u32(self.session_id);
        w.bytes(&self.addr.ip().octets());
        w.u16(self.addr.port());
        Self::LEN
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let session_id = r.u32()?;
        let ip = Ipv4Addr::new(r.u8()?, r.u8()?, r.u8()?, r.u8()?);
        let addr = SocketAddrV4::new(ip, r.u16()?);
        if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() || addr.port() == 0 {
            return Err(DecodeError::Invalid("host address"));
        }
        Ok(HostAddress { session_id, addr })
    }
}

/// The client cannot show the stream until a keyframe comes, client → host:
/// sent the moment it sees a gap, and again while none comes. Feedback's
/// keyframe flag says the same at its own pace (and to hosts before this
/// packet).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyframeRequest {
    pub session_id: u32,
    /// The last frame the client completed, `None` before the first: a
    /// keyframe newer than it is on its way.
    pub last_complete: Option<u32>,
    /// The client's round-trip time, µs (0: not measured yet).
    pub rtt_us: u32,
}

const FLAG_HAS_FRAME: u8 = 0x01;

impl KeyframeRequest {
    pub const LEN: usize = PREFIX_LEN + 12;

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let mut w = Writer::new(&mut buf[..Self::LEN]);
        let flags = if self.last_complete.is_some() {
            FLAG_HAS_FRAME
        } else {
            0
        };
        w.prefix(Kind::KeyframeRequest, flags);
        w.u32(self.session_id);
        w.u32(self.last_complete.unwrap_or(0));
        w.u32(self.rtt_us);
        Self::LEN
    }

    fn read(flags: u8, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        if flags & !FLAG_HAS_FRAME != 0 {
            return Err(DecodeError::Invalid("keyframe request flags"));
        }
        let session_id = r.u32()?;
        let frame = r.u32()?;
        Ok(KeyframeRequest {
            session_id,
            last_complete: (flags & FLAG_HAS_FRAME != 0).then_some(frame),
            rtt_us: r.u32()?,
        })
    }
}

/// One shard of a frame: its FEC group and its index in the group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShardRef {
    pub group: u16,
    pub shard: u16,
}

/// Shards a NACK names at most (more missing: the frame waits for FEC or a
/// keyframe).
pub const MAX_NACK_SHARDS: usize = 64;

/// Client → host: shards of a frame that did not arrive and that FEC cannot
/// make up for; the host sends them again (marked `retransmit`). Only worth
/// it where the round trip is short against the frame interval (a LAN).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nack {
    pub session_id: u32,
    pub frame_id: u32,
    count: u8,
    shards: [ShardRef; MAX_NACK_SHARDS],
}

impl Nack {
    /// The first [`MAX_NACK_SHARDS`] of `shards`.
    pub fn new(session_id: u32, frame_id: u32, shards: &[ShardRef]) -> Self {
        let n = shards.len().min(MAX_NACK_SHARDS);
        let mut list = [ShardRef::default(); MAX_NACK_SHARDS];
        list[..n].copy_from_slice(&shards[..n]);
        Nack {
            session_id,
            frame_id,
            count: n as u8,
            shards: list,
        }
    }

    pub fn shards(&self) -> &[ShardRef] {
        &self.shards[..usize::from(self.count)]
    }

    /// Bytes this NACK takes on the wire.
    pub fn len(&self) -> usize {
        PREFIX_LEN + 9 + 4 * usize::from(self.count)
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let n = self.len();
        let mut w = Writer::new(&mut buf[..n]);
        w.prefix(Kind::Nack, 0);
        w.u32(self.session_id);
        w.u32(self.frame_id);
        w.u8(self.count);
        for s in self.shards() {
            w.u16(s.group);
            w.u16(s.shard);
        }
        n
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let session_id = r.u32()?;
        let frame_id = r.u32()?;
        let count = r.u8()?;
        if count == 0 || usize::from(count) > MAX_NACK_SHARDS {
            return Err(DecodeError::Invalid("nack shard count"));
        }
        let mut shards = [ShardRef::default(); MAX_NACK_SHARDS];
        for s in &mut shards[..usize::from(count)] {
            *s = ShardRef {
                group: r.u16()?,
                shard: r.u16()?,
            };
        }
        if !r.is_empty() {
            return Err(DecodeError::Invalid("trailing bytes after nack"));
        }
        Ok(Nack {
            session_id,
            frame_id,
            count,
            shards,
        })
    }
}

/// A parsed datagram. Video payloads borrow from the input buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packet<'a> {
    Video(VideoHeader, &'a [u8]),
    Feedback(Feedback),
    ClockPing(ClockPing),
    ClockPong(ClockPong),
    Hello(Hello),
    HelloAck(HelloAck),
    Bye(Bye),
    Cursor(Cursor),
    /// Header and this piece's bytes.
    CursorShape(CursorShape, &'a [u8]),
    /// Header and the checked events; iterate with [`InputHeader::events`].
    Input(InputHeader, &'a [u8]),
    InputAck(InputAck),
    /// Header, frame `seq`, frame `seq - 1` (may be empty).
    Audio(AudioHeader, &'a [u8], &'a [u8]),
    Handshake(Handshake<'a>),
    /// Header and the sealed bytes (open them with the session's keys).
    Sealed(SealedHeader, &'a [u8]),
    Pair(Pair<'a>),
    Reject(RejectReason),
    Discover(Discover),
    Announce(Announce<'a>),
    Monitors(Monitors<'a>),
    SelectMonitor(SelectMonitor),
    KeyframeRequest(KeyframeRequest),
    Nack(Nack),
    Rumble(Rumble),
    /// A piece of a clipboard text, and its bytes.
    Clipboard(ClipboardChunk, &'a [u8]),
    ClipboardAck(ClipboardAck),
    HostAddress(HostAddress),
    FileOffer(FileOffer<'a>),
    /// A piece of a file, and its bytes.
    FileChunk(FileChunk, &'a [u8]),
    FileAck(FileAck),
    FileCancel(FileCancel),
}

impl<'a> Packet<'a> {
    pub fn decode(buf: &'a [u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(buf);
        if r.u8()? != MAGIC {
            return Err(DecodeError::BadMagic);
        }
        let version = r.u8()?;
        if version != VERSION {
            return Err(DecodeError::UnsupportedVersion(version));
        }
        let kind_byte = r.u8()?;
        let kind = Kind::from_u8(kind_byte).ok_or(DecodeError::UnknownKind(kind_byte))?;
        let flags = r.u8()?;
        if flags & !kind.known_flags() != 0 {
            return Err(DecodeError::Invalid("unknown flags"));
        }
        Ok(match kind {
            Kind::Video => {
                let h = VideoHeader::read(flags, &mut r)?;
                let payload = r.rest();
                if payload.is_empty() || !payload.len().is_multiple_of(2) {
                    return Err(DecodeError::Invalid("shard size must be even and non-zero"));
                }
                Packet::Video(h, payload)
            }
            Kind::Feedback => Packet::Feedback(Feedback::read(flags, &mut r)?),
            Kind::ClockPing => Packet::ClockPing(ClockPing::read(&mut r)?),
            Kind::ClockPong => Packet::ClockPong(ClockPong::read(&mut r)?),
            Kind::Hello => Packet::Hello(Hello::read(flags, &mut r)?),
            Kind::HelloAck => Packet::HelloAck(HelloAck::read(flags, &mut r)?),
            Kind::Bye => Packet::Bye(Bye::read(&mut r)?),
            Kind::Cursor => Packet::Cursor(Cursor::read(flags, &mut r)?),
            Kind::CursorShape => {
                let s = CursorShape::read(&mut r)?;
                let data = r.rest();
                let expected = (s.image_len() - s.offset as usize).min(CURSOR_CHUNK);
                if data.len() != expected {
                    return Err(DecodeError::Invalid("cursor chunk length"));
                }
                Packet::CursorShape(s, data)
            }
            Kind::Input => {
                let (h, body) = InputHeader::read(&mut r)?;
                Packet::Input(h, body)
            }
            Kind::InputAck => Packet::InputAck(InputAck::read(&mut r)?),
            Kind::Audio => {
                let (h, frame, previous) = AudioHeader::read(&mut r)?;
                Packet::Audio(h, frame, previous)
            }
            Kind::Handshake => {
                if flags & !FLAG_REPLY != 0 {
                    return Err(DecodeError::Invalid("handshake flags"));
                }
                let message = r.rest();
                if message.is_empty() || message.len() > MAX_HANDSHAKE {
                    return Err(DecodeError::Invalid("handshake size"));
                }
                Packet::Handshake(Handshake {
                    reply: flags & FLAG_REPLY != 0,
                    message,
                })
            }
            Kind::Sealed => {
                let h = SealedHeader {
                    session_id: r.u32()?,
                    counter: r.u64()?,
                };
                let sealed = r.rest();
                if sealed.len() < 16 {
                    return Err(DecodeError::Invalid("sealed packet too short"));
                }
                Packet::Sealed(h, sealed)
            }
            Kind::Pair => {
                let message = r.rest();
                if !(1..=4).contains(&flags) || message.is_empty() || message.len() > MAX_PAIR {
                    return Err(DecodeError::Invalid("pairing message"));
                }
                Packet::Pair(Pair {
                    step: flags,
                    message,
                })
            }
            Kind::Reject => {
                let reason = RejectReason::from_u8(r.u8()?)
                    .ok_or(DecodeError::Invalid("unknown reject reason"))?;
                if !r.is_empty() {
                    return Err(DecodeError::Invalid("trailing bytes after reject"));
                }
                Packet::Reject(reason)
            }
            Kind::Discover => {
                let nonce = r.u64()?;
                let padding = r.rest();
                if flags != 0
                    || padding.len() != Discover::LEN - PREFIX_LEN - 8
                    || padding.iter().any(|&b| b != 0)
                {
                    return Err(DecodeError::Invalid("discover padding"));
                }
                Packet::Discover(Discover { nonce })
            }
            Kind::Announce => {
                if flags & !(FLAG_PAIRING | FLAG_BUSY) != 0 {
                    return Err(DecodeError::Invalid("announce flags"));
                }
                let nonce = r.u64()?;
                let mut key = [0u8; 32];
                key.copy_from_slice(r.take_slice(32)?);
                let name = read_text(&mut r, MAX_ANNOUNCE_NAME)?;
                let os = read_text(&mut r, MAX_ANNOUNCE_INFO)?;
                let gpu = read_text(&mut r, MAX_ANNOUNCE_INFO)?;
                if name.is_empty() || !r.is_empty() {
                    return Err(DecodeError::Invalid("announce"));
                }
                Packet::Announce(Announce {
                    nonce,
                    key,
                    pairing: flags & FLAG_PAIRING != 0,
                    busy: flags & FLAG_BUSY != 0,
                    name,
                    os,
                    gpu,
                })
            }
            Kind::Monitors => Packet::Monitors(Monitors::read(flags, r)?),
            Kind::SelectMonitor => {
                let m = SelectMonitor::read(flags, &mut r)?;
                if !r.is_empty() {
                    return Err(DecodeError::Invalid("trailing bytes after select monitor"));
                }
                Packet::SelectMonitor(m)
            }
            Kind::Nack => Packet::Nack(Nack::read(&mut r)?),
            Kind::Clipboard => {
                let c = ClipboardChunk::read(&mut r)?;
                let data = r.rest();
                if !c.fits(data.len()) {
                    return Err(DecodeError::Invalid("clipboard chunk"));
                }
                Packet::Clipboard(c, data)
            }
            Kind::ClipboardAck => {
                let a = ClipboardAck::read(&mut r)?;
                if !r.is_empty() || a.upto > MAX_CLIPBOARD_TEXT as u32 {
                    return Err(DecodeError::Invalid("clipboard ack"));
                }
                Packet::ClipboardAck(a)
            }
            Kind::Rumble => {
                let m = Rumble::read(&mut r)?;
                if !r.is_empty() {
                    return Err(DecodeError::Invalid("trailing bytes after rumble"));
                }
                Packet::Rumble(m)
            }
            Kind::FileOffer => Packet::FileOffer(FileOffer::read(flags, r)?),
            Kind::FileChunk => {
                let (c, data) = FileChunk::read(r)?;
                Packet::FileChunk(c, data)
            }
            Kind::FileAck => Packet::FileAck(FileAck::read(r)?),
            Kind::FileCancel => Packet::FileCancel(FileCancel::read(r)?),
            Kind::HostAddress => {
                let a = HostAddress::read(&mut r)?;
                if !r.is_empty() {
                    return Err(DecodeError::Invalid("trailing bytes after host address"));
                }
                Packet::HostAddress(a)
            }
            Kind::KeyframeRequest => {
                let k = KeyframeRequest::read(flags, &mut r)?;
                if !r.is_empty() {
                    return Err(DecodeError::Invalid(
                        "trailing bytes after keyframe request",
                    ));
                }
                Packet::KeyframeRequest(k)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_refuses_flag_bits_it_does_not_know() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let mut packets: Vec<Vec<u8>> = Vec::new();
        let mut add = |n: usize, buf: &[u8]| packets.push(buf[..n].to_vec());
        let n = ClockPing {
            seq: 1,
            client_send_us: 2,
        }
        .encode(&mut buf);
        add(n, &buf);
        let n = Bye {
            session_id: 7,
            reason: None,
        }
        .encode(&mut buf);
        add(n, &buf);
        let n = Cursor {
            session_id: 7,
            visible: true,
            shape_serial: 1,
            x: 3,
            y: 4,
            screen_width: 1920,
            screen_height: 1080,
            hotspot: None,
        }
        .encode(&mut buf);
        add(n, &buf);
        let n = Feedback {
            session_id: 7,
            request_keyframe: true,
            request_cursor: true,
            highest_frame_id: 1,
            frames_completed: 1,
            frames_dropped: 0,
            packets_received: 10,
            packets_lost: 0,
            packets_recovered: 0,
            queue_delay_us: 0,
            ce_packets: 0,
            delivery_kbps: 0,
        }
        .encode(&mut buf);
        add(n, &buf);
        for p in packets {
            assert!(Packet::decode(&p).is_ok(), "valid as sent");
            let mut odd = p.clone();
            odd[3] |= 0x80;
            assert_eq!(
                Packet::decode(&odd).unwrap_err(),
                DecodeError::Invalid("unknown flags"),
                "kind {}",
                p[2]
            );
        }
    }

    fn video_header() -> VideoHeader {
        VideoHeader {
            keyframe: true,
            retransmit: false,
            session_id: 0xDEAD_BEEF,
            frame_id: 42,
            frame_len: 5000,
            capture_us: 123_456_789,
            capture_ready_delta_us: 900,
            encoded_delta_us: 4_100,
            group_offset: 0,
            group_index: 0,
            group_count: 1,
            shard_index: 4,
            data_shards: 4,
            recovery_shards: 2,
            slice_index: 0,
            slice_count: 1,
        }
    }

    #[test]
    fn video_roundtrip() {
        let h = video_header();
        let mut buf = vec![0u8; VideoHeader::LEN + 8];
        h.write(&mut buf);
        buf[VideoHeader::LEN..].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        match Packet::decode(&buf).unwrap() {
            Packet::Video(got, payload) => {
                assert_eq!(got, h);
                assert!(got.is_recovery());
                assert_eq!(payload, &[1, 2, 3, 4, 5, 6, 7, 8]);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn video_rejects_bad_fields() {
        let mut buf = vec![0u8; VideoHeader::LEN + 2];
        let mut h = video_header();
        h.shard_index = 6;
        h.write(&mut buf);
        assert!(matches!(Packet::decode(&buf), Err(DecodeError::Invalid(_))));

        let mut h = video_header();
        h.group_index = 1;
        h.write(&mut buf);
        assert!(matches!(Packet::decode(&buf), Err(DecodeError::Invalid(_))));

        // odd payload
        let mut odd = vec![0u8; VideoHeader::LEN + 3];
        video_header().write(&mut odd);
        assert!(matches!(Packet::decode(&odd), Err(DecodeError::Invalid(_))));
    }

    #[test]
    fn rejects_oversized_frames_and_groups() {
        // Regression (found by cargo-fuzz): a spoofed frame_len of ~4 GB
        // made the receiver allocate the whole frame up front.
        let mut buf = vec![0u8; VideoHeader::LEN + 2];
        let h = VideoHeader {
            frame_len: MAX_FRAME_LEN + 1,
            ..video_header()
        };
        h.write(&mut buf);
        assert_eq!(
            Packet::decode(&buf),
            Err(DecodeError::Invalid("frame too large"))
        );
        let h = VideoHeader {
            data_shards: 1000,
            recovery_shards: 100,
            shard_index: 0,
            ..video_header()
        };
        h.write(&mut buf);
        assert_eq!(
            Packet::decode(&buf),
            Err(DecodeError::Invalid("FEC group too large"))
        );
    }

    #[test]
    fn control_roundtrips() {
        let mut buf = [0u8; MAX_DATAGRAM];

        let fb = Feedback {
            session_id: 7,
            request_keyframe: true,
            request_cursor: true,
            highest_frame_id: 99,
            frames_completed: 60,
            frames_dropped: 1,
            packets_received: 990,
            packets_lost: 10,
            packets_recovered: 9,
            queue_delay_us: 3_500,
            ce_packets: 4,
            delivery_kbps: 412_000,
        };
        let n = fb.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Feedback(fb));
        assert!((fb.loss_ratio() - 0.01).abs() < 1e-6);

        let missing = [
            ShardRef { group: 0, shard: 3 },
            ShardRef { group: 1, shard: 7 },
        ];
        let nack = Nack::new(7, 1234, &missing);
        let n = nack.encode(&mut buf);
        assert_eq!(n, nack.len());
        let Packet::Nack(back) = Packet::decode(&buf[..n]).unwrap() else {
            panic!("not a nack")
        };
        assert_eq!((back.session_id, back.frame_id), (7, 1234));
        assert_eq!(back.shards(), &missing);
        // At most MAX_NACK_SHARDS; none and trailing bytes are refused.
        let many = vec![ShardRef::default(); MAX_NACK_SHARDS + 10];
        assert_eq!(Nack::new(7, 1, &many).shards().len(), MAX_NACK_SHARDS);
        let n = Nack::new(7, 1, &[]).encode(&mut buf);
        assert!(Packet::decode(&buf[..n]).is_err(), "an empty nack");
        let n = nack.encode(&mut buf);
        assert!(Packet::decode(&buf[..n + 2]).is_err(), "trailing bytes");

        let mut h = video_header();
        h.retransmit = true;
        h.write(&mut buf);
        buf[VideoHeader::LEN..VideoHeader::LEN + 2].copy_from_slice(&[1, 2]);
        let Packet::Video(back, _) = Packet::decode(&buf[..VideoHeader::LEN + 2]).unwrap() else {
            panic!("not video")
        };
        assert!(back.retransmit && back.keyframe);
        h.retransmit = false;
        h.write(&mut buf);
        assert!(VideoHeader::mark_retransmit(
            &mut buf[..VideoHeader::LEN + 2]
        ));
        let Packet::Video(back, _) = Packet::decode(&buf[..VideoHeader::LEN + 2]).unwrap() else {
            panic!("not video")
        };
        assert_eq!(
            back,
            VideoHeader {
                retransmit: true,
                ..h
            },
            "only the flag"
        );
        let n = ClockPing {
            seq: 1,
            client_send_us: 2,
        }
        .encode(&mut buf);
        assert!(!VideoHeader::mark_retransmit(&mut buf[..n]), "no video");

        let ping = ClockPing {
            seq: 3,
            client_send_us: 1_000,
        };
        let n = ping.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::ClockPing(ping));

        let pong = ClockPong {
            seq: 3,
            client_send_us: 1_000,
            host_recv_us: 50_000,
            host_send_us: 50_010,
        };
        let n = pong.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::ClockPong(pong));

        let hello = Hello {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 20_000,
            codecs: CodecSet::of(&[Codec::H264, Codec::Hevc]),
            refresh: true,
            ten_bit: CodecSet::EMPTY,
            take_over: false,
        };
        let n = hello.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Hello(hello));

        let ack = HelloAck {
            session_id: 9,
            width: 1920,
            height: 1080,
            fps: 60,
            codec: Codec::H264,
            refresh: true,
            view_only: false,
        };
        let n = ack.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::HelloAck(ack));

        let bye = Bye {
            session_id: 9,
            reason: None,
        };
        let n = bye.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Bye(bye));
    }

    #[test]
    fn cursor_roundtrips() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let c = Cursor {
            session_id: 3,
            visible: true,
            shape_serial: 7,
            x: -12,
            y: 1439,
            screen_width: 2560,
            screen_height: 1440,
            hotspot: None,
        };
        let n = c.encode(&mut buf);
        assert_eq!(n, Cursor::LEN);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Cursor(c));
        // The hotspot, once known, travels with the position.
        let known = Cursor {
            hotspot: Some((4, 9)),
            ..c
        };
        let n = known.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Cursor(known));
        let hidden = Cursor {
            visible: false,
            ..c
        };
        let n = hidden.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Cursor(hidden));
    }

    #[test]
    fn cursor_shape_chunks_roundtrip_and_are_checked() {
        let mut buf = [0u8; MAX_DATAGRAM];
        // 24×24 cursor: 2304 bytes in pieces of 1024, 1024, 256.
        let image: Vec<u8> = (0..24 * 24 * 4).map(|i| i as u8).collect();
        let mut got = vec![0u8; image.len()];
        for (i, chunk) in image.chunks(CURSOR_CHUNK).enumerate() {
            let s = CursorShape {
                session_id: 1,
                serial: 5,
                width: 24,
                height: 24,
                offset: (i * CURSOR_CHUNK) as u32,
            };
            let n = s.encode(chunk, &mut buf);
            assert!(n <= MAX_DATAGRAM);
            let Packet::CursorShape(h, data) = Packet::decode(&buf[..n]).unwrap() else {
                panic!("not a cursor shape")
            };
            assert_eq!(h, s);
            got[h.offset as usize..][..data.len()].copy_from_slice(data);
        }
        assert_eq!(got, image);

        let good = CursorShape {
            session_id: 1,
            serial: 5,
            width: 24,
            height: 24,
            offset: 0,
        };
        let bad = [
            (CursorShape { serial: 0, ..good }, 1024),
            (CursorShape { width: 0, ..good }, 1024),
            (CursorShape { width: 257, ..good }, 1024),
            (
                CursorShape {
                    offset: 100,
                    ..good
                },
                1024,
            ),
            (
                CursorShape {
                    offset: 3072,
                    ..good
                },
                256,
            ),
            (good, 1000),
            (
                CursorShape {
                    offset: 2048,
                    ..good
                },
                1024,
            ),
        ];
        for (s, len) in bad {
            let n = s.encode(&vec![0; len.min(CURSOR_CHUNK)], &mut buf);
            assert!(Packet::decode(&buf[..n]).is_err(), "{s:?} with {len} bytes");
        }
    }

    #[test]
    fn input_roundtrips_in_order() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let events = [
            (7, InputEvent::MouseAbs { x: 0, y: 65535 }),
            (8, InputEvent::MouseRel { dx: -5, dy: 12 }),
            (
                9,
                InputEvent::Button {
                    code: 0x110,
                    pressed: true,
                },
            ),
            (10, InputEvent::Scroll { dx: 0, dy: -240 }),
            (
                11,
                InputEvent::Key {
                    code: 30,
                    pressed: true,
                },
            ),
            (
                12,
                InputEvent::Key {
                    code: 30,
                    pressed: false,
                },
            ),
        ];
        let n = InputHeader::encode(3, &events, &mut buf);
        let Packet::Input(h, body) = Packet::decode(&buf[..n]).unwrap() else {
            panic!("not input")
        };
        assert_eq!((h.session_id, h.count), (3, 6));
        assert_eq!(InputHeader::events(body).collect::<Vec<_>>(), events);

        let ack = InputAck {
            session_id: 3,
            seq: 12,
        };
        let n = ack.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::InputAck(ack));

        let full: Vec<_> = (0..MAX_INPUT_EVENTS as u32)
            .map(|i| (i, InputEvent::MouseRel { dx: 1, dy: 1 }))
            .collect();
        let n = InputHeader::encode(1, &full, &mut buf);
        assert!(n <= MAX_DATAGRAM);
        assert!(Packet::decode(&buf[..n]).is_ok());
    }

    #[test]
    fn audio_roundtrips_with_its_previous_frame() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let h = AudioHeader {
            session_id: 4,
            seq: 77,
            capture_us: 123_456_789,
        };
        let (cur, prev) = ([1u8; 80], [2u8; 81]);
        let n = h.encode(&cur, &prev, &mut buf);
        assert_eq!(
            Packet::decode(&buf[..n]).unwrap(),
            Packet::Audio(h, &cur[..], &prev[..])
        );
        // The first frame has no previous one.
        let n = h.encode(&cur, &[], &mut buf);
        assert_eq!(
            Packet::decode(&buf[..n]).unwrap(),
            Packet::Audio(h, &cur[..], &[][..])
        );
        // Two maximal frames fit a datagram.
        let big = [0u8; MAX_AUDIO_FRAME];
        assert!(h.encode(&big, &big, &mut buf) <= MAX_DATAGRAM);
        // Broken: truncated, trailing, oversized length, empty frame.
        let n = h.encode(&cur, &prev, &mut buf);
        assert!(Packet::decode(&buf[..n - 1]).is_err());
        assert!(Packet::decode(&buf[..n + 1]).is_err());
        let mut huge = buf[..n].to_vec();
        huge[AudioHeader::LEN..AudioHeader::LEN + 2].copy_from_slice(&500u16.to_le_bytes());
        assert!(Packet::decode(&huge).is_err());
        let mut empty = buf[..AudioHeader::LEN].to_vec();
        empty.extend_from_slice(&[0, 0, 0, 0]);
        assert!(Packet::decode(&empty).is_err());
    }

    #[test]
    fn monitor_lists_roundtrip_and_broken_ones_are_rejected() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let list = [
            Monitor {
                name: "DP-2",
                width: 2560,
                height: 1440,
            },
            Monitor {
                name: "HDMI-A-1",
                width: 1920,
                height: 1080,
            },
        ];
        let n = Monitors::encode(7, 1, &list, &mut buf);
        let Packet::Monitors(m) = Packet::decode(&buf[..n]).unwrap() else {
            panic!("not monitors")
        };
        assert_eq!((m.session_id, m.current, m.len()), (7, 1, 2));
        assert_eq!(m.iter().collect::<Vec<_>>(), list);
        // Truncated, trailing, current out of range, count 0, bad name.
        assert!(Packet::decode(&buf[..n - 1]).is_err());
        let mut long = buf;
        long[n] = 9;
        assert!(Packet::decode(&long[..n + 1]).is_err());
        let mut bad = buf;
        bad[8] = 2; // current
        assert!(Packet::decode(&bad[..n]).is_err());
        bad = buf;
        bad[3] = 0; // count
        assert!(Packet::decode(&bad[..n]).is_err());
        bad = buf;
        bad[9] = 0; // first name length
        assert!(Packet::decode(&bad[..n]).is_err());
        bad = buf;
        bad[10] = 0xff; // name not UTF-8
        assert!(Packet::decode(&bad[..n]).is_err());

        let sel = SelectMonitor {
            session_id: 7,
            index: 1,
        };
        let n = sel.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::SelectMonitor(sel)));
        buf[8] = MAX_MONITORS as u8;
        assert!(Packet::decode(&buf[..n]).is_err());
    }

    #[test]
    fn keyframe_request_roundtrip() {
        let mut buf = [0u8; 64];
        for last_complete in [Some(0), Some(u32::MAX), None] {
            let k = KeyframeRequest {
                session_id: 7,
                last_complete,
                rtt_us: 1_250,
            };
            let n = k.encode(&mut buf);
            assert_eq!(n, KeyframeRequest::LEN);
            assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::KeyframeRequest(k)));
        }
        let mut bad = buf;
        bad[3] = 0x02; // unknown flag
        assert!(Packet::decode(&bad[..KeyframeRequest::LEN]).is_err());
        assert!(Packet::decode(&buf[..KeyframeRequest::LEN - 1]).is_err());
        assert!(Packet::decode(&buf[..KeyframeRequest::LEN + 1]).is_err());
    }

    #[test]
    fn codec_sets_on_the_wire() {
        let both = CodecSet::of(&[Codec::H264, Codec::Hevc]);
        assert!(both.contains(Codec::H264) && both.contains(Codec::Hevc));
        assert!(!both.contains(Codec::Av1) && !both.contains(Codec::Synthetic));
        assert_eq!(CodecSet::from_flags(both.to_flags()), Ok(both));
        // Clients before codec choice send 0: H.264 alone.
        assert_eq!(CodecSet::from_flags(0), Ok(CodecSet::H264));
        // A listed empty set (the client decodes nothing real) stays empty.
        assert_eq!(CodecSet::from_flags(0x80), Ok(CodecSet::EMPTY));
        assert!(
            CodecSet::from_flags(0x01).is_err(),
            "bits without the list bit"
        );
        assert!(CodecSet::from_flags(0x88).is_err(), "unknown codec bit");
        let pref = [Codec::Av1, Codec::Hevc, Codec::H264];
        assert_eq!(both.best(&pref), Some(Codec::Hevc));
        assert_eq!(CodecSet::H264.best(&pref), Some(Codec::H264));
        assert_eq!(CodecSet::EMPTY.best(&pref), None);
    }

    #[test]
    fn clipboard_pieces_roundtrip_and_are_checked() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let text = vec![b'x'; 1500];
        let first = ClipboardChunk {
            session_id: 7,
            serial: 3,
            total: 1500,
            offset: 0,
        };
        let n = first.encode(&text[..CLIPBOARD_CHUNK], &mut buf);
        assert!(n <= MAX_DATAGRAM);
        assert_eq!(
            Packet::decode(&buf[..n]),
            Ok(Packet::Clipboard(first, &text[..CLIPBOARD_CHUNK]))
        );
        let last = ClipboardChunk {
            offset: 1024,
            ..first
        };
        let n = last.encode(&text[1024..], &mut buf);
        assert!(Packet::decode(&buf[..n]).is_ok(), "the short last piece");
        let n = last.encode(&text[1024..1100], &mut buf);
        assert!(Packet::decode(&buf[..n]).is_err(), "shorter than its piece");
        let n = ClipboardChunk { offset: 3, ..first }.encode(&text[..1024], &mut buf);
        assert!(Packet::decode(&buf[..n]).is_err(), "off the grid");
        let n = ClipboardChunk {
            total: MAX_CLIPBOARD_TEXT as u32 + 1,
            ..first
        }
        .encode(&text[..1024], &mut buf);
        assert!(Packet::decode(&buf[..n]).is_err(), "too long a text");
        let empty = ClipboardChunk { total: 0, ..first };
        let n = empty.encode(&[], &mut buf);
        assert_eq!(
            Packet::decode(&buf[..n]),
            Ok(Packet::Clipboard(empty, &[][..]))
        );

        let ack = ClipboardAck {
            session_id: 7,
            serial: 3,
            upto: 1024,
        };
        let n = ack.encode(&mut buf);
        assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::ClipboardAck(ack)));
        assert!(Packet::decode(&buf[..n + 1]).is_err(), "trailing bytes");
    }

    #[test]
    fn rumble_roundtrips_for_the_pads_there_are() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let r = Rumble {
            session_id: 7,
            pad: 3,
            low: 0xffff,
            high: 0x1234,
            duration_ms: 300,
        };
        let n = r.encode(&mut buf);
        assert_eq!(n, Rumble::LEN);
        assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::Rumble(r)));
        let n = Rumble { pad: MAX_PADS, ..r }.encode(&mut buf);
        assert!(Packet::decode(&buf[..n]).is_err(), "no such pad");
        let n = r.encode(&mut buf);
        assert!(Packet::decode(&buf[..n + 1]).is_err(), "trailing bytes");
    }

    #[test]
    fn a_host_address_roundtrips_if_it_can_be_one() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let at = |addr: &str| HostAddress {
            session_id: 7,
            addr: addr.parse().unwrap(),
        };
        let a = at("100.101.102.103:47800");
        let n = a.encode(&mut buf);
        assert_eq!(n, HostAddress::LEN);
        assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::HostAddress(a)));
        assert!(Packet::decode(&buf[..n + 1]).is_err(), "trailing bytes");
        for bad in [
            "0.0.0.0:47800",
            "255.255.255.255:1",
            "224.0.0.1:1",
            "100.1.1.1:0",
        ] {
            let n = at(bad).encode(&mut buf);
            assert!(Packet::decode(&buf[..n]).is_err(), "{bad}");
        }
    }

    #[test]
    fn hello_says_which_codecs_come_in_ten_bit() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let hello = Hello {
            fps: 60,
            codecs: CodecSet::of(&[Codec::H264, Codec::Hevc, Codec::Av1]),
            refresh: true,
            ten_bit: CodecSet::of(&[Codec::Hevc]),
            ..Hello::default()
        };
        let n = hello.encode(&mut buf);
        assert_eq!(
            buf[n - 1],
            0b011,
            "refresh and HEVC; no bit older hosts refuse"
        );
        assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::Hello(hello)));
        // H.264 never, and only what is decoded at all.
        buf[n - 1] = 0b111;
        let Ok(Packet::Hello(h)) = Packet::decode(&buf[..n]) else {
            panic!("refused")
        };
        assert_eq!(h.ten_bit, CodecSet::of(&[Codec::Hevc, Codec::Av1]));
        buf[n - 1] = 0b1_0011;
        let same = Packet::Hello(hello);
        assert_eq!(Packet::decode(&buf[..n]), Ok(same), "a later option");
    }

    /// What goes over the wire between two versions: a change here is a
    /// change of the protocol, not only of both ends of this build.
    #[test]
    fn the_first_packets_stay_as_released_peers_know_them() {
        let bytes = |encode: &dyn Fn(&mut [u8]) -> usize| {
            let mut buf = [0u8; MAX_DATAGRAM];
            let n = encode(&mut buf);
            buf[3..n].to_vec()
        };
        let hello = Hello {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 20_000,
            codecs: CodecSet::H264,
            refresh: true,
            ten_bit: CodecSet::EMPTY,
            take_over: false,
        };
        assert_eq!(
            bytes(&|b| hello.encode(b)),
            [0x81, 128, 7, 56, 4, 60, 0, 32, 78, 0, 0, 1]
        );
        let ack = HelloAck {
            session_id: 7,
            width: 1920,
            height: 1080,
            fps: 60,
            codec: Codec::H264,
            refresh: false,
            view_only: true,
        };
        assert_eq!(
            bytes(&|b| ack.encode(b)),
            [2, 7, 0, 0, 0, 128, 7, 56, 4, 60, 0, 1]
        );
        let bye = |reason| Bye {
            session_id: 7,
            reason,
        };
        assert_eq!(bytes(&|b| bye(None).encode(b)), [0, 7, 0, 0, 0]);
        assert_eq!(
            bytes(&|b| bye(Some(ByeReason::TakenOver)).encode(b)),
            [0, 7, 0, 0, 0, 2]
        );
        assert_eq!(bytes(&|b| RejectReason::Busy.encode(b)), [0, 5]);
    }

    #[test]
    fn a_goodbye_says_why_and_a_later_reason_is_a_goodbye_too() {
        let mut buf = [0u8; MAX_DATAGRAM];
        for v in 1..=5 {
            let bye = Bye {
                session_id: 3,
                reason: ByeReason::from_u8(v),
            };
            let n = bye.encode(&mut buf);
            assert_eq!(buf[n - 1], v);
            assert_eq!(Packet::decode(&buf[..n]), Ok(Packet::Bye(bye)));
        }
        buf[Bye::LEN] = 200;
        let unknown = Bye {
            session_id: 3,
            reason: None,
        };
        assert_eq!(Packet::decode(&buf[..=Bye::LEN]), Ok(Packet::Bye(unknown)));
    }

    #[test]
    fn hello_from_a_client_before_codec_choice_means_h264() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let n = Hello {
            width: 1280,
            height: 720,
            fps: 60,
            bitrate_kbps: 0,
            codecs: CodecSet::of(&[Codec::Hevc]),
            refresh: false,
            ten_bit: CodecSet::EMPTY,
            take_over: false,
        }
        .encode(&mut buf);
        buf[3] = 0; // what older clients put in the flags byte
        let Packet::Hello(h) = Packet::decode(&buf[..n]).unwrap() else {
            panic!("not a hello")
        };
        assert_eq!(h.codecs, CodecSet::H264);
    }

    #[test]
    fn hello_with_time_roundtrips() {
        let h = Hello {
            width: 2560,
            height: 1440,
            fps: 60,
            bitrate_kbps: 0,
            codecs: CodecSet::H264,
            refresh: false,
            ten_bit: CodecSet::EMPTY,
            take_over: true,
        };
        let b = h.encode_with_time(1_760_000_000_123);
        assert_eq!(Hello::decode_with_time(&b), Some((h, 1_760_000_000_123)));
        assert_eq!(Hello::decode_with_time(&b[..b.len() - 1]), None);
        let mut bad = b;
        bad[0] = 0;
        assert_eq!(Hello::decode_with_time(&bad), None);
    }

    #[test]
    fn security_packets_roundtrip() {
        let mut buf = [0u8; MAX_DATAGRAM];
        for reply in [false, true] {
            let h = Handshake {
                reply,
                message: &[7u8; 96],
            };
            let n = h.encode(&mut buf);
            assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Handshake(h));
        }
        let s = SealedHeader {
            session_id: 9,
            counter: u64::MAX - 1,
        };
        s.write(&mut buf);
        buf[SealedHeader::LEN..SealedHeader::LEN + 40].fill(3);
        assert_eq!(
            Packet::decode(&buf[..SealedHeader::LEN + 40]).unwrap(),
            Packet::Sealed(s, &[3u8; 40][..])
        );
        assert!(
            Packet::decode(&buf[..SealedHeader::LEN + 15]).is_err(),
            "shorter than a tag"
        );
        for step in 1..=4 {
            let p = Pair {
                step,
                message: &[1, 2, 3],
            };
            let n = p.encode(&mut buf);
            assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Pair(p));
        }
        for r in [
            RejectReason::NotPaired,
            RejectReason::PairingClosed,
            RejectReason::TooManyAttempts,
            RejectReason::Unavailable,
            RejectReason::Busy,
        ] {
            let n = r.encode(&mut buf);
            assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Reject(r));
        }
        // Broken ones.
        assert!(
            Packet::decode(&[MAGIC, VERSION, Kind::Handshake as u8, 0]).is_err(),
            "empty"
        );
        assert!(
            Packet::decode(&[MAGIC, VERSION, Kind::Handshake as u8, 2, 1]).is_err(),
            "flags"
        );
        assert!(
            Packet::decode(&[MAGIC, VERSION, Kind::Pair as u8, 5, 1]).is_err(),
            "step"
        );
        assert!(
            Packet::decode(&[MAGIC, VERSION, Kind::Pair as u8, 0, 1]).is_err(),
            "step 0"
        );
        assert!(Packet::decode(&[MAGIC, VERSION, Kind::Reject as u8, 0, 9]).is_err());
        assert!(Packet::decode(&[MAGIC, VERSION, Kind::Reject as u8, 0, 1, 0]).is_err());
        // Everything sealed fits a datagram.
        assert_eq!(MAX_PLAIN + SEALED_OVERHEAD, MAX_DATAGRAM);
    }

    #[test]
    fn discovery_roundtrips() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let d = Discover { nonce: 0xfeed };
        let n = d.encode(&mut buf);
        assert_eq!(n, Discover::LEN);
        assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Discover(d));
        // Short, long or with something in the padding: not a question.
        assert!(Packet::decode(&buf[..n - 1]).is_err());
        assert!(Packet::decode(&buf[..n + 1]).is_err());
        buf[100] = 1;
        assert!(Packet::decode(&buf[..n]).is_err());

        let name = "ä".repeat(32);
        let longest = "x".repeat(MAX_ANNOUNCE_INFO);
        for (pairing, busy, os, gpu) in [
            (false, false, "", ""),
            (true, false, "Bazzite", "Radeon RX 7800 XT · H.264"),
            (true, true, longest.as_str(), longest.as_str()),
        ] {
            let a = Announce {
                nonce: 7,
                key: [9; 32],
                pairing,
                busy,
                name: &name,
                os,
                gpu,
            };
            let n = a.encode(&mut buf);
            assert!(n <= Announce::MAX_LEN);
            assert_eq!(Packet::decode(&buf[..n]).unwrap(), Packet::Announce(a));
            assert!(Packet::decode(&buf[..n - 1]).is_err());
        }
        // An empty name, bad UTF-8, unknown flags.
        let a = Announce {
            nonce: 1,
            key: [0; 32],
            pairing: false,
            busy: false,
            name: "h",
            os: "",
            gpu: "",
        };
        let n = a.encode(&mut buf);
        let name_at = PREFIX_LEN + 8 + 32;
        let mut bad = buf;
        bad[name_at] = 0;
        bad[name_at + 1] = 0;
        assert!(Packet::decode(&bad[..n - 1]).is_err(), "empty name");
        let mut bad = buf;
        bad[name_at + 1] = 0xff;
        assert!(Packet::decode(&bad[..n]).is_err(), "not UTF-8");
        let mut bad = buf;
        bad[3] = 4;
        assert!(Packet::decode(&bad[..n]).is_err(), "flags");
        let mut bad = buf;
        bad[name_at] = 65;
        assert!(Packet::decode(&bad[..n]).is_err(), "longer than allowed");
    }

    #[test]
    fn clip_cuts_at_characters() {
        assert_eq!(clip("zentrale", 64), "zentrale");
        assert_eq!(clip("zentrale", 4), "zent");
        assert_eq!(clip("äöü", 3), "ä");
        assert_eq!(clip("", 3), "");
    }

    #[test]
    fn bad_input_is_rejected() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let bad = [
            InputEvent::Button {
                code: 0x10f,
                pressed: true,
            },
            InputEvent::Button {
                code: 0x118,
                pressed: true,
            },
            InputEvent::Key {
                code: 0,
                pressed: true,
            },
            InputEvent::Key {
                code: KEY_MAX + 1,
                pressed: true,
            },
            // A mouse button smuggled in as a key.
            InputEvent::Key {
                code: 0x110,
                pressed: true,
            },
        ];
        for e in bad {
            let n = InputHeader::encode(1, &[(1, e)], &mut buf);
            assert!(Packet::decode(&buf[..n]).is_err(), "{e:?}");
        }
        let n = InputHeader::encode(
            1,
            &[(
                1,
                InputEvent::Key {
                    code: 30,
                    pressed: true,
                },
            )],
            &mut buf,
        );
        // Truncated, trailing bytes, zero events, too many, unknown kind.
        assert!(Packet::decode(&buf[..n - 1]).is_err());
        assert!(Packet::decode(&buf[..n + 1]).is_err());
        let mut zero = buf[..n].to_vec();
        zero[8] = 0;
        assert!(Packet::decode(&zero[..InputHeader::LEN]).is_err());
        let mut many = buf[..n].to_vec();
        many[8] = (MAX_INPUT_EVENTS + 1) as u8;
        assert!(Packet::decode(&many).is_err());
        let mut unknown = buf[..n].to_vec();
        unknown[InputHeader::LEN + 4] = 99;
        assert!(Packet::decode(&unknown).is_err());
        // Unused fields set (found by the fuzzer: a button with motion bytes).
        let crash = [
            0xf5, 0x01, 0x0a, 0x00, 0x00, 0xff, 0xff, 0xdf, 0x01, 0x03, 0x00, 0x01, 0x03, 0x04,
            0xfd, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0x03, 0x00, 0x03, 0xf5,
        ];
        assert!(Packet::decode(&crash).is_err());
        let mut flagged = buf[..n].to_vec();
        flagged[InputHeader::LEN + 5] = 0x03; // pressed + an unknown flag
        assert!(Packet::decode(&flagged).is_err());
        // Pointer coordinates beyond 16 bit.
        let mut wide = buf[..n].to_vec();
        wide[InputHeader::LEN + 4] = 1;
        wide[InputHeader::LEN + 8..InputHeader::LEN + 12].copy_from_slice(&70_000u32.to_le_bytes());
        assert!(Packet::decode(&wide).is_err());
    }

    #[test]
    fn gamepads_roundtrip_and_are_checked() {
        let mut buf = [0u8; MAX_DATAGRAM];
        let good = [
            InputEvent::PadButton {
                pad: 0,
                code: BTN_PAD_FIRST,
                pressed: true,
            },
            InputEvent::PadButton {
                pad: 3,
                code: BTN_PAD_LAST,
                pressed: false,
            },
            InputEvent::PadAxis {
                pad: 1,
                axis: PadAxis::LeftY,
                value: -32768,
            },
            InputEvent::PadAxis {
                pad: 2,
                axis: PadAxis::RightTrigger,
                value: 255,
            },
            InputEvent::PadAxis {
                pad: 0,
                axis: PadAxis::DpadX,
                value: -1,
            },
            InputEvent::PadModel {
                pad: 3,
                model: PadModel::DualSense,
            },
            InputEvent::PadMotion {
                pad: 3,
                sensor: PadSensor::Gyro,
                x: -32768,
                y: 32767,
                z: -1,
            },
            InputEvent::PadMotion {
                pad: 0,
                sensor: PadSensor::Accel,
                x: 0,
                y: 8192,
                z: 0,
            },
            InputEvent::PadTouch {
                pad: 1,
                finger: 1,
                down: true,
                x: 65535,
                y: 0,
            },
            InputEvent::PadButton {
                pad: 1,
                code: BTN_PAD_TOUCHPAD,
                pressed: true,
            },
        ];
        let events: Vec<_> = good
            .iter()
            .enumerate()
            .map(|(i, e)| (i as u32, *e))
            .collect();
        let n = InputHeader::encode(1, &events, &mut buf);
        let Ok(Packet::Input(_, body)) = Packet::decode(&buf[..n]) else {
            panic!("did not parse");
        };
        assert_eq!(InputHeader::events(body).collect::<Vec<_>>(), events);
        for bad in [
            InputEvent::PadButton {
                pad: MAX_PADS,
                code: BTN_PAD_FIRST,
                pressed: true,
            },
            InputEvent::PadButton {
                pad: 0,
                code: 0x110,
                pressed: true,
            },
            InputEvent::PadAxis {
                pad: 0,
                axis: PadAxis::LeftTrigger,
                value: 256,
            },
            InputEvent::PadAxis {
                pad: 0,
                axis: PadAxis::DpadY,
                value: 2,
            },
            InputEvent::PadAxis {
                pad: 0,
                axis: PadAxis::RightX,
                value: 40_000,
            },
            InputEvent::PadModel {
                pad: MAX_PADS,
                model: PadModel::DualSense,
            },
            InputEvent::PadMotion {
                pad: MAX_PADS,
                sensor: PadSensor::Gyro,
                x: 0,
                y: 0,
                z: 0,
            },
            InputEvent::PadTouch {
                pad: 0,
                finger: MAX_TOUCH_FINGERS,
                down: true,
                x: 0,
                y: 0,
            },
        ] {
            let n = InputHeader::encode(1, &[(0, bad)], &mut buf);
            assert!(Packet::decode(&buf[..n]).is_err(), "{bad:?}");
        }
        // An axis code that is no gamepad axis.
        let n = InputHeader::encode(
            1,
            &[(
                0,
                InputEvent::PadAxis {
                    pad: 0,
                    axis: PadAxis::LeftX,
                    value: 0,
                },
            )],
            &mut buf,
        );
        buf[InputHeader::LEN + 6] = 0x09;
        assert!(Packet::decode(&buf[..n]).is_err());
        assert_eq!(PadAxis::from_code(0x10), Some(PadAxis::DpadX));
        assert_eq!(PadAxis::from_code(0x06), None);
        // An unknown model or sensor, a motion's pad byte out of range.
        let model = InputEvent::PadModel {
            pad: 0,
            model: PadModel::Xbox360,
        };
        let n = InputHeader::encode(1, &[(0, model)], &mut buf);
        buf[InputHeader::LEN + 6] = 2;
        assert!(Packet::decode(&buf[..n]).is_err(), "model 2");
        let motion = InputEvent::PadMotion {
            pad: 0,
            sensor: PadSensor::Accel,
            x: 1,
            y: 2,
            z: 3,
        };
        let n = InputHeader::encode(1, &[(0, motion)], &mut buf);
        let mut bad = buf;
        bad[InputHeader::LEN + 6] = 2;
        assert!(Packet::decode(&bad[..n]).is_err(), "sensor 2");
        let mut bad = buf;
        bad[InputHeader::LEN + 15] = 1;
        assert!(Packet::decode(&bad[..n]).is_err(), "bits above the pad");
    }

    #[test]
    fn rejects_garbage_prefix() {
        assert_eq!(Packet::decode(&[]), Err(DecodeError::Truncated));
        assert_eq!(Packet::decode(&[0, 1, 1, 0]), Err(DecodeError::BadMagic));
        assert_eq!(
            Packet::decode(&[MAGIC, 9, 1, 0]),
            Err(DecodeError::UnsupportedVersion(9))
        );
        assert_eq!(
            Packet::decode(&[MAGIC, VERSION, 200, 0]),
            Err(DecodeError::UnknownKind(200))
        );
        assert_eq!(
            Packet::decode(&[MAGIC, VERSION, Kind::Feedback as u8, 0, 1]),
            Err(DecodeError::Truncated)
        );
    }

    /// Cheap stand-in for `cargo fuzz`: random and mutated datagrams must
    /// never panic.
    #[test]
    fn decode_never_panics() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut seed = vec![0u8; VideoHeader::LEN + 16];
        video_header().write(&mut seed);
        for _ in 0..50_000 {
            let len = (next() % 96) as usize;
            let mut buf: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            let _ = Packet::decode(&buf);
            // Mutate a valid packet so the deeper validation paths get hit.
            buf.clone_from(&seed);
            let i = (next() as usize) % buf.len();
            buf[i] = next() as u8;
            buf.truncate((next() as usize) % (buf.len() + 1));
            let _ = Packet::decode(&buf);
        }
    }
}
