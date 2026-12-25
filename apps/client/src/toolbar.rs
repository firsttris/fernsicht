//! The window's toolbar: when it opens and closes, what its buttons do,
//! and which picture it makes. The state changes in plain functions; the
//! window feeds them its events.
//!
//! It opens with Ctrl+Alt+Shift+T, then the keyboard is its own until it
//! closes; or when the pointer rests at the middle of the window's upper
//! edge, then it closes when the pointer leaves it and the keys keep going
//! to the host.

use std::time::{Duration, Instant};

use fernsicht_core::Language;
use fernsicht_render::hud::{Button, Rect};

/// How long the pointer rests at the edge before the toolbar opens: a
/// panel of the host's desktop up there stays usable.
const REST: Duration = Duration::from_millis(600);
/// How close to the edge, in logical pixels.
const EDGE: f64 = 4.0;
/// How far the pointer may leave the toolbar before it closes.
const LEEWAY: f64 = 40.0;

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Gaming,
    NextMonitor,
    Sound,
    Microphone,
    Latency,
    Fullscreen,
    Disconnect,
}

/// What the buttons show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// Input goes to the host (not view-only).
    pub input: bool,
    pub gaming: bool,
    pub muted: bool,
    /// The host hears this computer's microphone.
    pub talking: bool,
    pub latency: bool,
    pub fullscreen: bool,
    /// The monitor shown and how many the host has.
    pub monitors: (u8, usize),
}

