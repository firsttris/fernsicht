//! Sound across the link: a source's frames as Opus on one side, and on
//! the other the packets through the jitter buffer to an output. The
//! host's sound goes to the client this way, the client's microphone to
//! the host.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use fernsicht_core::now_us;
use fernsicht_proto::MAX_AUDIO_FRAME;

use crate::jitter::Encoded;
use crate::{AudioSink, AudioSource};

/// Encodes 5 ms frames of `source` and hands each to `send` with its
/// number, when it was heard and the frame before it: one lost packet
/// leaves no gap. Goes on from `seq` while `on` says so and returns the
/// next number.
pub fn send(
    source: &mut dyn AudioSource,
    bitrate: u32,
    mut seq: u32,
    on: impl Fn() -> bool,
    mut send: impl FnMut(u32, u64, &[u8], &[u8]),
) -> Result<u32, String> {
    let mut encoder = crate::opus::Encoder::new(bitrate)?;
    let mut pcm: crate::Frame = [0; crate::FRAME_SAMPLES * crate::CHANNELS];
    let mut current = [0u8; MAX_AUDIO_FRAME];
    let mut previous = Vec::with_capacity(MAX_AUDIO_FRAME);
    while on() {
        let captured_us = source.next_frame(&mut pcm)?;
        let n = encoder.encode(&pcm, &mut current)?;
        send(seq, captured_us, &current[..n], &previous);
        previous.clear();
        previous.extend_from_slice(&current[..n]);
        seq = seq.wrapping_add(1);
    }
    Ok(seq)
}

/// One audio packet for the playback thread.
pub struct AudioPacket {
    /// Another session's packets are counted anew.
    pub session_id: u32,
    pub seq: u32,
    pub frame: Encoded,
    /// Empty for the first packet.
    pub previous: Encoded,
    /// When the other side heard or played it, on our clock (µs).
    pub captured_local: i64,
}

/// Frames the jitter buffer holds before playing (15 ms).
const AUDIO_JITTER_FRAMES: usize = 3;

/// How the sound went.
#[derive(Clone, Copy, Debug, Default)]
pub struct AudioSummary {
    /// 5 ms frames played from what arrived.
    pub played: u64,
    /// Frames lost and bridged by the decoder.
    pub concealed: u64,
    /// Frames dropped to keep the delay down.
    pub dropped: u64,
    /// From the other side's sound card to ours, average (µs).
    pub delay_us: u64,
}

/// How long to wait before an output that failed is opened again; twice as
/// long after each try, up to [`REOPEN_AT_MOST`].
pub(crate) const REOPEN_AFTER: Duration = Duration::from_millis(500);
const REOPEN_AT_MOST: Duration = Duration::from_secs(8);

