//! What the client tells the host about the path (D3, C2): each frame's
//! queue delay, and the shards FEC cannot repair, asked for again.

use std::time::Duration;

use fernsicht_proto::{MAX_NACK_SHARDS, Nack, ShardRef, VideoHeader};

/// A frame FEC cannot complete is asked for again once its packets have
/// been quiet this long: its sending is over (the pacer's chunks follow
/// each other within a fraction of it).
pub(crate) const NACK_QUIET_US: u64 = 2_000;

/// At most this many NACKs (of [`MAX_NACK_SHARDS`] shards) per frame; a
/// frame that lost more lost it to a blackout, which a keyframe heals.
pub(crate) const MAX_NACKS_PER_FRAME: usize = 4;

/// Frame intervals within which a retransmission has to arrive. The frames
/// that follow wait for it: two leave the decoder few enough to catch up on,
/// and the host still keeps the frame (`fernsicht_net::resend`).
const NACK_WITHIN: u32 = 2;

/// How long the frames after a lost one wait for its retransmission, µs;
/// `None`: it would come too late to ask for. The round trip and the wait
/// for the frame's last packets have to fit in [`NACK_WITHIN`] frame
/// intervals; in a stream that refreshes in one, as nothing waits there.
/// Further away a keyframe or the refresh heals the loss.
pub(crate) fn nack_hold(
    rtt_us: Option<u64>,
    frame_interval: Duration,
    refresh: bool,
) -> Option<u64> {
    let within = frame_interval * if refresh { 1 } else { NACK_WITHIN };
    // The host answers between two frames: up to half an interval of pacing.
    let answer = frame_interval.as_micros() as u64 / 2;
    rtt_us
        .filter(|rtt| Duration::from_micros(rtt + NACK_QUIET_US) < within)
        .map(|rtt| rtt + rtt / 4 + answer)
}

/// The NACKs that ask for `shards` of frame `frame_id`.
pub(crate) fn nacks(
    session_id: u32,
    frame_id: u32,
    shards: &[ShardRef],
) -> impl Iterator<Item = Nack> + '_ {
    shards
        .chunks(MAX_NACK_SHARDS)
        .take(MAX_NACKS_PER_FRAME)
        .map(move |part| Nack::new(session_id, frame_id, part))
}

/// A frame's way from the encoder to its first packet here, on two clocks
/// (their offset cancels in [`fernsicht_net::QueueDelay`]).
pub(crate) fn queue_sample(h: &VideoHeader, first_us: u64) -> i64 {
    let encoded = h.capture_us as i64 + i64::from(h.encoded_delta_us);
    first_us as i64 - encoded
}
