//! Which piece of a file goes next: those lost first, then new ones, at
//! the [`Pace`] the path carries.

use std::collections::{BTreeMap, BTreeSet};

use fernsicht_proto::{FILE_CHUNK, FileAck};

use crate::WINDOW;
use crate::pace::Pace;

/// A piece sent this long before one that arrived is lost, not late.
const REORDER_US: u64 = 3_000;
/// Nothing came back for this long: all that is on its way goes again.
const SILENCE_US: u64 = 300_000;
/// Bytes that may leave back to back: what is due after a sleep of the
/// sender, or a few pieces.
const BURST: f64 = 16.0 * FILE_CHUNK as f64;
const BURST_S: f64 = 0.002;

#[derive(Debug)]
pub struct Sending {
    total: u32,
    /// The first piece never sent.
    next: u32,
    again: BTreeSet<u32>,
    /// Pieces on their way and when they left.
    flying: BTreeMap<u32, u64>,
    pace: Pace,
    /// Bytes that may leave now, and when that was counted.
    tokens: (f64, u64),
    heard_us: u64,
}

impl Sending {
    pub fn new(total: u32, now_us: u64) -> Self {
        Self {
            total,
            next: 0,
            again: BTreeSet::new(),
            flying: BTreeMap::new(),
            pace: Pace::new(now_us),
            tokens: (BURST, now_us),
            heard_us: now_us,
        }
    }

    /// The piece to send now, if one is due; it counts as sent. No faster
    /// than `most` bytes per second, whatever the pace has found out.
    pub fn due(&mut self, now_us: u64, most: f64) -> Option<u32> {
        let (tokens, then) = self.tokens;
        let rate = self.pace.rate().min(most);
        let grown = tokens + rate * now_us.saturating_sub(then) as f64 / 1e6;
        let most = BURST.max(rate * BURST_S);
        self.tokens = (grown.min(most), now_us);
        if self.tokens.0 < FILE_CHUNK as f64 {
            return None;
        }
        let index = self.again.pop_first().or_else(|| {
            let oldest = self.flying.first_key_value().map_or(self.next, |(i, _)| *i);
            let new = self.next < self.total && self.next - oldest < WINDOW;
            new.then(|| {
                self.next += 1;
                self.next - 1
            })
        })?;
        self.tokens.0 -= FILE_CHUNK as f64;
        self.pace.sent();
        self.flying.insert(index, now_us);
        Some(index)
    }

    /// The receiver says what is there.
    pub fn heard(&mut self, a: &FileAck, now_us: u64) {
        self.heard_us = now_us;
        // Back from 32 bits: it left before now.
        let age = (now_us as u32).wrapping_sub(a.echo_us);
        let newest_us = now_us.saturating_sub(u64::from(age));
        self.pace.arrived(
            i64::from(a.arrived_us.wrapping_sub(a.echo_us) as i32),
            now_us,
        );
        let missing =
            |i: u32| (a.gaps().iter()).any(|g| i >= g.start && i - g.start < u32::from(g.count));
        self.again.retain(|&i| i >= a.upto || missing(i));
        let mut lost = Vec::new();
        self.flying.retain(|&i, &mut sent_us| {
            if i >= a.upto {
                return true;
            }
            let gone = missing(i);
            if gone && sent_us + REORDER_US < newest_us {
                lost.push(i);
            }
            gone && sent_us + REORDER_US >= newest_us
        });
        self.pace.lost(lost.len() as u32);
        self.again.extend(lost);
    }

    /// All of it was sent and arrived: only the receiver's last word is
    /// missing.
    pub fn all_there(&self) -> bool {
        self.next == self.total && self.flying.is_empty() && self.again.is_empty()
    }

    /// Sends all again that is on its way when nothing comes back.
    pub fn check_silence(&mut self, now_us: u64) {
        if self.flying.is_empty() {
            self.heard_us = self.heard_us.max(now_us.saturating_sub(SILENCE_US));
        } else if now_us.saturating_sub(self.heard_us) > SILENCE_US {
            self.heard_us = now_us;
            self.again
                .extend(std::mem::take(&mut self.flying).into_keys());
            self.pace.silent();
        }
    }
}

/// Bytes that arrived, by what the receiver of a file of `size` says.
pub fn arrived_bytes(a: &FileAck, size: u64) -> u64 {
    let missing: u64 = a.gaps().iter().map(|g| u64::from(g.count)).sum();
    ((u64::from(a.upto) - missing) * FILE_CHUNK as u64).min(size)
}