/// Opens the output again, however long that takes; meanwhile the packets
/// go nowhere, so that the network thread never waits on us. `None` when
/// it hung up.
pub(crate) fn reopen<T, P>(
    rx: &Receiver<P>,
    first: Duration,
    mut open: impl FnMut() -> Option<T>,
) -> Option<T> {
    let mut wait = first;
    loop {
        let until = Instant::now() + wait;
        loop {
            match rx.recv_deadline(until) {
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
        if let Some(sink) = open() {
            return Some(sink);
        }
        wait = (wait * 2).min(REOPEN_AT_MOST);
    }
}

/// Plays what arrives: jitter buffer, Opus decoding with concealment of
/// lost frames, and an output whose blocking writes pace the loop. `open`
/// gives the output with the first packet, and again when it failed. Ends
/// when the network thread hangs up.
pub fn play(
    rx: &Receiver<AudioPacket>,
    mut open: impl FnMut() -> Option<Box<dyn AudioSink>>,
    muted: &AtomicBool,
) -> AudioSummary {
    use crate::jitter::{Jitter, Next};
    let Ok(first) = rx.recv() else {
        return AudioSummary::default();
    };
    let Some(mut sink) = open() else {
        // Drain, so the network thread never blocks on us.
        while rx.recv().is_ok() {}
        return AudioSummary::default();
    };
    let mut decoder = match crate::opus::Decoder::new() {
        Ok(d) => d,
        Err(e) => {
            log::warn!("no sound: {e}");
            return AudioSummary::default();
        }
    };
    let mut jitter = Jitter::new(AUDIO_JITTER_FRAMES);
    let frame_us = u64::from(crate::FRAME_MS) * 1000;
    // The host's sound card and ours drift apart: frames a sample shorter
    // or longer keep the delay at the jitter target.
    let target_us = AUDIO_JITTER_FRAMES as u64 * frame_us;
    let mut drift = crate::drift::DriftControl::new(target_us);
    let mut pcm: crate::Frame = [0; crate::FRAME_SAMPLES * crate::CHANNELS];
    let mut stretched = Vec::with_capacity(pcm.len() + crate::CHANNELS);
    // The newest frame's seq and when the host played it, on our clock.
    let mut captured: Option<(u32, i64)> = None;
    let mut started = false;
    let mut delays = (0u64, 0u64);
    let mut session_id = first.session_id;
    take(first, &mut jitter, &mut captured);
    fn take(p: AudioPacket, jitter: &mut Jitter, captured: &mut Option<(u32, i64)>) {
        jitter.push(p.seq, p.frame.as_slice());
        jitter.push(p.seq.wrapping_sub(1), p.previous.as_slice());
        if captured.is_none_or(|(seq, _)| (p.seq.wrapping_sub(seq) as i32) > 0) {
            *captured = Some((p.seq, p.captured_local));
        }
    }
    loop {
        // Wait for sound before starting; once playing, the sink paces us.
        if !started {
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(p) => take(p, &mut jitter, &mut captured),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        loop {
            match rx.try_recv() {
                Ok(p) => {
                    if p.session_id != session_id {
                        // The connection was lost and is back.
                        session_id = p.session_id;
                        jitter.restart();
                        captured = None;
                    }
                    take(p, &mut jitter, &mut captured);
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    return summary_of(&jitter, delays);
                }
            }
        }
        let result = match jitter.pop() {
            Next::Frame(data) => decoder.decode(Some(data), &mut pcm),
            Next::Lost => decoder.decode(None, &mut pcm),
            Next::Empty if started => decoder.decode(None, &mut pcm),
            Next::Empty => continue,
        };
        if let Err(e) = result {
            log::debug!("audio decode: {e}");
            pcm.fill(0);
        }
        if muted.load(Ordering::Relaxed) {
            pcm.fill(0);
        }
        started = true;
        let delta = drift.step(jitter.depth() as u64 * frame_us);
        crate::drift::stretch(&pcm, crate::CHANNELS, delta, &mut stretched);
        if let Err(e) = sink.play(&stretched) {
            // PipeWire restarted, a headset went away, the computer slept:
            // the sound goes on once there is an output again.
            log::warn!("sound output: {e}");
            let Some(again) = reopen(rx, REOPEN_AFTER, &mut open) else {
                break;
            };
            sink = again;
            jitter.restart();
            captured = None;
            drift = crate::drift::DriftControl::new(target_us);
            started = false;
            continue;
        }
        // Delay of the newest frame: from the host's output to ours.
        if let Some((_, t)) = captured {
            let queued = jitter.depth() as u64 * frame_us;
            let d = ((now_us() as i64 - t).max(0) as u64)
                .saturating_add(queued)
                .saturating_add(sink.buffered_us());
            delays = (delays.0.saturating_add(d), delays.1 + 1);
        }
    }
    summary_of(&jitter, delays)
}

/// What the jitter buffer counted, and the average of the `delays`
/// (sum, count).
fn summary_of(jitter: &crate::jitter::Jitter, (sum, n): (u64, u64)) -> AudioSummary {
    AudioSummary {
        played: jitter.played,
        concealed: jitter.concealed,
        dropped: jitter.dropped,
        delay_us: sum.checked_div(n).unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_output_that_failed_is_opened_again() {
        let (tx, rx) = crossbeam_channel::bounded::<u8>(4);
        let wait = Duration::from_millis(1);
        let mut tries = 0;
        let sink = reopen(&rx, wait, || {
            // Full again before each try: it was drained meanwhile.
            while tx.try_send(0).is_ok() {}
            tries += 1;
            (tries == 3).then_some(tries)
        });
        assert_eq!(sink, Some(3));
        drop(tx);
        assert_eq!(reopen(&rx, wait, || Some(())), None, "the session is over");
    }
}
