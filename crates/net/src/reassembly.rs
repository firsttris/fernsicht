//! Datagrams → frames, with FEC recovery. Latest frame wins, except while
//! a frame's missing shards are on their way again (NACK): what follows it
//! cannot be decoded without it and waits that moment
//! ([`Reassembler::next_ready`]).

use fernsicht_proto::{ShardRef, VideoHeader};
use reed_solomon_simd::ReedSolomonDecoder;

use crate::delivery::Arrival;
use crate::fec::MIN_RECOVERY_CAP;
use crate::frame_newer;
use crate::keyframe::RefChain;
use crate::pacer::BURST_BYTES;

/// Frames tracked at once. Older frames are dropped when a newer one
/// completes or when a slot is needed.
pub const MAX_IN_FLIGHT: usize = 8;

/// Largest frame-id gap booked as dropped frames (about 18 min at 60 fps).
pub const MAX_COUNTED_GAP: u32 = 1 << 16;

/// A fully received frame; `data` borrows the reassembler's buffer.
#[derive(Debug)]
pub struct CompletedFrame<'a> {
    pub header: VideoHeader,
    pub data: &'a [u8],
    /// How it arrived: its first packet and the one that completed it
    /// (client clock), and whether some of it was retransmitted (then its
    /// timing says nothing about the path).
    pub arrival: Arrival,
}

/// Receiver counters. [`Reassembler::take_interval`] returns and resets the
/// interval counters for feedback reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReceiverStats {
    pub packets_received: u32,
    pub packets_lost: u32,
    /// Data shards restored from recovery shards.
    pub packets_recovered: u32,
    pub packets_late: u32,
    /// Shards sent again on the client's request (NACK); not counted as
    /// received, so the loss on the wire stays what FEC is sized for.
    pub packets_retransmitted: u32,
    pub frames_completed: u32,
    pub frames_dropped: u32,
    pub highest_frame_id: u32,
}

#[derive(Default)]
struct Group {
    seen: bool,
    data_shards: usize,
    recovery_shards: usize,
    offset: usize,
    have: Vec<bool>,
    data_have: usize,
    total_have: usize,
    done: bool,
    recovery: Vec<u8>,
}

impl Group {
    fn init(&mut self, h: &VideoHeader, shard: usize) {
        self.seen = true;
        self.data_shards = h.data_shards as usize;
        self.recovery_shards = h.recovery_shards as usize;
        self.offset = h.group_offset as usize;
        self.have.clear();
        self.have
            .resize(self.data_shards + self.recovery_shards, false);
        self.data_have = 0;
        self.total_have = 0;
        self.done = false;
        self.recovery.resize(self.recovery_shards * shard, 0);
    }

    fn matches(&self, h: &VideoHeader) -> bool {
        self.data_shards == h.data_shards as usize
            && self.recovery_shards == h.recovery_shards as usize
            && self.offset == h.group_offset as usize
    }
}

#[derive(Default)]
struct FrameSlot {
    active: bool,
    complete: bool,
    header: VideoHeader,
    shard_size: usize,
    buf: Vec<u8>,
    groups: Vec<Group>,
    /// Which data shards of the frame a seen group covers: groups may not
    /// overlap, so all groups' recovery shards together stay within a few
    /// times the frame, whatever the headers claim.
    claimed: Vec<bool>,
    groups_done: usize,
    received: usize,
    first_packet_us: u64,
    /// Client clock: the last packet that arrived for it.
    last_packet_us: u64,
    /// Its missing shards were asked for (once per frame).
    nacked: bool,
    /// Packets already booked as lost when they were asked for.
    lost_booked: usize,
    retransmitted: bool,
    /// Asked for again: until when the frames after it wait (client clock).
    hold_until: Option<u64>,
    /// Complete, and not handed over yet.
    waiting: bool,
    completed_us: u64,
    /// Packets that arrived within the pacer's burst, and when the last of
    /// them did.
    burst: (usize, u64),
}

impl FrameSlot {
    fn reset(&mut self, h: &VideoHeader, shard: usize, now_us: u64) {
        self.active = true;
        self.complete = false;
        self.header = *h;
        self.shard_size = shard;
        let padded = (h.frame_len as usize).div_ceil(shard) * shard;
        self.buf.resize(padded, 0);
        let groups = h.group_count as usize;
        if self.groups.len() < groups {
            self.groups.resize_with(groups, Group::default);
        }
        for g in &mut self.groups[..groups] {
            g.seen = false;
        }
        self.claimed.clear();
        self.claimed.resize(padded / shard, false);
        self.groups_done = 0;
        self.received = 0;
        self.first_packet_us = now_us;
        self.last_packet_us = now_us;
        self.nacked = false;
        self.lost_booked = 0;
        self.retransmitted = h.retransmit;
        self.hold_until = None;
        self.waiting = false;
        self.completed_us = 0;
        self.burst = (0, now_us);
    }

    /// Whether the shard `h` carries arrived already.
    fn has(&self, h: &VideoHeader) -> bool {
        self.groups
            .get(h.group_index as usize)
            .is_some_and(|g| g.seen && g.have.get(h.shard_index as usize) == Some(&true))
    }

