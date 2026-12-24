//! What the window wants shown over the picture, shared with the present
//! thread, which draws it: with the next frame, or at once with the last
//! picture when no frame comes (a host that is away).

use std::sync::{Mutex, OnceLock};

use crossbeam_channel::{Receiver, Sender, bounded};
use fernsicht_render::overlay::Stats;
use fernsicht_render::{PANELS, Panel};

type OnStats = Box<dyn Fn(Stats) + Send + Sync>;

/// The panels over the picture, by place.
pub type Panels = [Option<Panel>; PANELS];

/// The panels, and the overlay's numbers on their way to the window.
pub struct HudShare {
    panels: Mutex<Panels>,
    /// Filled when a panel changed: one entry is enough.
    changed: (Sender<()>, Receiver<()>),
    on_stats: OnceLock<OnStats>,
}

impl Default for HudShare {
    fn default() -> Self {
        Self {
            panels: Mutex::default(),
            changed: bounded(1),
            on_stats: OnceLock::new(),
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
