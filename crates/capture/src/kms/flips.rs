//! When a frame is taken, and whether it shows anything new.

use std::time::{Duration, Instant};

/// Whether a vblank at `t` is the one to capture for a frame due at `due`,
/// given the monitor's refresh period: the first vblank no more than half a
/// refresh period before the due time.
pub fn vblank_is_due(t: Instant, due: Instant, refresh: Duration) -> bool {
    t + refresh / 2 >= due
}

/// When to look for the next flip without a vblank to wait for (NVIDIA):
/// from when, and until when at most; `None`: at once. A picture that moves
/// brings one flip per refresh period, so the window around the due time is
/// one long: it always holds one, and the session's rate is kept. After a
/// `still` picture, the first change is taken whenever it comes.
pub(super) fn flip_window(
    due: Instant,
    now: Instant,
    refresh: Duration,
    still: bool,
) -> (Instant, Instant) {
    let half = refresh / 2;
    let from = if still {
        now
    } else {
        due.checked_sub(half).unwrap_or(due)
    };
    (from.max(now), (due + half).max(now))
}

/// When the frame after one taken at `captured`, due at `due`, is due. On
/// the grid, so the session's rate is kept; from `captured` on after a stall
/// (no burst) and after a frame that came well before its turn (the first
/// change of a still picture, a keyframe): the next does not wait longer.
pub(super) fn next_due(
    due: Instant,
    captured: Instant,
    interval: Duration,
    refresh: Duration,
) -> Instant {
    let early = captured + refresh / 2 < due;
    if early || due + interval < captured {
        captured + interval
    } else {
        due + interval
    }
}

/// How often a sleeping capture looks whether it is to hurry.
const HURRY_POLL: Duration = Duration::from_millis(1);

/// Sleeps until `t`, or until `hurry` says so: whether it did.
pub(super) fn sleep_until(t: Instant, hurry: impl Fn() -> bool) -> bool {
    loop {
        if hurry() {
            return true;
        }
        let left = t.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        std::thread::sleep(left.min(HURRY_POLL));
    }
}

/// How often to look for a flip: the picture's age on average is half of
/// it. One small ioctl each, only while a frame is due or the screen still.
pub(super) const FLIP_POLL: Duration = Duration::from_micros(500);

/// Tells from the framebuffers the plane shows whether the picture
/// changed. Compositors draw into two or three buffers in turn and flip:
/// the same one again means nothing new. Some draw into the shown buffer
/// itself (X11 without page flips); until a buffer has been seen to come
/// back after others, every frame counts as changed.
#[derive(Debug, Default)]
pub(super) struct FlipWatch {
    /// Framebuffer ids seen, the last one last.
    recent: Vec<u32>,
    flips: bool,
}

/// Framebuffers remembered: a compositor uses two or three per output.
const FLIP_HISTORY: usize = 4;

impl FlipWatch {
    /// The framebuffer last seen, once flips are known to tell changes.
    pub(super) fn last(&self) -> Option<u32> {
        self.recent.last().copied().filter(|_| self.flips)
    }