    /// Shards that FEC still lacks, data shards each group misses, into
    /// `out`. Groups never seen cannot be named (their size is unknown).
    fn needed(&self, out: &mut Vec<ShardRef>) {
        out.clear();
        for (gi, g) in self.groups[..self.header.group_count as usize]
            .iter()
            .enumerate()
        {
            if !g.seen || g.done || g.total_have >= g.data_shards {
                continue;
            }
            let need = g.data_shards - g.total_have;
            out.extend(
                (0..g.data_shards)
                    .filter(|&i| !g.have[i])
                    .take(need)
                    .map(|i| ShardRef {
                        group: gi as u16,
                        shard: i as u16,
                    }),
            );
        }
    }

    fn matches(&self, h: &VideoHeader, shard: usize) -> bool {
        self.header.frame_len == h.frame_len
            && self.header.group_count == h.group_count
            && self.shard_size == shard
    }

    /// Packets we expected for this frame. Groups never seen are assumed to
    /// look like the largest seen group.
    fn expected_packets(&self) -> usize {
        let groups = &self.groups[..self.header.group_count as usize];
        let typical = groups
            .iter()
            .filter(|g| g.seen)
            .map(|g| g.data_shards + g.recovery_shards)
            .max()
            .unwrap_or(0);
        groups
            .iter()
            .map(|g| {
                if g.seen {
                    g.data_shards + g.recovery_shards
                } else {
                    typical
                }
            })
            .sum()
    }
}

pub struct Reassembler {
    slots: Vec<FrameSlot>,
    decoder: Option<ReedSolomonDecoder>,
    last_completed: Option<u32>,
    chain: RefChain,
    session_id: Option<u32>,
    interval: ReceiverStats,
    total: ReceiverStats,
    /// Packets of the last completed frame: the estimate for frames that
    /// never arrived at all.
    typical_packets: u32,
    /// The shards one NACK names.
    missing: Vec<ShardRef>,
}

impl Default for Reassembler {
    fn default() -> Self {
        Self::new()
    }
}

impl Reassembler {
    pub fn new() -> Self {
        Self {
            slots: (0..MAX_IN_FLIGHT).map(|_| FrameSlot::default()).collect(),
            decoder: None,
            last_completed: None,
            chain: RefChain::default(),
            session_id: None,
            interval: ReceiverStats::default(),
            total: ReceiverStats::default(),
            typical_packets: 0,
            missing: Vec::new(),
        }
    }

    /// The stream heals losses by intra refresh: a lost frame no longer
    /// needs a keyframe (see [`RefChain`]).
    pub fn set_refresh(&mut self, on: bool) {
        self.chain.set_refresh(on);
    }

    /// `true` until a keyframe arrives, and again after a frame was lost
    /// (unless the stream refreshes).
    pub fn needs_keyframe(&self) -> bool {
        self.chain.needs_keyframe()
    }

    /// Hands over the bytes of completed frame `frame_id` by swapping
    /// buffers with `out` (the slot reuses the old one) instead of copying
    /// them. `false` if no slot holds that frame complete.
    pub fn take_completed(&mut self, frame_id: u32, out: &mut Vec<u8>) -> bool {
        let Some(slot) = self
            .slots
            .iter_mut()
            .find(|s| s.active && s.complete && s.header.frame_id == frame_id)
        else {
            return false;
        };
        // A complete slot is never written again; reset() sizes the buffer
        // for its next frame.
        std::mem::swap(&mut slot.buf, out);
        out.truncate(slot.header.frame_len as usize);
        true
    }

    /// The last frame completed, `None` before the first.
    pub fn last_completed(&self) -> Option<u32> {
        self.last_completed
    }

    pub fn totals(&self) -> ReceiverStats {
        self.total
    }

    /// Returns counters since the previous call and resets them.
    pub fn take_interval(&mut self) -> ReceiverStats {
        let mut s = std::mem::take(&mut self.interval);
        s.highest_frame_id = self.total.highest_frame_id;
        s
    }

    fn count(&mut self, f: impl Fn(&mut ReceiverStats)) {
        f(&mut self.interval);
        f(&mut self.total);
    }

    /// Feeds one video datagram (already parsed). Returns the frame that can
    /// go to the decoder now, if this packet brought one. Others may be
    /// ready with it: ask [`Self::next_ready`] until there is none.
    pub fn push(
        &mut self,
        h: &VideoHeader,
        payload: &[u8],
        now_us: u64,
    ) -> Option<CompletedFrame<'_>> {
        match self.session_id {
            Some(id) if id != h.session_id => {
                // New session: forget everything from the old one.
                *self = Self::new();
                self.session_id = Some(h.session_id);
            }
            None => self.session_id = Some(h.session_id),
            _ => {}
        }
        if h.retransmit {
            self.count(|s| s.packets_retransmitted = s.packets_retransmitted.saturating_add(1));
        } else {
            self.count(|s| s.packets_received = s.packets_received.saturating_add(1));
        }
        // Only forward: a late packet does not move it back.
        if self.total.packets_received == 1 || frame_newer(h.frame_id, self.total.highest_frame_id)
        {
            self.total.highest_frame_id = h.frame_id;
        }

        if let Some(last) = self.last_completed
            && !frame_newer(h.frame_id, last)
            && !self.has_slot(h.frame_id)
        {
            self.count(|s| s.packets_late = s.packets_late.saturating_add(1));
            return None;
        }