/// The buttons, from left to right.
pub fn buttons(s: &Shown, language: Language) -> Vec<(Action, Button)> {
    let button = |action, label: &str, on, danger| {
        let label = label.to_owned();
        Some((action, Button { label, on, danger }))
    };
    let (current, count) = s.monitors;
    [
        s.input
            .then(|| button(Action::Gaming, "Gaming", s.gaming, false))
            .flatten(),
        (count > 1)
            .then(|| {
                let screen = language.pick("Bildschirm", "Screen");
                let label = format!("{screen} {}/{count}", current + 1);
                button(Action::NextMonitor, &label, false, false)
            })
            .flatten(),
        button(
            Action::Sound,
            language.pick("Ton", "Sound"),
            !s.muted,
            false,
        ),
        s.input
            .then(|| {
                let label = language.pick("Mikrofon", "Microphone");
                button(Action::Microphone, label, s.talking, false)
            })
            .flatten(),
        button(
            Action::Latency,
            language.pick("Latenz", "Latency"),
            s.latency,
            false,
        ),
        button(
            Action::Fullscreen,
            language.pick("Vollbild", "Fullscreen"),
            s.fullscreen,
            false,
        ),
        button(
            Action::Disconnect,
            language.pick("Trennen", "Disconnect"),
            false,
            true,
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Toolbar {
    #[default]
    Closed,
    /// Closed; since when the pointer rests at the upper edge.
    Resting(Instant),
    /// Opened by the pointer; the button under it.
    Pointer(Option<usize>),
    /// Opened with the keys; the button chosen.
    Keys(usize),
}

impl Toolbar {
    pub fn is_open(self) -> bool {
        matches!(self, Toolbar::Pointer(_) | Toolbar::Keys(_))
    }

    /// The button to mark.
    pub fn hot(self) -> Option<usize> {
        match self {
            Toolbar::Pointer(hot) => hot,
            Toolbar::Keys(at) => Some(at),
            Toolbar::Closed | Toolbar::Resting(_) => None,
        }
    }

    /// When [`rested`] opens it.
    pub fn opens_at(self) -> Option<Instant> {
        match self {
            Toolbar::Resting(since) => Some(since + REST),
            _ => None,
        }
    }
}

/// Where the toolbar is in the window, in its pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub bar: Rect,
    pub buttons: Vec<Rect>,
}

impl Place {
    pub fn button_at(&self, (x, y): (f64, f64)) -> Option<usize> {
        self.buttons
            .iter()
            .position(|b| b.contains(x as f32, y as f32))
    }

    pub fn contains(&self, (x, y): (f64, f64)) -> bool {
        self.bar.contains(x as f32, y as f32)
    }
}

/// The pointer moved to `at` in a window `width` wide.
pub fn moved(
    t: Toolbar,
    at: (f64, f64),
    width: u32,
    scale: f64,
    place: Option<&Place>,
    now: Instant,
) -> Toolbar {
    let (x, y) = at;
    match (t, place) {
        (Toolbar::Closed | Toolbar::Resting(_), _) => {
            let third = f64::from(width) / 3.0;
            let at_edge = y < EDGE * scale && (third..2.0 * third).contains(&x);
            match (at_edge, t) {
                (false, _) => Toolbar::Closed,
                (true, Toolbar::Closed) => Toolbar::Resting(now),
                (true, _) => t,
            }
        }
        (Toolbar::Pointer(_), Some(p)) => {
            let near = LEEWAY * scale;
            let (left, right) = (f64::from(p.bar.x), f64::from(p.bar.x + p.bar.width));
            let below = f64::from(p.bar.y + p.bar.height) + near;
            if (left - near..right + near).contains(&x) && y < below {
                Toolbar::Pointer(p.button_at(at))
            } else {
                Toolbar::Closed
            }
        }
        (Toolbar::Keys(chosen), Some(p)) => Toolbar::Keys(p.button_at(at).unwrap_or(chosen)),
        (_, None) => t,
    }
}

/// The pointer left the window: what it opened closes, and it rests at no
/// edge any more.
pub fn left(t: Toolbar) -> Toolbar {
    match t {
        Toolbar::Keys(_) => t,
        _ => Toolbar::Closed,
    }
}

/// Opens the toolbar when the pointer has rested long enough.
pub fn rested(t: Toolbar, now: Instant) -> Toolbar {
    match t.opens_at() {
        Some(when) if now >= when => Toolbar::Pointer(None),
        _ => t,
    }
}

/// The toolbar's chord: opens it for the keys, or closes it.
pub fn toggled(t: Toolbar) -> Toolbar {
    match t {
        Toolbar::Keys(_) => Toolbar::Closed,
        _ => Toolbar::Keys(t.hot().unwrap_or(0)),
    }
}

/// A key while the toolbar has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Press,
    Close,
}

/// What `key` does in a toolbar of `count` buttons: its state, and the
/// button pressed.
pub fn key(t: Toolbar, key: Key, count: usize) -> (Toolbar, Option<usize>) {
    let Toolbar::Keys(at) = t else {
        return (t, None);
    };
    let count = count.max(1);
    match key {
        Key::Left => (Toolbar::Keys((at + count - 1) % count), None),
        Key::Right => (Toolbar::Keys((at + 1) % count), None),
        Key::Press => (t, Some(at)),
        Key::Close => (Toolbar::Closed, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: Rect = Rect {
        x: 400.0,
        y: 14.0,
        width: 480.0,
        height: 42.0,
    };

    fn place() -> Place {
        let button = |x| Rect {
            x,
            y: 20.0,
            width: 80.0,
            height: 30.0,
        };
        Place {
            bar: BAR,
            buttons: vec![button(420.0), button(520.0)],
        }
    }

    #[test]
    fn a_pointer_that_leaves_the_window_opens_nothing() {
        let now = Instant::now();
        assert_eq!(left(Toolbar::Resting(now)), Toolbar::Closed);
        assert_eq!(left(Toolbar::Pointer(Some(1))), Toolbar::Closed);
        assert_eq!(left(Toolbar::Keys(2)), Toolbar::Keys(2));
    }

    #[test]
    fn resting_at_the_upper_edge_opens_it_and_leaving_closes_it() {
        let t0 = Instant::now();
        let go = |t, at, ms| {
            let now = t0 + Duration::from_millis(ms);
            rested(moved(t, at, 1280, 1.0, Some(&place()), now), now)
        };
        // Passing by (a panel or a tab of the host's) does nothing.
        let t = go(Toolbar::Closed, (640.0, 1.0), 0);
        assert!(!t.is_open());
        assert_eq!(go(t, (640.0, 30.0), 100), Toolbar::Closed);
        // Small moves at the edge go on resting.
        let t = go(t, (650.0, 2.0), 300);
        assert_eq!(t.opens_at(), Some(t0 + REST));
        assert!(!rested(t, t0 + Duration::from_millis(599)).is_open());
        let t = rested(t, t0 + REST);
        assert_eq!(t, Toolbar::Pointer(None));
        // Onto a button, a little outside, away.
        let t = go(t, (430.0, 30.0), 700);
        assert_eq!(t.hot(), Some(0));
        let t = go(t, (640.0, 80.0), 800);
        assert_eq!(t, Toolbar::Pointer(None));
        assert_eq!(go(t, (640.0, 300.0), 900), Toolbar::Closed);
        // Not in the corners: a window's buttons, a start menu.
        assert_eq!(go(Toolbar::Closed, (10.0, 0.0), 0), Toolbar::Closed);
        assert_eq!(go(Toolbar::Closed, (1270.0, 0.0), 0), Toolbar::Closed);
    }

    #[test]
    fn the_keys_move_press_and_close() {
        let t = toggled(Toolbar::Closed);
        assert_eq!(t, Toolbar::Keys(0));
        let (t, _) = key(t, Key::Left, 3);
        assert_eq!(t, Toolbar::Keys(2), "around the end");
        let (t, _) = key(t, Key::Right, 3);
        assert_eq!(key(t, Key::Press, 3), (t, Some(0)));
        assert_eq!(key(t, Key::Close, 3), (Toolbar::Closed, None));
        assert_eq!(toggled(t), Toolbar::Closed);
        // The pointer chooses too, but does not close it.
        let now = Instant::now();
        let t = moved(t, (530.0, 30.0), 1280, 1.0, Some(&place()), now);
        assert_eq!(t, Toolbar::Keys(1));
        let away = moved(t, (5.0, 700.0), 1280, 1.0, Some(&place()), now);
        assert_eq!(away, Toolbar::Keys(1));
        // Opened by the pointer: the keys are the host's.
        let t = Toolbar::Pointer(Some(1));
        assert_eq!(key(t, Key::Press, 3), (t, None));
        assert_eq!(toggled(t), Toolbar::Keys(1));
    }

    #[test]
    fn buttons_show_only_what_works() {
        let actions = |s: &Shown| {
            buttons(s, Language::German)
                .into_iter()
                .map(|(a, _)| a)
                .collect::<Vec<_>>()
        };
        let watching = Shown::default();
        assert_eq!(
            actions(&watching),
            [
                Action::Sound,
                Action::Latency,
                Action::Fullscreen,
                Action::Disconnect
            ]
        );
        let all = Shown {
            input: true,
            gaming: true,
            muted: true,
            monitors: (1, 2),
            ..watching
        };
        let b = buttons(&all, Language::German);
        assert_eq!((b[0].0, b[0].1.on), (Action::Gaming, true));
        assert_eq!(b[1].1.label, "Bildschirm 2/2");
        assert!(!b[2].1.on, "muted");
        assert_eq!((b[3].0, b[3].1.on), (Action::Microphone, false));
        assert!(b.last().unwrap().1.danger);
    }
}
