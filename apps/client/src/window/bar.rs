//! The window and its toolbar: which events are the toolbar's and what its
//! buttons do, and the panels over the picture.

use std::sync::atomic::Ordering;
use std::time::Instant;

use winit::event::MouseButton;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::KeyCode;

use super::App;
use crate::panels::Content;
use crate::toolbar::{self, Action, Toolbar};

impl App {
    /// Ctrl+Alt+Shift+T: the toolbar takes the keyboard and the pointer,
    /// or gives them back.
    pub(super) fn toggle_toolbar(&mut self) {
        self.toolbar = toolbar::toggled(self.toolbar);
        if self.toolbar.is_open() {
            // The chord's keys are down on the host, their releases will
            // not go there.
            if let Some(input) = &self.input {
                input.release_all();
            }
            self.held.clear();
            self.capture(false);
        }
    }

    /// What the toolbar shows and its buttons do.
    pub(super) fn toolbar_buttons(&self) -> Vec<(Action, fernsicht_render::hud::Button)> {
        let monitors = self.monitors.list();
        let shown = toolbar::Shown {
            input: self.input.is_some(),
            gaming: self.gaming,
            muted: self.muted.load(Ordering::Relaxed),
            talking: self.talking.load(Ordering::Relaxed),
            latency: self.state.latency,
            fullscreen: self
                .window
                .as_ref()
                .is_some_and(|w| w.fullscreen().is_some()),
            monitors: monitors.map_or((0, 0), |m| (m.current, m.list.len())),
        };
        toolbar::buttons(&shown, self.language)
    }

    pub(super) fn toolbar_key(&mut self, event_loop: &ActiveEventLoop, code: KeyCode) {
        let key = match code {
            KeyCode::ArrowLeft => toolbar::Key::Left,
            KeyCode::ArrowRight => toolbar::Key::Right,
            KeyCode::Tab if self.modifiers.shift_key() => toolbar::Key::Left,
            KeyCode::Tab => toolbar::Key::Right,
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => toolbar::Key::Press,
            KeyCode::Escape => toolbar::Key::Close,
            _ => return,
        };
        let count = self.toolbar_buttons().len();
        let (next, pressed) = toolbar::key(self.toolbar, key, count);
        self.toolbar = next;
        if let Some(i) = pressed {
            self.press(event_loop, i);
        }
    }

    /// The pointer moved; whether that was the toolbar's and not the
    /// host's.
    pub(super) fn toolbar_moved(&mut self, at: (f64, f64)) -> bool {
        self.pointer_at = at;
        // Something is dragged on the host: up to the edge, too.
        if !self.held.is_empty() {
            return false;
        }
        let Some(w) = &self.window else { return false };
        let place = self.shown.toolbar.as_ref();
        let before = self.toolbar;
        self.toolbar = toolbar::moved(
            self.toolbar,
            at,
            w.inner_size().width,
            w.scale_factor(),
            place,
            Instant::now(),
        );
        self.redraw |= self.toolbar != before;
        self.toolbar.is_open()
    }

    /// A mouse button went down; whether that was the toolbar's.
    pub(super) fn toolbar_pressed(
        &mut self,
        event_loop: &ActiveEventLoop,
        button: MouseButton,
    ) -> bool {
        if !self.toolbar.is_open() {
            return false;
        }
        let place = self.shown.toolbar.as_ref();
        let inside = place.is_some_and(|p| p.contains(self.pointer_at));
        let hit = place.and_then(|p| p.button_at(self.pointer_at));
        match (hit, button) {
            (Some(i), MouseButton::Left) => self.press(event_loop, i),
            // Beside it: closed, and the click ends there.
            _ if !inside => self.toolbar = Toolbar::Closed,
            _ => {}
        }
        true
    }

    /// Does what the toolbar's button `i` says.
    pub(super) fn press(&mut self, event_loop: &ActiveEventLoop, i: usize) {
        let Some((action, _)) = self.toolbar_buttons().into_iter().nth(i) else {
            return;
        };
        match action {
            Action::Gaming => self.set_gaming(!self.gaming),
            Action::NextMonitor => self
                .monitors
                .request(fernsicht_client::MonitorRequest::Next),
            Action::Sound => {
                self.muted.fetch_xor(true, Ordering::Relaxed);
            }
            Action::Microphone => {
                self.talking.fetch_xor(true, Ordering::Relaxed);
            }
            Action::Latency => self.state.latency = !self.state.latency,
            Action::Fullscreen => self.toggle_fullscreen(),
            Action::Disconnect => self.close(event_loop),
        }
    }

    /// Draws the panels over the picture anew if what they show changed.
    pub(super) fn update_panels(&mut self) {
        // The pointer's moves (a thousand a second) stop here.
        if !std::mem::take(&mut self.redraw) {
            return;
        }
        let Some(w) = &self.window else { return };
        let open = self.toolbar.is_open();
        let content = Content {
            toolbar: open.then(|| {
                let buttons = self.toolbar_buttons().into_iter().map(|(_, b)| b);
                (self.title.clone(), buttons.collect(), self.toolbar.hot())
            }),
            latency: self.stats.clone().filter(|_| self.state.latency),
            notice: self.notice(),
            window: w.inner_size(),
            scale: w.scale_factor() as f32,
            language: self.language,
        };
        if let Some(panels) = self.shown.update(content) {
            self.hud.show(panels);
        }
    }

    /// What the window has to say, the more important first.
    fn notice(&self) -> Option<Vec<String>> {
        if self.away {
            return Some(vec![
                self.language.pick(
                    format!(
                        "Verbindung zu „{}“ unterbrochen – verbinde neu …",
                        self.title
                    ),
                    format!("Connection to {} lost – connecting again …", self.title),
                ),
                self.language
                    .pick(
                        "Beenden: Fenster schließen oder die Leiste (Strg+Alt+Umschalt+T)",
                        "To end it: close the window, or the toolbar (Ctrl+Alt+Shift+T)",
                    )
                    .to_owned(),
            ]);
        }
        if self.connecting {
            return Some(vec![self.language.pick(
                format!("Verbinde mit „{}“ …", self.title),
                format!("Connecting to {} …", self.title),
            )]);
        }
        if self.captured_until.is_some() {
            return Some(vec![
                self.language
                    .pick(
                        "Die Maus gehört jetzt dem Spiel",
                        "The game has the mouse now",
                    )
                    .to_owned(),
                self.language
                    .pick(
                        "Zurückholen: Strg+Alt+Umschalt+M",
                        "To get it back: Ctrl+Alt+Shift+M",
                    )
                    .to_owned(),
            ]);
        }
        if let Some(f) = &self.file {
            return Some(super::files::text(&f.file, &self.title, self.language));
        }
        self.hint_until
            .filter(|_| !self.toolbar.is_open())
            .map(|_| {
                let refused = self.refused.then(|| {
                    self.language.pick(
                        format!("Nur ansehen: „{}“ nimmt hier keine Eingaben an", self.title),
                        format!("Watching only: {} takes no input from here", self.title),
                    )
                });
                let toolbar = [
                    self.language
                        .pick("Leiste: Strg+Alt+Umschalt+T", "Toolbar: Ctrl+Alt+Shift+T")
                        .to_owned(),
                    self.language
                        .pick(
                            "oder den Zeiger oben in der Mitte kurz ruhen lassen",
                            "or rest the pointer at the middle of the upper edge",
                        )
                        .to_owned(),
                ];
                refused.into_iter().chain(toolbar).collect()
            })
    }
}