        let shard = payload.len();
        let idx = self.slot_for(h, shard, now_us)?;
        // A packet first sent, of a frame asked for again before it came:
        // it was late (the sender held up), not lost; its booked loss goes.
        let late = {
            let s = &mut self.slots[idx];
            let late = !h.retransmit && s.lost_booked > 0 && !s.has(h);
            if late {
                s.lost_booked -= 1;
            }
            late
        };
        if late {
            self.count(|s| s.packets_lost = s.packets_lost.saturating_sub(1));
        }
        let slot = &mut self.slots[idx];
        slot.last_packet_us = now_us;
        slot.retransmitted |= h.retransmit;
        if slot.complete {
            // Trailing shard of an already completed frame; still counts as
            // received for loss accounting.
            Self::mark(slot, h);
            return None;
        }
        let gi = h.group_index as usize;
        let shard_idx = h.shard_index as usize;
        {
            let g = &mut slot.groups[gi];
            if !g.seen {
                // The group's data shards must lie inside the frame buffer
                // (else FEC recovery would write past its end) and on shards
                // no other group of the frame has (else a hostile header
                // could make every group claim the whole frame, each with
                // its own recovery buffer). Recovery shards are bounded by
                // the data they protect: a slot holds at most about four
                // times its frame.
                let first = h.group_offset as usize / shard;
                let shards = first..first + h.data_shards as usize;
                let max_recovery = h.data_shards.max(MIN_RECOVERY_CAP as u16);
                if !(h.group_offset as usize).is_multiple_of(shard)
                    || h.recovery_shards > max_recovery
                    || slot
                        .claimed
                        .get(shards.clone())
                        .is_none_or(|c| c.contains(&true))
                {
                    return None;
                }
                slot.claimed[shards].fill(true);
                g.init(h, shard);
            } else if !g.matches(h) {
                return None;
            }
            if g.done || g.have[shard_idx] {
                Self::mark(slot, h);
                return None;
            }
        }
        if !Self::mark(slot, h) {
            return None;
        }
        if slot.received * (shard + VideoHeader::LEN) <= BURST_BYTES {
            slot.burst = (slot.received, now_us);
        }
        let g = &mut slot.groups[gi];
        if shard_idx < g.data_shards {
            let start = g.offset + shard_idx * shard;
            slot.buf
                .get_mut(start..start + shard)?
                .copy_from_slice(payload);
            g.data_have += 1;
        } else {
            let r = shard_idx - g.data_shards;
            g.recovery[r * shard..(r + 1) * shard].copy_from_slice(payload);
        }
        g.total_have += 1;

