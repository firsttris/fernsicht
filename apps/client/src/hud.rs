//! What the window wants shown over the picture, shared with the present
//! thread, which draws it: with the next frame, or at once with the last
//! picture when no frame comes (a host that is away).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use crossbeam_channel::{Receiver, Sender, bounded};
use fernsicht_render::overlay::Stats;
use fernsicht_render::{PANELS, Panel};

type OnStats = Box<dyn Fn(Stats) + Send + Sync>;
type OnAway = Box<dyn Fn(bool) + Send + Sync>;
type OnSession = Box<dyn Fn(bool) + Send + Sync>;

/// The panels over the picture, by place.
pub type Panels = [Option<Panel>; PANELS];

/// The panels, and the overlay's numbers on their way to the window.
pub struct HudShare {
    panels: Mutex<Panels>,
    /// Filled when a panel changed: one entry is enough.
    changed: (Sender<()>, Receiver<()>),
    on_stats: OnceLock<OnStats>,
    /// The host is away, and who wants to know.
    away: AtomicBool,
    on_away: Mutex<Vec<OnAway>>,
    on_session: OnceLock<OnSession>,
}

impl Default for HudShare {
    fn default() -> Self {
        Self {
            panels: Mutex::default(),
            changed: bounded(1),
            on_stats: OnceLock::new(),
            away: AtomicBool::new(false),
            on_away: Mutex::default(),
            on_session: OnceLock::new(),
        }
    }
}

impl std::fmt::Debug for HudShare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HudShare").finish_non_exhaustive()
    }
}

impl HudShare {
    /// Shows these panels from now on.
    pub fn show(&self, panels: Panels) {
        *self.panels.lock().unwrap_or_else(|e| e.into_inner()) = panels;
        // Full: the present thread has not looked since the last change.
        let _ = self.changed.0.try_send(());
    }

    /// Hands the overlay's numbers to `f`, about once a second, on the
    /// present thread. The first caller counts.
    pub fn on_stats(&self, f: impl Fn(Stats) + Send + Sync + 'static) {
        let _ = self.on_stats.set(Box::new(f));
    }

    pub(crate) fn tell_stats(&self, stats: impl FnOnce() -> Stats) {
        if let Some(f) = self.on_stats.get() {
            f(stats());
        }
    }

    /// Tells `f` on the network thread when a session starts, and whether
    /// this device may only watch in it. The first caller counts.
    pub fn on_session(&self, f: impl Fn(bool) + Send + Sync + 'static) {
        let _ = self.on_session.set(Box::new(f));
    }

    pub(crate) fn tell_session(&self, view_only: bool) {
        if let Some(f) = self.on_session.get() {
            f(view_only);
        }
    }

    /// Tells `f` on the network thread when the host goes away (true: the
    /// picture stands still, the client tries to get it back) and when it
    /// is there again.
    pub fn on_away(&self, f: impl Fn(bool) + Send + Sync + 'static) {
        self.on_away
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Box::new(f));
    }

    /// Called with every turn of the network thread: only a change goes
    /// further than one load.
    pub(crate) fn set_away(&self, away: bool) {
        if self.away.load(Ordering::Relaxed) == away {
            return;
        }
        self.away.store(away, Ordering::Relaxed);
        for f in self
            .on_away
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            f(away);
        }
    }

    /// What to draw over this frame. The lock is held for a copy of a few
    /// pointers, by the window only when a panel changes.
    pub(crate) fn panels(&self) -> Panels {
        self.panels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Yields when the panels changed.
    pub(crate) fn changes(&self) -> &Receiver<()> {
        &self.changed.1
    }
}
