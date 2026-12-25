//! A session that lost its host (Wi-Fi gone, this computer slept, the host
//! restarted) is taken up again: a new socket and a new handshake, over
//! and over, where the host is reached then (at home, or from outside
//! through the VPN), while the window keeps the last picture and says so. A host
//! that ended the session itself is left alone.

use std::net::UdpSocket;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fernsicht_net::ReceiverStats;
use fernsicht_render::overlay::StreamInfo;

use crate::config::ClientConfig;
use crate::failure::{FailureCode, failure_of};
use crate::network::{NetOutcome, Pipe, session_loop, start};
use crate::{open_socket, reach};

/// Between two tries where the first ended at once: no network yet.
const NO_NETWORK_WAIT: Duration = Duration::from_millis(500);
/// Each try opens the host's screen and encoder; they may take a moment
/// after it started.
const UNAVAILABLE_WAIT: Duration = Duration::from_secs(2);
/// A session this long was one.
const LASTED: Duration = Duration::from_secs(10);

/// Whether to try again after a session (or a try to get it back) ended
/// with `code`, and how long to wait before. `None`: it stays ended.
pub(crate) fn wait_before_retry(code: FailureCode) -> Option<Duration> {
    match code {
        FailureCode::HostSilent => Some(Duration::ZERO),
        FailureCode::Unavailable | FailureCode::HostStopped => Some(UNAVAILABLE_WAIT),
        _ => None,
    }
}

/// Sleeps for `wait`, less if `stop` is set.
fn pause(wait: Duration, stop: &AtomicBool) {
    let until = Instant::now() + wait;
    while !stop.load(Ordering::Relaxed) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
}

/// The counts of two sessions as one.
pub(crate) fn sum(a: ReceiverStats, b: ReceiverStats) -> ReceiverStats {
    ReceiverStats {
        highest_frame_id: b.highest_frame_id,
        frames_completed: a.frames_completed.saturating_add(b.frames_completed),
        frames_dropped: a.frames_dropped.saturating_add(b.frames_dropped),
        packets_received: a.packets_received.saturating_add(b.packets_received),
        packets_lost: a.packets_lost.saturating_add(b.packets_lost),
        packets_late: a.packets_late.saturating_add(b.packets_late),
        packets_recovered: a.packets_recovered.saturating_add(b.packets_recovered),
        packets_retransmitted: a
            .packets_retransmitted
            .saturating_add(b.packets_retransmitted),
    }
}

/// `later` came after `earlier`; a try without a session changes only the
/// counts.
fn joined(earlier: Option<NetOutcome>, later: NetOutcome) -> NetOutcome {
    let Some(earlier) = earlier else { return later };
    let receiver = sum(earlier.receiver, later.receiver);
    let overflowed = earlier.overflowed + later.overflowed;
    let elsewhere = later.elsewhere.or(earlier.elsewhere);
    let last = if later.session.is_some() {
        later
    } else {
        earlier
    };
    NetOutcome {
        receiver,
        overflowed,
        elsewhere,
        ..last
    }
}

/// Runs the session, and again when it was lost, until it is over or the
/// host stayed away for `cfg.reconnect_for`.
pub(crate) fn network_loop(
    cfg: &ClientConfig,
    mut socket: UdpSocket,
    stop: &AtomicBool,
    pipe: &Pipe<'_>,
    info: &Mutex<StreamInfo>,
) -> anyhow::Result<NetOutcome> {
    let mut cfg = cfg.clone();
    let deadline = cfg.duration.map(|d| Instant::now() + d);
    let mut outcome: Option<NetOutcome> = None;
    // Set once a session was lost.
    let mut give_up: Option<Instant> = None;
    loop {
        // The user agreed to end the session that ran then, not one another
        // device began while this one was away.
        let mut net = start(&cfg, cfg.take_over && give_up.is_none())?;
        let result = session_loop(
            &cfg,
            &socket,
            stop,
            pipe,
            info,
            &mut net,
            deadline,
            give_up.is_some(),
        );
        cfg.files.disconnect();
        let had_session = net.has_session();
        outcome = Some(joined(outcome, net.outcome(&cfg.host)));
        let error = match result {
            Ok(()) => return Ok(outcome.expect("just set")),
            Err(e) => e,
        };
        // Sessions that break as soon as they begin are not a host that came
        // back: the time to give up stays.
        let lasted = net.acked_at.is_some_and(|t| t.elapsed() > LASTED);
        if had_session && (lasted || give_up.is_none()) {
            give_up = cfg.reconnect_for.map(|d| Instant::now() + d);
        }
        let (Some(end), Some(wait)) = (give_up, wait_before_retry(failure_of(&error).code)) else {
            return Err(error);
        };
        if Instant::now() >= end {
            return Err(error);
        }
        if had_session {
            log::warn!("{error:#}; connecting again");
            cfg.hud.set_away(true);
            if let Some(input) = &cfg.input {
                input.lost();
            }
        }
        pause(wait, stop);
        // A new one: this computer's address may be another now, and the
        // host is reached another way.
        socket = loop {
            cfg.host = reach::now(&cfg, outcome.as_ref().and_then(|o| o.elsewhere));
            match open_socket(&cfg.host) {
                Ok(s) => break s,
                Err(e) if Instant::now() >= end => return Err(e),
                Err(e) => {
                    log::debug!("{e:#}");
                    pause(NO_NETWORK_WAIT, stop);
                    if stop.load(Ordering::Relaxed) {
                        return Ok(outcome.expect("just set"));
                    }
                }
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_host_that_went_quiet_or_is_not_ready_is_tried_again() {
        use FailureCode as F;
        assert_eq!(wait_before_retry(F::HostSilent), Some(Duration::ZERO));
        for code in [F::Unavailable, F::HostStopped] {
            assert!(wait_before_retry(code) >= Some(Duration::from_secs(1)));
        }
        for code in [
            F::Busy,
            F::EndedByHost,
            F::TakenOver,
            F::NoDecoder,
            F::NotPaired,
            F::GpuLost,
            F::Other,
            F::PairingClosed,
        ] {
            assert_eq!(wait_before_retry(code), None, "{code:?}");
        }
    }

    #[test]
    fn a_try_without_a_session_keeps_the_last_one() {
        let outcome = |session, completed| NetOutcome {
            host: String::new(),
            elsewhere: None,
            receiver: ReceiverStats {
                frames_completed: completed,
                ..ReceiverStats::default()
            },
            overflowed: 1,
            session,
            clock_offset_us: 0,
            rtt_us: None,
        };
        let first = Some((7, fernsicht_proto::Codec::H264));
        let all = joined(None, outcome(first, 10));
        let all = joined(Some(all), outcome(None, 0));
        assert_eq!((all.session, all.receiver.frames_completed), (first, 10));
        let second = Some((8, fernsicht_proto::Codec::H264));
        let all = joined(Some(all), outcome(second, 5));
        assert_eq!((all.session, all.receiver.frames_completed), (second, 15));
        assert_eq!(all.overflowed, 3);
    }

    #[test]
    fn a_pause_ends_with_the_session() {
        let t = Instant::now();
        pause(Duration::from_secs(60), &AtomicBool::new(true));
        assert!(t.elapsed() < Duration::from_secs(30));
    }
}