        if g.total_have < g.data_shards {
            return None;
        }
        let restored = if g.data_have < g.data_shards {
            Self::recover(&mut self.decoder, slot, gi)?
        } else {
            0
        };
        self.count(|s| s.packets_recovered = s.packets_recovered.saturating_add(restored as u32));
        let slot = &mut self.slots[idx];
        slot.groups[gi].done = true;
        slot.groups_done += 1;
        if slot.groups_done < slot.header.group_count as usize {
            return None;
        }
        slot.complete = true;
        slot.waiting = true;
        slot.completed_us = now_us;
        self.next_ready(now_us)
    }

    /// The next complete frame to decode. A frame waits while one before it
    /// was asked for again and may still arrive ([`Self::for_each_missing`]):
    /// without it, it would not decode, and a keyframe takes longer. Not
    /// where that is no use: at a keyframe, in a stream that refreshes, or
    /// when the picture is broken already.
    pub fn next_ready(&mut self, now_us: u64) -> Option<CompletedFrame<'_>> {
        let waiting = |s: &&FrameSlot| s.active && s.waiting;
        let id = |s: &FrameSlot| s.header.frame_id;
        let older = |a: &u32, b: &u32| match frame_newer(*a, *b) {
            true => std::cmp::Ordering::Greater,
            false => std::cmp::Ordering::Less,
        };
        let all = || self.slots.iter().filter(waiting).map(id);
        let keyframe = (self.slots.iter().filter(waiting))
            .filter(|s| s.header.keyframe)
            .map(id)
            .max_by(older);
        let next = keyframe.or_else(|| all().min_by(older))?;
        if keyframe.is_none() && !self.chain.needs_keyframe() && !self.chain.refreshes() {
            let after = self.last_completed.map_or(0, |last| last.wrapping_add(1));
            let gap = next.wrapping_sub(after);
            let coming = |f: u32| {
                self.slots.iter().any(|s| {
                    s.active
                        && id(s) == f
                        && !s.complete
                        && s.hold_until.is_some_and(|t| now_us < t)
                })
            };
            if (1..MAX_IN_FLIGHT as u32).contains(&gap)
                && (0..gap).all(|i| coming(after.wrapping_add(i)))
            {
                return None;
            }
        }
        let idx = self
            .slots
            .iter()
            .position(|s| s.active && s.waiting && id(s) == next)?;
        Some(self.complete(idx))
    }

    /// Marks a shard as received; returns false for duplicates.
    fn mark(slot: &mut FrameSlot, h: &VideoHeader) -> bool {
        let g = &mut slot.groups[h.group_index as usize];
        if !g.seen || !g.matches(h) {
            return false;
        }
        let have = &mut g.have[h.shard_index as usize];
        if *have {
            return false;
        }
        *have = true;
        slot.received += 1;
        true
    }

    fn recover(
        decoder: &mut Option<ReedSolomonDecoder>,
        slot: &mut FrameSlot,
        gi: usize,
    ) -> Option<usize> {
        let shard = slot.shard_size;
        let g = &slot.groups[gi];
        let dec = match decoder {
            Some(d) => {
                d.reset(g.data_shards, g.recovery_shards, shard).ok()?;
                d
            }
            None => decoder
                .insert(ReedSolomonDecoder::new(g.data_shards, g.recovery_shards, shard).ok()?),
        };
        for i in 0..g.data_shards {
            if g.have[i] {
                let start = g.offset + i * shard;
                dec.add_original_shard(i, &slot.buf[start..start + shard])
                    .ok()?;
            }
        }
        for r in 0..g.recovery_shards {
            if g.have[g.data_shards + r] {
                dec.add_recovery_shard(r, &g.recovery[r * shard..(r + 1) * shard])
                    .ok()?;
            }
        }
        let result = dec.decode().ok()?;
        let mut restored = 0;
        for (i, data) in result.restored_original_iter() {
            let start = g.offset + i * shard;
            slot.buf[start..start + shard].copy_from_slice(data);
            restored += 1;
        }
        Some(restored)
    }

    /// Hands slot `idx` over; what is older can no longer be shown.
    fn complete(&mut self, idx: usize) -> CompletedFrame<'_> {
        let frame_id = self.slots[idx].header.frame_id;
        let keyframe = self.slots[idx].header.keyframe;
        let gap = match self.last_completed {
            Some(last) => frame_id.wrapping_sub(last).wrapping_sub(1),
            // Frame ids start at 0 in every session.
            None => frame_id,
        }
        // A jump this large is a resync (or a forged id), not that many
        // lost frames; don't let it swamp the statistics.
        .min(MAX_COUNTED_GAP);
        self.count(|s| {
            s.frames_completed = s.frames_completed.saturating_add(1);
            s.frames_dropped = s.frames_dropped.saturating_add(gap);
        });
        self.chain.accept(frame_id, keyframe);
        self.last_completed = Some(frame_id);

        // Latest frame wins: anything older can no longer be shown.
        let mut retired = 0u32;
        for i in 0..self.slots.len() {
            let s = &mut self.slots[i];
            if i == idx || !s.active || frame_newer(s.header.frame_id, frame_id) {
                continue;
            }
            if !s.complete {
                self.retire(i);
                retired += 1;
            } else if s.waiting {
                s.waiting = false;
                retired += 1;
            }
        }
        // Frames of the gap that never arrived at all lost their packets
        // too (the retired ones booked theirs): counted like the last
        // complete frame, a few frames' worth at most, so a blackout does
        // not read as heavy random loss for FEC.
        let unseen = gap.saturating_sub(retired).min(MAX_IN_FLIGHT as u32);
        let lost = unseen.saturating_mul(self.typical_packets);
        self.count(|s| s.packets_lost = s.packets_lost.saturating_add(lost));
        self.typical_packets = self.slots[idx].expected_packets() as u32;

        let slot = &mut self.slots[idx];
        slot.waiting = false;
        CompletedFrame {
            header: slot.header,
            data: &slot.buf[..slot.header.frame_len as usize],
            arrival: Arrival {
                bytes: slot.received * (slot.shard_size + VideoHeader::LEN),
                packets: slot.received,
                first_us: slot.first_packet_us,
                completed_us: slot.completed_us,
                burst: slot.burst,
                retransmitted: slot.retransmitted,
            },
        }
    }

    /// Frames whose packets went quiet `quiet_us` ago (their sending is
    /// over) and that FEC cannot complete: `ask` gets each one's id and the
    /// shards still needed, once per frame. Their missing
    /// packets are booked as lost now, so FEC goes on sizing for the loss
    /// on the wire however many the NACK brings back. The frames after it
    /// wait for the answer for `hold_us` at most (see [`Self::next_ready`]).
    pub fn for_each_missing(
        &mut self,
        now_us: u64,
        quiet_us: u64,
        hold_us: u64,
        mut ask: impl FnMut(u32, &[ShardRef]),
    ) {
        for i in 0..self.slots.len() {
            let s = &self.slots[i];
            if !s.active
                || s.complete
                || s.nacked
                || now_us.saturating_sub(s.last_packet_us) < quiet_us
            {
                continue;
            }
            let mut missing = std::mem::take(&mut self.missing);
            let slot = &mut self.slots[i];
            slot.nacked = true;
            slot.needed(&mut missing);
            if !missing.is_empty() {
                let lost = slot.expected_packets().saturating_sub(slot.received);
                slot.lost_booked = lost;
                // A group never seen cannot be asked for: nothing to wait for.
                let groups = &slot.groups[..slot.header.group_count as usize];
                slot.hold_until = (groups.iter().all(|g| g.seen)).then_some(now_us + hold_us);
                let frame_id = slot.header.frame_id;
                self.count(|s| s.packets_lost = s.packets_lost.saturating_add(lost as u32));
                ask(frame_id, &missing);
            }
            self.missing = missing;
        }
    }

    /// Frees a slot and books its missing packets as lost.
    fn retire(&mut self, idx: usize) {
        let slot = &mut self.slots[idx];
        let lost = slot
            .expected_packets()
            .saturating_sub(slot.received)
            .saturating_sub(slot.lost_booked) as u32;
        slot.active = false;
        self.count(|s| s.packets_lost = s.packets_lost.saturating_add(lost));
    }

    fn has_slot(&self, frame_id: u32) -> bool {
        self.slots
            .iter()
            .any(|s| s.active && s.header.frame_id == frame_id)
    }

    fn slot_for(&mut self, h: &VideoHeader, shard: usize, now_us: u64) -> Option<usize> {
        if let Some(i) = self
            .slots
            .iter()
            .position(|s| s.active && s.header.frame_id == h.frame_id)
        {
            return self.slots[i].matches(h, shard).then_some(i);
        }
        // Every group carries at least one data shard of this frame.
        let shards_in_frame = (h.frame_len as usize).div_ceil(shard);
        if h.group_count as usize > shards_in_frame {
            return None;
        }
        let idx = match self.slots.iter().position(|s| !s.active) {
            Some(i) => i,
            None => {
                // Evict the oldest frame.
                let oldest = (0..self.slots.len())
                    .min_by(|&a, &b| {
                        let (fa, fb) =
                            (self.slots[a].header.frame_id, self.slots[b].header.frame_id);
                        if frame_newer(fa, fb) {
                            std::cmp::Ordering::Greater
                        } else if fa == fb {
                            std::cmp::Ordering::Equal
                        } else {
                            std::cmp::Ordering::Less
                        }
                    })
                    .unwrap();
                if frame_newer(self.slots[oldest].header.frame_id, h.frame_id) {
                    // Everything tracked is newer than this packet.
                    self.count(|s| s.packets_late = s.packets_late.saturating_add(1));
                    return None;
                }
                self.retire(oldest);
                oldest
            }
        };
        self.slots[idx].reset(h, shard, now_us);
        Some(idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fec::{FecConfig, FrameMeta, Packetizer};
    use crate::loss::LossSim;
    use fernsicht_proto::Packet;

    fn packets(frame_id: u32, frame: &[u8], cfg: FecConfig, keyframe: bool) -> Vec<Vec<u8>> {
        let mut p = Packetizer::new(cfg).unwrap();
        let meta = FrameMeta {
            session_id: 1,
            frame_id,
            keyframe,
            ..FrameMeta::default()
        };
        p.packetize(&meta, frame).unwrap().to_vec()
    }

    fn feed(r: &mut Reassembler, pkt: &[u8]) -> Option<Vec<u8>> {
        let Packet::Video(h, payload) = Packet::decode(pkt).unwrap() else {
            panic!()
        };
        r.push(&h, payload, 0).map(|f| f.data.to_vec())
    }

    /// Pushes `pkt` at `now`: the frame it completed, and whether
    /// retransmissions helped.
    fn at(r: &mut Reassembler, pkt: &[u8], now: u64) -> Option<(Vec<u8>, bool)> {
        let Packet::Video(h, payload) = Packet::decode(pkt).unwrap() else {
            panic!()
        };
        r.push(&h, payload, now)
            .map(|f| (f.data.to_vec(), f.arrival.retransmitted))
    }

    /// `pkt` as the host sends it again on a NACK.
    fn resent(pkt: &[u8]) -> Vec<u8> {
        let Packet::Video(mut h, _) = Packet::decode(pkt).unwrap() else {
            panic!()
        };
        h.retransmit = true;
        let mut out = pkt.to_vec();
        h.write(&mut out);
        out
    }

    /// How long the frames after one asked for again wait, µs.
    const HOLD: u64 = 10_000;

    /// Frame 0 (key) complete, frame 1 without shard 3 and asked for again
    /// at 4000, frames 2 and 3 complete: the reassembler, frame 1's missing
    /// packet and the frames handed over so far.
    fn one_missing(keyframe: u32, refresh: bool) -> (Reassembler, Vec<u8>, Vec<u32>) {
        let mut r = Reassembler::new();
        r.set_refresh(refresh);
        let mut missing = Vec::new();
        let mut out = Vec::new();
        for f in 0..4 {
            let now = 1_000 + u64::from(f) * 1_000;
            let pkts = packets(f, &[f as u8; 2000], no_fec(), f == 0 || f == keyframe);
            for (i, p) in pkts.iter().enumerate() {
                if (f, i) == (1, 3) {
                    missing = p.clone();
                } else if at(&mut r, p, now).is_some() {
                    out.push(r.last_completed().unwrap());
                }
            }
            if f == 1 {
                assert_eq!(asked(&mut r, 4_000).len(), 1);
            }
        }
        (r, missing, out)
    }

    fn ready(r: &mut Reassembler, now: u64) -> Vec<u32> {
        std::iter::from_fn(|| r.next_ready(now).map(|f| f.header.frame_id)).collect()
    }

    #[test]
    fn frames_wait_for_the_one_asked_for_again() {
        let (mut r, missing, out) = one_missing(9, false);
        assert_eq!(out, [0], "2 and 3 would not decode without 1");
        assert!(ready(&mut r, 13_000).is_empty());
        let (data, _) = at(&mut r, &resent(&missing), 13_500).unwrap();
        assert_eq!(data, [1; 2000]);
        assert_eq!(ready(&mut r, 13_500), [2, 3]);
        assert!(!r.needs_keyframe());
        assert_eq!(r.totals().frames_dropped, 0);
    }

    #[test]
    fn nothing_waits_longer_than_it_is_worth() {
        // The answer does not come.
        let (mut r, missing, _) = one_missing(9, false);
        assert_eq!(ready(&mut r, 4_000 + HOLD), [2, 3]);
        assert!(r.needs_keyframe());
        assert_eq!(r.totals().frames_dropped, 1);
        assert_eq!(r.totals().packets_lost, 1);
        assert!(at(&mut r, &resent(&missing), 20_000).is_none(), "too late");
        // A keyframe needs none before it; a stream that refreshes neither.
        assert_eq!(one_missing(3, false).2, [0, 3]);
        assert_eq!(one_missing(9, true).2, [0, 2, 3]);
    }

    fn asked(r: &mut Reassembler, now: u64) -> Vec<(u32, Vec<ShardRef>)> {
        let mut out = Vec::new();
        r.for_each_missing(now, 2_000, HOLD, |f, s| out.push((f, s.to_vec())));
        out
    }

    fn no_fec() -> FecConfig {
        FecConfig {
            shard_size: 100,
            redundancy: 0.0,
            ..FecConfig::default()
        }
    }

    #[test]
    fn missing_shards_are_asked_for_once_and_retransmissions_complete_the_frame() {
        let frame: Vec<u8> = (0..2000).map(|i| i as u8).collect();
        let pkts = packets(0, &frame, no_fec(), true);
        let mut r = Reassembler::new();
        for (i, p) in pkts.iter().enumerate() {
            if i != 3 && i != 11 {
                assert!(at(&mut r, p, 1_000).is_none());
            }
        }
        // Not while packets may still come, then once.
        assert!(asked(&mut r, 2_500).is_empty());
        let shard = |shard| ShardRef { group: 0, shard };
        assert_eq!(asked(&mut r, 3_000), [(0, vec![shard(3), shard(11)])]);
        assert!(asked(&mut r, 9_000).is_empty());
        // Booked as lost when asked for: FEC sizes for the wire's loss.
        let s = r.take_interval();
        assert_eq!((s.packets_received, s.packets_lost), (18, 2));

        assert!(at(&mut r, &resent(&pkts[3]), 4_000).is_none());
        let (data, helped) = at(&mut r, &resent(&pkts[11]), 4_100).unwrap();
        assert_eq!(data, frame);
        assert!(helped);
        let s = r.take_interval();
        assert_eq!(
            (
                s.packets_retransmitted,
                s.packets_received,
                s.packets_lost,
                s.frames_completed,
                s.frames_dropped
            ),
            (2, 0, 0, 1, 0)
        );
    }

    #[test]
    fn what_fec_repairs_is_not_asked_for_nor_booked_twice() {
        // With recovery shards one loss is FEC's: the frame completes.
        let with_fec = FecConfig {
            shard_size: 100,
            ..FecConfig::default()
        };
        let pkts = packets(0, &[7u8; 2000], with_fec, true);
        let mut r = Reassembler::new();
        let done = pkts
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != 5)
            .filter_map(|(_, p)| at(&mut r, p, 1_000))
            .count();
        assert_eq!(done, 1);
        assert!(asked(&mut r, 50_000).is_empty());

        // Frame 0 asks for a shard that never comes; frame 1 completes and
        // retires it: its loss is booked once.
        let mut r = Reassembler::new();
        let one = packets(0, &[1u8; 2000], no_fec(), true);
        for p in &one[1..] {
            at(&mut r, p, 1_000);
        }
        assert_eq!(asked(&mut r, 5_000).len(), 1);
        let two = packets(1, &[2u8; 2000], no_fec(), false);
        for p in &two {
            at(&mut r, p, 6_000);
        }
        let s = r.take_interval();
        assert_eq!((s.packets_lost, s.frames_dropped), (1, 1));

        // A sender held up: the frame is asked for, then its own packets
        // come after all, and a retransmission too. Nothing was lost.
        let mut r = Reassembler::new();
        let late = packets(0, &[3u8; 2000], no_fec(), true);
        for p in &late[..10] {
            at(&mut r, p, 1_000);
        }
        assert!(!asked(&mut r, 5_000).is_empty());
        let done = late[10..]
            .iter()
            .filter_map(|p| at(&mut r, p, 6_000))
            .count();
        assert_eq!(done, 1);
        at(&mut r, &resent(&late[12]), 6_100);
        let s = r.take_interval();
        assert_eq!(
            (s.packets_lost, s.frames_dropped, s.packets_retransmitted),
            (0, 0, 1)
        );
    }

    #[test]
    fn groups_that_claim_the_same_data_are_refused() {
        // A hostile host: an 8 MiB frame of thousands of groups, each
        // claiming the frame's start with full recovery buffers. Only the
        // first may take that data; memory stays a few times the frame.
        let shard = 1352usize;
        let mut r = Reassembler::new();
        let mut h = VideoHeader {
            session_id: 1,
            frame_id: 1,
            frame_len: fernsicht_proto::MAX_FRAME_LEN,
            group_count: 1000,
            data_shards: 512,
            recovery_shards: 512,
            ..VideoHeader::default()
        };
        let payload = vec![0u8; shard];
        for g in 0..1000u16 {
            h.group_index = g;
            h.shard_index = 512; // a recovery shard: allocates the buffer
            r.push(&h, &payload, 0);
        }
        let slot = r.slots.iter().find(|s| s.active).expect("a slot");
        let seen = slot.groups.iter().filter(|g| g.seen).count();
        assert_eq!(seen, 1, "overlapping groups were taken");
        let recovery: usize = slot.groups.iter().map(|g| g.recovery.capacity()).sum();
        assert!(
            recovery <= 4 * slot.buf.len(),
            "{recovery} bytes of recovery buffers"
        );
        // Misaligned groups are refused too.
        h.group_index = 1;
        h.group_offset = 7;
        h.data_shards = 1;
        h.recovery_shards = 1;
        r.push(&h, &payload, 0);
        let slot = r.slots.iter().find(|s| s.active).expect("a slot");
        assert!(!slot.groups[1].seen);
    }

    fn cfg(redundancy: f32) -> FecConfig {
        FecConfig {
            shard_size: 128,
            max_data_per_group: 16,
            redundancy,
            loss: 0.0,
            ..FecConfig::default()
        }
    }

    fn frame(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect()
    }

    #[test]
    fn reassembles_without_loss() {
        let f = frame(5_000, 1);
        let mut r = Reassembler::new();
        let pkts = packets(0, &f, cfg(0.2), true);
        let mut out = None;
        for p in &pkts {
            if let Some(done) = feed(&mut r, p) {
                out = Some(done);
            }
        }
        assert_eq!(out.unwrap(), f);
        assert!(!r.needs_keyframe());
        let s = r.take_interval();
        assert_eq!(s.frames_completed, 1);
        assert_eq!(s.packets_recovered, 0);
    }

    #[test]
    fn a_completed_frame_is_handed_over_without_a_copy() {
        let mut r = Reassembler::new();
        let mut out = Vec::with_capacity(64);
        for (id, len) in [(0u32, 5_000), (1, 300), (2, 9_000)] {
            let f = frame(len, id as u8);
            let pkts = packets(id, &f, cfg(0.2), id == 0);
            for p in &pkts {
                let Packet::Video(h, payload) = Packet::decode(p).unwrap() else {
                    panic!()
                };
                if r.push(&h, payload, 0).is_some() {
                    assert!(r.take_completed(id, &mut out));
                }
            }
            // The frame's bytes, the slot's buffer now; padding cut off.
            assert_eq!(out, f, "frame {id}");
        }
        assert!(!r.take_completed(7, &mut out), "no such frame");
    }

    #[test]
    fn recovers_lost_data_shards() {
        let f = frame(16 * 128, 2); // exactly one group of 16
        let pkts = packets(0, &f, cfg(0.25), true); // 16 data + 4 recovery
        assert_eq!(pkts.len(), 20);
        let mut r = Reassembler::new();
        let mut out = None;
        for (i, p) in pkts.iter().enumerate() {
            if [0, 5, 9, 15].contains(&i) {
                continue;
            }
            if let Some(done) = feed(&mut r, p) {
                out = Some(done);
            }
        }
        assert_eq!(out.unwrap(), f);
        assert_eq!(r.take_interval().packets_recovered, 4);
    }

    #[test]
    fn too_much_loss_drops_frame_and_requests_keyframe() {
        let mut r = Reassembler::new();
        let f0 = frame(1_000, 0);
        for p in &packets(0, &f0, cfg(0.1), true) {
            feed(&mut r, p);
        }
        assert!(!r.needs_keyframe());
        // frame 1: lose two data shards with only one recovery shard
        let f1 = frame(1_000, 1);
        for (i, p) in packets(1, &f1, cfg(0.1), false).iter().enumerate() {
            if i == 0 || i == 1 {
                continue;
            }
            assert!(feed(&mut r, p).is_none());
        }
        // frame 2 completes; frame 1 counts as dropped
        let f2 = frame(1_000, 2);
        let mut out = None;
        for p in &packets(2, &f2, cfg(0.1), false) {
            if let Some(d) = feed(&mut r, p) {
                out = Some(d);
            }
        }
        assert_eq!(out.unwrap(), f2);
        assert!(r.needs_keyframe());
        let s = r.take_interval();
        assert_eq!(s.frames_completed, 2);
        assert_eq!(s.frames_dropped, 1);
        assert_eq!(s.packets_lost, 2);
    }

    #[test]
    fn frames_that_never_arrived_count_their_packets_as_lost() {
        let mut r = Reassembler::new();
        let complete = |r: &mut Reassembler, id: u32| {
            let f = frame(1_000, id as u8);
            let pkts = packets(id, &f, cfg(0.1), id == 0);
            for p in &pkts {
                feed(r, p);
            }
            pkts.len() as u32
        };
        let per_frame = complete(&mut r, 0);
        r.take_interval();
        // Frames 1 and 2 never come; 3 does.
        complete(&mut r, 3);
        let s = r.take_interval();
        assert_eq!(s.frames_dropped, 2);
        assert_eq!(s.packets_lost, 2 * per_frame);
        assert_eq!(s.highest_frame_id, 3);
        // A late packet of an old frame does not move the highest id back.
        let old = packets(1, &frame(1_000, 1), cfg(0.1), false);
        feed(&mut r, &old[0]);
        assert_eq!(r.take_interval().highest_frame_id, 3);
    }

    #[test]
    fn late_packets_of_older_frames_are_ignored() {
        let mut r = Reassembler::new();
        let old = packets(0, &frame(500, 0), cfg(0.0), true);
        let new = packets(1, &frame(500, 1), cfg(0.0), false);
        for p in &new {
            feed(&mut r, p);
        }
        for p in &old {
            assert!(feed(&mut r, p).is_none());
        }
        assert_eq!(r.totals().frames_completed, 1);
        assert!(r.totals().packets_late > 0);
    }

    #[test]
    fn duplicates_are_harmless() {
        let mut r = Reassembler::new();
        let f = frame(2_000, 3);
        let pkts = packets(0, &f, cfg(0.2), true);
        let mut completions = 0;
        for p in pkts.iter().chain(pkts.iter()) {
            if feed(&mut r, p).is_some() {
                completions += 1;
            }
        }
        assert_eq!(completions, 1);
    }

    #[test]
    fn reordered_packets_complete() {
        let mut r = Reassembler::new();
        let f = frame(9_000, 4);
        let mut pkts = packets(0, &f, cfg(0.2), true);
        pkts.reverse();
        let mut out = None;
        for p in &pkts {
            if let Some(d) = feed(&mut r, p) {
                out = Some(d);
            }
        }
        assert_eq!(out.unwrap(), f);
    }

    #[test]
    fn one_percent_loss_is_fully_recovered() {
        // Phase 1 acceptance criterion: 1 % random loss without visible
        // artefacts, i.e. no dropped frames with the default FEC sizing.
        let mut loss = LossSim::new(0.01, 0xC0FFEE);
        let mut r = Reassembler::new();
        let fec = FecConfig::default();
        let mut p = Packetizer::new(fec).unwrap();
        let mut completed = 0;
        for id in 0..600u32 {
            let f = frame(if id % 60 == 0 { 200_000 } else { 42_000 }, id as u8);
            let meta = FrameMeta {
                session_id: 1,
                frame_id: id,
                keyframe: id % 60 == 0,
                ..FrameMeta::default()
            };
            for pkt in p.packetize(&meta, &f).unwrap() {
                if loss.drop_packet() {
                    continue;
                }
                let Packet::Video(h, payload) = Packet::decode(pkt).unwrap() else {
                    panic!()
                };
                if let Some(done) = r.push(&h, payload, 0) {
                    assert_eq!(done.data, &f[..]);
                    completed += 1;
                }
            }
        }
        let t = r.totals();
        assert_eq!(completed, 600, "{t:?}");
        assert_eq!(t.frames_dropped, 0);
        assert!(t.packets_recovered > 0);
    }

    #[test]
    fn frames_before_the_first_completed_one_count_as_dropped() {
        let mut r = Reassembler::new();
        for p in &packets(3, &frame(500, 3), cfg(0.0), true) {
            feed(&mut r, p);
        }
        let s = r.take_interval();
        assert_eq!((s.frames_completed, s.frames_dropped), (1, 3));
    }

    #[test]
    fn huge_frame_id_jumps_do_not_overflow_counters() {
        // Regression (found by cargo-fuzz in CI): a first frame with an id
        // near u32::MAX, then another big jump, overflowed frames_dropped.
        let mut r = Reassembler::new();
        for id in [u32::MAX - 5, u32::MAX / 2 - 7] {
            for p in &packets(id, &frame(300, 1), cfg(0.0), false) {
                feed(&mut r, p);
            }
        }
        let t = r.totals();
        assert_eq!(t.frames_completed, 2);
        assert_eq!(t.frames_dropped, 2 * MAX_COUNTED_GAP);
    }

    #[test]
    fn group_outside_frame_is_rejected() {
        // Regression (found by proptest): a group whose data shards extend
        // past frame_len made FEC recovery write out of bounds.
        let mut r = Reassembler::new();
        let h = VideoHeader {
            session_id: 1,
            frame_len: 160,
            group_count: 1,
            group_offset: 100,
            data_shards: 2,
            recovery_shards: 1,
            shard_index: 2,
            slice_count: 1,
            ..VideoHeader::default()
        };
        assert!(r.push(&h, &[0; 40], 0).is_none());
        let h = VideoHeader {
            shard_index: 0,
            ..h
        };
        assert!(r.push(&h, &[0; 40], 0).is_none());
    }

    #[test]
    fn hostile_group_geometry_is_rejected() {
        let mut r = Reassembler::new();
        let base = VideoHeader {
            session_id: 1,
            frame_len: 1_000,
            group_count: 1,
            data_shards: 4,
            recovery_shards: 1,
            slice_count: 1,
            ..VideoHeader::default()
        };
        // More groups than the frame has shards.
        let many_groups = VideoHeader {
            group_count: 100,
            ..base
        };
        assert!(r.push(&many_groups, &[0; 100], 0).is_none());
        // Far more recovery than data.
        let greedy = VideoHeader {
            recovery_shards: 900,
            shard_index: 500,
            ..base
        };
        assert!(r.push(&greedy, &[0; 100], 0).is_none());
        assert_eq!(r.totals().frames_completed, 0);
    }

    #[test]
    fn new_session_resets_state() {
        let mut r = Reassembler::new();
        for p in &packets(100, &frame(300, 0), cfg(0.0), true) {
            feed(&mut r, p);
        }
        let mut pk = Packetizer::new(cfg(0.0)).unwrap();
        let meta = FrameMeta {
            session_id: 2,
            frame_id: 0,
            keyframe: true,
            ..FrameMeta::default()
        };
        let pkts = pk.packetize(&meta, &frame(300, 9)).unwrap().to_vec();
        let mut done = false;
        for p in &pkts {
            done |= feed(&mut r, p).is_some();
        }
        assert!(done, "frame 0 of a new session must not count as late");
    }
}