    pub(super) fn changed(&mut self, fb: u32) -> bool {
        if self.recent.last() == Some(&fb) {
            return !self.flips;
        }
        if let Some(i) = self.recent.iter().position(|&f| f == fb) {
            self.flips = true;
            self.recent.remove(i);
        }
        self.recent.push(fb);
        if self.recent.len() > FLIP_HISTORY {
            self.recent.remove(0);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_holds_but_not_after_a_frame_out_of_turn() {
        let ms = Duration::from_millis;
        let due = Instant::now() + ms(100);
        let next = |captured| next_due(due, captured, ms(16), ms(8)) - due;
        assert_eq!(next(due - ms(3)), ms(16));
        assert_eq!(next(due + ms(5)), ms(16));
        assert_eq!(next(due + ms(20)), ms(36), "a stall");
        assert_eq!(next(due - ms(10)), ms(6), "a change after a still picture");
    }

    #[test]
    fn a_sleep_ends_early_only_for_a_keyframe() {
        let began = Instant::now();
        assert!(sleep_until(began + Duration::from_secs(20), || {
            began.elapsed() >= Duration::from_millis(5)
        }));
        assert!(began.elapsed() < Duration::from_secs(10));
        let until = Instant::now() + Duration::from_millis(5);
        assert!(!sleep_until(until, || false));
        assert!(Instant::now() >= until);
    }

    #[test]
    fn a_flip_is_looked_for_around_its_time_or_at_once_after_a_still_picture() {
        let t0 = Instant::now() + Duration::from_secs(1);
        let ms = Duration::from_millis;
        let (due, refresh) = (t0 + ms(20), ms(8));
        assert_eq!(
            flip_window(due, t0, refresh, false),
            (t0 + ms(16), t0 + ms(24))
        );
        assert_eq!(flip_window(due, t0, refresh, true), (t0, t0 + ms(24)));
        // Late (the encoder held it up): one look, no wait.
        let late = t0 + ms(50);
        assert_eq!(flip_window(due, late, refresh, false), (late, late));
    }

    /// The loop's arithmetic over two seconds: every flip of a moving
    /// picture at the session's rate is taken, within a poll of it.
    #[test]
    fn a_moving_picture_is_taken_at_its_flips() {
        let t0 = Instant::now() + Duration::from_secs(1);
        // A 59.94 Hz picture in a 60 fps session, flips 11 ms off the grid.
        let flip = |n: u32| t0 + Duration::from_micros(11_000 + 16_683 * u64::from(n));
        let interval = Duration::from_micros(16_667);
        let (mut due, mut now, mut still, mut taken) = (t0, t0, false, vec![]);
        let mut next = 0;
        while next < 120 {
            let (from, until) = flip_window(due, now, interval, still);
            still = flip(next) > until;
            now = if still { until } else { flip(next).max(from) };
            if !still {
                taken.push(now - flip(next));
                next += 1;
            }
            due = next_due(due, now, interval, interval);
        }
        let late = taken.iter().filter(|d| !d.is_zero()).count();
        assert!(late <= 2, "{late} of 120 not at their flip: {taken:?}");
        assert!(
            now - t0 < Duration::from_millis(2_100),
            "no flip is skipped"
        );
    }

    #[test]
    fn a_flipping_compositor_shows_when_nothing_changed() {
        let mut w = FlipWatch::default();
        // Until a buffer came back, the same one may have been drawn into.
        assert!(w.changed(10));
        assert!(w.changed(10));
        assert!(w.changed(11));
        assert!(w.changed(12));
        // Triple buffering: 10 comes back, so flips are what changes it.
        assert!(w.changed(10));
        assert!(!w.changed(10), "the same buffer again: nothing new");
        assert!(w.changed(11));
        assert!(!w.changed(11));
    }

    #[test]
    fn one_new_buffer_alone_proves_no_flipping() {
        // A mode change on a front-buffer desktop: a new buffer, then the
        // new one drawn into for good.
        let mut w = FlipWatch::default();
        assert!(w.changed(1));
        assert!(w.changed(2));
        assert!(w.changed(2), "still counted as changed");
    }

    #[test]
    fn vblank_sampling_on_fast_monitors() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        // 144 Hz monitor (6.9 ms), 60 fps stream: a vblank 2 ms before the
        // due time is taken, one 5 ms before is skipped.
        let refresh = Duration::from_micros(6944);
        let due = t0 + ms(16);
        assert!(vblank_is_due(t0 + ms(14), due, refresh));
        assert!(!vblank_is_due(t0 + ms(11), due, refresh));
        assert!(vblank_is_due(t0 + ms(20), due, refresh));
        // 60 Hz monitor, 60 fps: every vblank is due even with jitter.
        let refresh = Duration::from_micros(16_667);
        assert!(vblank_is_due(t0 + ms(15), due, refresh));
    }
}
