//! How fast a file goes. It shares the path with picture, sound and input,
//! which must not wait behind it: the pace follows the time packets wait in
//! a queue, as LEDBAT (RFC 6817) does, and gives way well before the
//! video's own bitrate control sees a queue (5 ms hold, 15 ms down:
//! docs/protocol.md).
//!
//! The wait that counts is the shortest of the last [`HEARD_US`] (the
//! RFC's `FILTER()`): a queue that stands delays every piece, while Wi-Fi's
//! jitter and a picture passing through delay only some.

/// Bytes per second: at the start, at least, at most.
const START: f64 = 2e6;
const LEAST: f64 = 64e3;
const MOST: f64 = 60e6;

/// The queue below which it goes faster, above which slower.
const CALM_US: i64 = 1_000;
const BUSY_US: i64 = 3_000;
/// Lost pieces, as a share of those sent, that mean congestion: Wi-Fi
/// loses a few without any.
const LOSS: f64 = 0.05;

/// How often it decides, and on how much of what came before: the first
/// pieces after a decision still tell of the pace before it.
const EVERY_US: u64 = 25_000;
const HEARD_US: u64 = 12_500;
/// The path without a queue is the lowest of this long: clocks drift.
const BASE_FOR_US: u64 = 10_000_000;

#[derive(Debug)]
pub struct Pace {
    rate: f64,
    /// The lowest one-way time (with the clocks' offset) of the running
    /// period and of the one before, and when the running one began.
    base: (i64, i64, u64),
    /// The shortest queue time of the current half ([`HEARD_US`]), and
    /// whether that is the one before the decision.
    queue: (i64, bool),
    /// Since the last decision: pieces sent and lost, and when that was.
    sent: u32,
    lost: u32,
    decided_us: u64,
}

impl Pace {
    pub fn new(now_us: u64) -> Self {
        Self {
            rate: START,
            base: (i64::MAX, i64::MAX, now_us),
            queue: (i64::MAX, false),
            sent: 0,
            lost: 0,
            decided_us: now_us,
        }
    }

    /// Bytes per second now.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    pub fn sent(&mut self) {
        self.sent += 1;
    }

    pub fn lost(&mut self, pieces: u32) {
        self.lost += pieces;
    }

    /// A piece took `way_us` on two clocks with an unknown offset.
    pub fn arrived(&mut self, way_us: i64, now_us: u64) {
        if now_us.saturating_sub(self.base.2) > BASE_FOR_US {
            self.base = (way_us, self.base.0, now_us);
        }
        self.base.0 = self.base.0.min(way_us);
        let queue = way_us - self.base.0.min(self.base.1);
        let heard = now_us.saturating_sub(self.decided_us) >= EVERY_US - HEARD_US;
        self.queue = match self.queue {
            (shortest, before) if before == heard => (shortest.min(queue), heard),
            _ => (queue, heard),
        };
        self.decide(now_us);
    }

    /// Nothing comes back at all.
    pub fn silent(&mut self) {
        self.set(self.rate / 2.0);
        (self.sent, self.lost, self.queue) = (0, 0, (i64::MAX, false));
    }

    fn decide(&mut self, now_us: u64) {
        if now_us.saturating_sub(self.decided_us) < EVERY_US {
            return;
        }
        let queue = self.queue.0;
        let loss = f64::from(self.lost) / f64::from(self.sent.max(1));
        // Not faster than it could have shown: a rate that was not used
        // (the disk, the window) proves nothing.
        let used = f64::from(self.sent) * fernsicht_proto::FILE_CHUNK as f64 * 1e6
            / (now_us - self.decided_us) as f64;
        let next = if queue > BUSY_US || loss > LOSS {
            self.rate * 0.7
        } else if queue < CALM_US && used > self.rate * 0.7 {
            self.rate * 1.15
        } else {
            self.rate
        };
        self.set(next);
        (self.sent, self.lost, self.queue) = (0, 0, (i64::MAX, false));
        self.decided_us = now_us;
    }

    fn set(&mut self, rate: f64) {
        self.rate = rate.clamp(LEAST, MOST);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two seconds at the pace over a path that carries `path` bytes per
    /// second: the rate, and the longest queue after the first half, µs.
    fn over(path: f64) -> (f64, f64) {
        let mut p = Pace::new(0);
        let (mut free_at, mut worst) = (0.0f64, 0.0f64);
        let mut now = 0.0f64;
        while now < 4e6 {
            p.sent();
            free_at = free_at.max(now) + 1024.0 / path * 1e6;
            let queue = free_at - now;
            if now > 2e6 {
                worst = worst.max(queue);
            }
            p.arrived(500 + queue as i64, now as u64);
            now += 1024.0 / p.rate() * 1e6;
        }
        (p.rate(), worst)
    }

    #[test]
    fn it_uses_the_path_without_a_long_queue() {
        for path in [1e6, 5e6, 30e6] {
            let (rate, worst) = over(path);
            assert!(rate > path * 0.5 && rate < path * 1.3, "{path}: {rate}");
            assert!(worst < 12_000.0, "{path}: {worst} µs in the queue");
        }
    }

    #[test]
    fn jitter_is_no_queue_but_a_standing_one_is() {
        // Two seconds in which every piece waits `standing` µs and every
        // other 6 ms on top.
        let rate = |standing: i64| {
            let mut p = Pace::new(0);
            p.arrived(500, 0);
            let mut now = 0.0f64;
            for i in 0.. {
                now += 1024.0 / p.rate() * 1e6;
                if now > 2e6 {
                    break;
                }
                p.sent();
                p.arrived(500 + standing + (i % 2) * 6_000, now as u64);
            }
            p.rate()
        };
        assert!(rate(0) > START * 4.0, "{}", rate(0));
        assert!(rate(4_000) < START / 4.0, "{}", rate(4_000));
    }

    #[test]
    fn losses_and_silence_slow_it_down() {
        let mut p = Pace::new(0);
        p.sent = 100;
        p.lost(10);
        p.arrived(500, 30_000);
        assert!(p.rate() < START);
        let before = p.rate();
        p.silent();
        assert_eq!(p.rate(), before / 2.0);
        for _ in 0..50 {
            p.silent();
        }
        assert_eq!(p.rate(), LEAST);
    }

    #[test]
    fn a_pace_that_is_not_used_does_not_grow() {
        let mut p = Pace::new(0);
        for t in 1..100 {
            p.sent();
            p.arrived(500, t * 30_000);
        }
        assert_eq!(p.rate(), START);
    }
}