#[cfg(test)]
mod tests {
    use fernsicht_proto::{FileState, Gap, MAX_GAPS};
    use proptest::prelude::*;

    use super::*;
    use crate::arrived::Arrived;

    fn ack(a: &Arrived, echo_us: u64, arrived_us: u64) -> FileAck {
        let (upto, gap_count, gaps) = a.report();
        FileAck {
            session_id: 0,
            id: 0,
            state: FileState::Receiving,
            upto,
            echo_us: echo_us as u32,
            arrived_us: arrived_us as u32,
            gap_count,
            gaps,
        }
    }

    #[test]
    fn a_lost_piece_goes_again_and_a_late_one_does_not() {
        let t0 = u64::from(u32::MAX) - 5_000; // the clock wraps on the way
        let mut s = Sending::new(3, t0);
        assert_eq!(s.due(t0, f64::INFINITY), Some(0));
        assert_eq!(s.due(t0 + 1_000, f64::INFINITY), Some(1));
        let mut a = Arrived::new(3);
        a.add(1);
        s.heard(&ack(&a, t0 + 1_000, 0), t0 + 2_000);
        assert_eq!(
            s.due(t0 + 2_000, f64::INFINITY),
            Some(2),
            "piece 0 may only be late"
        );
        a.add(2);
        let later = ack(&a, t0 + 9_000, 0);
        s.heard(&later, t0 + 10_000);
        assert_eq!(s.due(t0 + 10_000, f64::INFINITY), Some(0));
        a.add(0);
        s.heard(&ack(&a, t0 + 10_000, 0), t0 + 11_000);
        assert_eq!(s.due(t0 + 11_000, f64::INFINITY), None);
        assert!(s.flying.is_empty() && a.complete());
    }

    #[test]
    fn silence_sends_all_again() {
        let mut s = Sending::new(2, 0);
        assert_eq!(
            (
                s.due(0, f64::INFINITY),
                s.due(0, f64::INFINITY),
                s.due(0, f64::INFINITY)
            ),
            (Some(0), Some(1), None)
        );
        s.check_silence(100_000);
        assert_eq!(s.due(100_000, f64::INFINITY), None);
        s.check_silence(400_000);
        assert_eq!(
            (s.due(400_000, f64::INFINITY), s.due(400_000, f64::INFINITY)),
            (Some(0), Some(1))
        );
    }

    #[test]
    fn what_arrived_is_counted_without_the_gaps() {
        let mut a = ack(&Arrived::new(9), 0, 0);
        (a.upto, a.gap_count) = (9, 1);
        a.gaps = [Gap::default(); MAX_GAPS];
        a.gaps[0] = Gap { start: 2, count: 3 };
        assert_eq!(arrived_bytes(&a, 9_000), 6 * 1024);
        a.gap_count = 0;
        assert_eq!(arrived_bytes(&a, 9_000), 9_000);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        /// Every piece gets there whatever is lost, each way.
        #[test]
        fn all_of_it_arrives(total in 0u32..400, loss in 0.0f64..0.4, seed: u64) {
            let mut random = seed | 1;
            let mut lucky = || {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                (random % 1000) as f64 / 1000.0 >= loss
            };
            let mut s = Sending::new(total, 0);
            let mut a = Arrived::new(total);
            let mut now = 0u64;
            while !a.complete() {
                now += 1_000;
                prop_assert!(now < 120_000_000, "stuck at {:?}", a);
                let mut newest = None;
                while let Some(i) = s.due(now, f64::INFINITY) {
                    if lucky() {
                        if a.wants(i) {
                            a.add(i);
                        }
                        newest = Some(now);
                    }
                }
                if let Some(echo) = newest
                    && lucky()
                {
                    s.heard(&ack(&a, echo, echo + 500), now + 700);
                }
                s.check_silence(now);
            }
        }
    }

    #[test]
    fn the_limit_holds_whatever_the_pace() {
        let mut s = Sending::new(1_000_000, 0);
        let sent = (0..1_000u64)
            .map(|ms| std::iter::from_fn(|| s.due(ms * 1_000, 100_000.0)).count())
            .sum::<usize>();
        let bytes = (sent * FILE_CHUNK) as f64;
        assert!(bytes <= 100_000.0 + BURST + FILE_CHUNK as f64, "{bytes}");
        assert!(bytes > 90_000.0, "{bytes}");
    }
}
