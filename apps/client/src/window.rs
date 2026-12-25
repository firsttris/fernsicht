//! The client's window: winit events to input for the host, the pointer
//! captured in gaming mode, and the presenter on the window's surface.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fernsicht_client::window_state::{self, Shape, WindowState};
use fernsicht_client::{
    ClientConfig, InputEvent, InputHandle, PresenterFactory, RunSummary, buttons, run_with,
};
use fernsicht_core::Language;
use fernsicht_render::vulkan::Prefer;
use fernsicht_render::vulkan::window::WindowPresenter;
use fernsicht_render::{Presenter, overlay};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{
    DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{CursorGrabMode, CursorIcon, CustomCursor, Fullscreen, Window, WindowId};

use crate::panels::Shown;
use crate::toolbar::{self, Toolbar};

mod bar;
mod files;

enum UserEvent {
    /// The client thread has ended (duration over, host gone, error).
    Done,
    /// The app switched between gaming (true) and desktop mode.
    Gaming(bool),
    /// The app's "send keys" menu: a combination for the host.
    Keys(Vec<u16>),
    /// The overlay's numbers, once a second.
    Stats(overlay::Stats),
    /// The host went away, or is back.
    Away(bool),
    /// A session begins; whether this device may only watch in it.
    Session { view_only: bool },
    /// How a file for the host goes.
    File(fernsicht_client::files::FileProgress),
}

/// How the window behaves.
pub struct Options {
    /// The host's name.
    pub title: String,
    /// What the toolbar and its notices speak.
    pub language: Language,
    /// Where the window's size is kept from one session to the next.
    pub state_file: std::path::PathBuf,
    /// Mouse, keyboard and gamepads go to the host (not view-only).
    pub send_input: bool,
    /// A click captures the pointer (relative motion for games).
    pub gaming: bool,
    /// This machine's gamepads go to the host.
    pub gamepads: bool,
    /// Mode switches and key combinations from the app.
    pub commands: crossbeam_channel::Receiver<crate::AppCommand>,
}

/// Wheel units (120 per notch) per pixel of touchpad scrolling.
const WHEEL_PER_PIXEL: f64 = 8.0;

/// How long the window says at the start where its toolbar is.
const HINT: Duration = Duration::from_secs(7);

/// [`App::shown_pointer`] while this computer's own arrow shows.
const ARROW: (u32, (u16, u16), u32) = (0, (0, 0), 0);

struct App {
    /// Passes the desktop's shortcuts (Meta, Alt+Tab) to the host.
    /// Declared before `window`, so it is dropped first: on Wayland it
    /// talks to winit's display connection, which goes with the window
    /// once the event loop is gone.
    shortcuts: Option<crate::shortcuts::ShortcutLock>,
    /// Keeps this screen on during the session. Before `window` for the
    /// same reason.
    awake: Option<crate::awake::KeepAwake>,
    /// Files dropped on the window (Wayland). Before `window`, too.
    drops: Option<crate::drops::Drops>,
    cfg: Option<ClientConfig>,
    stop: Arc<AtomicBool>,
    proxy: EventLoopProxy<UserEvent>,
    window: Option<Arc<Window>>,
    client: Option<JoinHandle<anyhow::Result<RunSummary>>>,
    error: Option<anyhow::Error>,
    /// Mouse and keyboard go to the host (not view-only).
    input: Option<Arc<InputHandle>>,
    modifiers: ModifiersState,
    /// Fractions of wheel units from touchpads, carried over.
    scroll_rest: (f64, f64),
    gaming: bool,
    /// The same for the presenter (in gaming mode frames show without
    /// waiting for the refresh, they may tear) and the app.
    tearing: Arc<AtomicBool>,
    /// The pointer is captured: motion goes to the host relatively.
    captured: bool,
    /// Fractions of pixels of relative motion, carried over.
    motion_rest: (f64, f64),
    focused: bool,
    /// The same for the gamepad thread: pads follow the focus.
    pads_focused: Arc<AtomicBool>,
    /// The host's monitors; Ctrl+Alt+Shift+←/→ switches.
    monitors: Arc<fernsicht_client::MonitorControl>,
    /// The host's pointer, shown as this window's own pointer once its
    /// hotspot is known (it then moves here at once).
    pointer: Arc<fernsicht_client::PointerShare>,
    /// The pointer image set now: serial, hotspot, scale in ‰.
    shown_pointer: Option<(u32, (u16, u16), u32)>,
    /// The window's size, for the next session.
    state: WindowState,
    /// The host's name.
    title: String,
    language: Language,
    toolbar: Toolbar,
    /// Where the pointer was last, in the window.
    pointer_at: (f64, f64),
    /// The panels over the picture, and whether they may have changed.
    shown: Shown,
    redraw: bool,
    hud: Arc<fernsicht_client::HudShare>,
    muted: Arc<AtomicBool>,
    talking: Arc<AtomicBool>,
    stats: Option<overlay::Stats>,
    /// The host is not there; the client tries to get it back.
    away: bool,
    /// No session yet: the window says so, and the pointer is its own.
    connecting: bool,
    /// The host takes no input from this device.
    refused: bool,
    /// How to get a pointer just captured back, shown until then.
    captured_until: Option<Instant>,
    /// The hint about the toolbar shows until then.
    hint_until: Option<Instant>,
    /// Files dropped here go to the host.
    files: Arc<fernsicht_client::files::FileShare>,
    file: Option<files::Shown>,
    /// Buttons held whose press went to the host: their release does too,
    /// wherever the pointer is then.
    held: Vec<u16>,
}

fn mouse_button(b: MouseButton) -> Option<u16> {
    Some(match b {
        MouseButton::Left => buttons::LEFT,
        MouseButton::Right => buttons::RIGHT,
        MouseButton::Middle => buttons::MIDDLE,
        MouseButton::Back => buttons::SIDE,
        MouseButton::Forward => buttons::EXTRA,
        MouseButton::Other(_) => return None,
    })
}

/// Runs its function when dropped, also when the thread unwinds.
struct OnDrop<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

impl App {
    fn close(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(input) = &self.input {
            input.release_all();
        }
        // Release: the network thread sends the releases queued above
        // before it says goodbye.
        self.stop.store(true, Ordering::Release);
        // Gone at once, also while the client still waits for something
        // (a name to resolve, a goodbye).
        if let Some(w) = &self.window {
            w.set_visible(false);
        }
        event_loop.exit();
    }

    /// Shows the host's pointer as this window's own while it can: with
    /// input going to the host, not captured, and the host's hotspot known.
    /// Otherwise the pointer is drawn into the picture where the host has
    /// it, a round trip later.
    fn update_pointer(&mut self, event_loop: &ActiveEventLoop) {
        let (Some(w), Some(input)) = (&self.window, &self.input) else {
            return;
        };
        if self.toolbar.is_open() {
            // An arrow for the toolbar, whatever the host's pointer is.
            if self.shown_pointer != Some(ARROW) {
                w.set_cursor(CursorIcon::Default);
                w.set_cursor_visible(true);
                self.pointer.set_shown_locally(true);
                self.shown_pointer = Some(ARROW);
            }
            return;
        }
        if self.connecting {
            return;
        }
        let Some(p) = (!self.captured).then(|| self.pointer.local()).flatten() else {
            if self.shown_pointer.take().is_some() {
                w.set_cursor_visible(false);
                self.pointer.set_shown_locally(false);
            }
            return;
        };
        let size = w.inner_size();
        let scale = input.stream_size().map_or(1.0, |s| {
            fernsicht_client::picture_scale((size.width, size.height), s, p.screen)
        });
        let key = (p.serial, p.hotspot, (scale * 1000.0).round() as u32);
        if self.shown_pointer == Some(key) {
            return;
        }
        let (width, height, hot, rgba) =
            fernsicht_client::system_cursor(&p.image, p.hotspot, scale);
        match CustomCursor::from_rgba(rgba, width, height, hot.0, hot.1) {
            Ok(source) => {
                w.set_cursor(event_loop.create_custom_cursor(source));
                w.set_cursor_visible(true);
                self.pointer.set_shown_locally(true);
                self.shown_pointer = Some(key);
            }
            Err(e) => log::debug!("pointer image: {e}"),
        }
    }

    /// Captures the pointer (locked in place, relative motion) or lets
    /// it go.
    fn capture(&mut self, on: bool) {
        let Some(w) = &self.window else { return };
        if self.input.is_none() || on == self.captured {
            return;
        }
        if on {
            let grabbed = w
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined));
            if let Err(e) = grabbed {
                log::warn!("cannot capture the pointer: {e}");
                return;
            }
            log::info!("pointer captured; Ctrl+Alt+Shift+M lets go");
        } else {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
        }
        self.captured = on;
        self.captured_until = on.then(|| Instant::now() + HINT);
        self.motion_rest = (0.0, 0.0);
        self.update_shortcuts();
    }

    /// The host takes no input from this device: the window is one that
    /// only shows, as with `--view-only`, and says so.
    fn only_watch(&mut self) {
        if self.input.is_none() {
            return;
        }
        self.set_gaming(false);
        self.input = None;
        self.held.clear();
        self.update_shortcuts();
        if let Some(w) = &self.window {
            w.set_cursor(CursorIcon::Default);
            w.set_cursor_visible(true);
        }
        self.refused = true;
        self.hint_until = Some(Instant::now() + HINT);
    }

    /// Hands the desktop's shortcuts to the host or takes them back,
    /// per [`crate::shortcuts::wanted`].
    fn update_shortcuts(&mut self) {
        let fullscreen = self
            .window
            .as_ref()
            .is_some_and(|w| w.fullscreen().is_some());
        let on = crate::shortcuts::wanted(
            self.focused,
            self.input.is_some(),
            fullscreen,
            self.captured,
        );
        if let Some(lock) = &mut self.shortcuts {
            lock.set(on);
        }
    }

    /// Notes the window's new size for the next session.
    fn resized(&mut self, size: PhysicalSize<u32>) {
        let Some(w) = &self.window else { return };
        let size: LogicalSize<f64> = size.to_logical(w.scale_factor());
        let shape = match (w.fullscreen().is_some(), w.is_maximized()) {
            (true, _) => Shape::Fullscreen,
            (false, true) => Shape::Maximized,
            (false, false) => Shape::Normal,
        };
        self.state = window_state::resized(self.state, (size.width, size.height), shape);
    }

    fn toggle_fullscreen(&self) {
        if let Some(w) = &self.window {
            let full = w.fullscreen().is_some();
            w.set_fullscreen((!full).then_some(Fullscreen::Borderless(None)));
        }
    }

    /// Client commands. With input going to the host, Esc and F11
    /// belong to the host, so the client's own keys are
    /// Ctrl+Alt+Shift+Q (quit), Ctrl+Alt+Shift+F (fullscreen) and
    /// Ctrl+Alt+Shift+←/→ (the host's other monitors) and
    /// Ctrl+Alt+Shift+T (the toolbar).
    /// Returns whether the key was used here.
    fn command(&mut self, event_loop: &ActiveEventLoop, key: &KeyEvent) -> bool {
        if key.state != ElementState::Pressed || key.repeat {
            // The toolbar has the keyboard until it closes.
            return matches!(self.toolbar, Toolbar::Keys(_));
        }
        let PhysicalKey::Code(code) = key.physical_key else {
            return false;
        };
        let chord =
            self.modifiers.control_key() && self.modifiers.alt_key() && self.modifiers.shift_key();
        if !chord && matches!(self.toolbar, Toolbar::Keys(_)) {
            self.toolbar_key(event_loop, code);
            return true;
        }
        match (self.input.is_some(), chord, code) {
            (true, true, KeyCode::KeyQ) | (false, _, KeyCode::Escape) => {
                self.close(event_loop);
                true
            }
            (true, true, KeyCode::KeyF) | (false, _, KeyCode::F11) => {
                self.toggle_fullscreen();
                true
            }
            (true, true, KeyCode::KeyM) => {
                self.capture(!self.captured);
                true
            }
            (_, true, KeyCode::KeyT) => {
                self.toggle_toolbar();
                true
            }
            (_, true, KeyCode::ArrowRight) | (false, _, KeyCode::PageDown) => {
                self.monitors
                    .request(fernsicht_client::MonitorRequest::Next);
                true
            }
            (_, true, KeyCode::ArrowLeft) | (false, _, KeyCode::PageUp) => {
                self.monitors
                    .request(fernsicht_client::MonitorRequest::Previous);
                true
            }
            _ => false,
        }
    }

    fn set_gaming(&mut self, on: bool) {
        self.gaming = on;
        self.tearing.store(on, Ordering::Relaxed);
        if !on {
            self.capture(false);
        }
    }

    fn scroll(&mut self, delta: MouseScrollDelta) -> InputEvent {
        // winit: positive = content moves right/down. Linux wheels:
        // positive = up and right. So y keeps its sign, x flips.
        let (x, y) = match delta {
            MouseScrollDelta::LineDelta(x, y) => (f64::from(x) * 120.0, f64::from(y) * 120.0),
            MouseScrollDelta::PixelDelta(p) => (p.x * WHEEL_PER_PIXEL, p.y * WHEEL_PER_PIXEL),
        };
        let (rx, ry) = (self.scroll_rest.0 - x, self.scroll_rest.1 + y);
        let (dx, dy) = (rx.trunc(), ry.trunc());
        self.scroll_rest = (rx - dx, ry - dy);
        InputEvent::Scroll {
            dx: dx as i32,
            dy: dy as i32,
        }
    }
}

/// The frame rate to ask for: `wanted`, or for 0 what the monitors show
/// (their refresh rates in mHz; the fastest, as the window may go there),
/// 0 if they do not tell.
fn frame_rate(wanted: u16, monitors: impl Iterator<Item = u32>) -> u16 {
    match wanted {
        0 => monitors.max().map_or(0, |mhz| {
            u16::try_from(((mhz + 500) / 1000).min(240)).unwrap_or(0)
        }),
        fps => fps,
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(mut cfg) = self.cfg.take() else {
            return;
        };
        cfg.fps = frame_rate(
            cfg.fps,
            (event_loop.available_monitors()).filter_map(|m| m.refresh_rate_millihertz()),
        );
        let title = format!("Fernsicht – {}", self.title);
        let attrs = Window::default_attributes()
            .with_title(&title)
            .with_inner_size(LogicalSize::new(self.state.width, self.state.height))
            .with_maximized(self.state.maximized);
        #[cfg(windows)]
        let attrs = attrs.with_window_icon(crate::icon::of_the_program());
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.error = Some(anyhow::anyhow!("create window: {e}"));
                event_loop.exit();
                return;
            }
        };
        if self.input.is_some() {
            log::info!(
                "mouse and keyboard go to the host; Ctrl+Alt+Shift+Q quits, \
                 Ctrl+Alt+Shift+F toggles fullscreen"
            );
        }
        if self.input.is_some() {
            self.shortcuts = crate::shortcuts::ShortcutLock::new(&window);
        }
        self.awake = crate::awake::KeepAwake::new(&window);
        let files = self.files.clone();
        self.drops = crate::drops::Drops::new(&window, move |path| files.send(path));
        self.hint_until = Some(Instant::now() + HINT);
        let for_presenter = window.clone();
        // Vulkan on the VAAPI decoder's GPU: its pictures import
        // without a copy; the Vulkan decoder runs on the window's GPU
        // (NVDEC pictures come through the CPU anyway).
        let prefer = match cfg.decoder {
            fernsicht_client::DecoderChoice::Nvdec => Prefer::Best,
            _ => Prefer::render_node(&cfg.render_node),
        };
        let tearing = self.tearing.clone();
        let factory: PresenterFactory = Box::new(move || {
            WindowPresenter::new(for_presenter, &title, prefer, tearing)
                .map(|p| Box::new(p) as Box<dyn Presenter>)
        });
        let (stop, proxy) = (self.stop.clone(), self.proxy.clone());
        self.client = Some(std::thread::spawn(move || {
            // Also when the session panics: the window closes instead
            // of freezing, and the panic shows at the join.
            let _done = OnDrop(Some(move || {
                let _ = proxy.send_event(UserEvent::Done);
            }));
            run_with(cfg, stop, factory)
        }));
        self.window = Some(window);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let until = |f: &Option<files::Shown>| f.as_ref().and_then(|f| f.until);
        let hints = |w: &Self| (w.toolbar, w.hint_until, w.captured_until, until(&w.file));
        let before = hints(self);
        self.toolbar = toolbar::rested(self.toolbar, now);
        self.hint_until = self.hint_until.filter(|t| *t > now);
        self.captured_until = self.captured_until.filter(|t| *t > now);
        self.file.take_if(|f| f.until.is_some_and(|t| t <= now));
        self.redraw |= before != hints(self);
        self.update_panels();
        self.update_pointer(event_loop);
        // The next time something changes without an event.
        let next = (self.toolbar.opens_at().into_iter())
            .chain(self.hint_until)
            .chain(self.captured_until)
            .chain(until(&self.file));
        event_loop.set_control_flow(match next.min() {
            Some(when) => ControlFlow::WaitUntil(when),
            None => ControlFlow::Wait,
        });
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        self.redraw |= !matches!(event, WindowEvent::CursorMoved { .. });
        match event {
            WindowEvent::CloseRequested => self.close(event_loop),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::Focused(false) => {
                // Keys released while another window has the focus never
                // reach us: let go of everything now.
                if let Some(input) = &self.input {
                    input.release_all();
                }
                self.focused = false;
                self.held.clear();
                self.toolbar = Toolbar::Closed;
                self.pads_focused.store(false, Ordering::Release);
                self.capture(false);
                self.update_shortcuts();
            }
            WindowEvent::Focused(true) => {
                self.focused = true;
                self.pads_focused.store(true, Ordering::Release);
                self.update_shortcuts();
            }
            // Entering or leaving fullscreen shows as a new size.
            WindowEvent::Resized(size) => {
                self.update_shortcuts();
                self.resized(size);
            }
            WindowEvent::KeyboardInput { event: key, .. } => {
                if self.command(event_loop, &key) {
                    return;
                }
                if let Some(input) = &self.input
                    && let Some(code) = crate::keycode::evdev(key.physical_key)
                {
                    input.push(InputEvent::Key {
                        code,
                        pressed: key.state == ElementState::Pressed,
                    });
                }
            }
            WindowEvent::CursorMoved { position, .. } if !self.captured => {
                if self.toolbar_moved((position.x, position.y)) {
                    return;
                }
                if let (Some(input), Some(w)) = (&self.input, &self.window) {
                    let size = w.inner_size();
                    if let Some(e) =
                        input.pointer_at((position.x, position.y), (size.width, size.height))
                    {
                        input.push(e);
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => {
                let before = self.toolbar;
                self.toolbar = toolbar::left(before);
                self.redraw |= before != self.toolbar;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if state == ElementState::Pressed && self.toolbar_pressed(event_loop, button) {
                    return;
                }
                // In gaming mode the first click captures the pointer
                // and stays here. A release still goes on: the button
                // may have been pressed before the pointer was let go
                // (Ctrl+Alt+Shift+M), and must not stay down on the
                // host (a release of a button that is up does nothing).
                if self.gaming
                    && !self.captured
                    && self.input.is_some()
                    && state == ElementState::Pressed
                {
                    self.capture(true);
                    return;
                }
                if let (Some(input), Some(code)) = (&self.input, mouse_button(button)) {
                    self.held.retain(|&b| b != code);
                    if state == ElementState::Pressed {
                        self.held.push(code);
                    }
                    input.push(InputEvent::Button {
                        code,
                        pressed: state == ElementState::Pressed,
                    });
                }
            }
            WindowEvent::MouseWheel { delta, .. }
                if self.input.is_some() && !self.toolbar.is_open() =>
            {
                let e = self.scroll(delta);
                if let (Some(input), InputEvent::Scroll { dx, dy }) = (&self.input, e)
                    && (dx != 0 || dy != 0)
                {
                    input.push(e);
                }
            }
            // X11; on Wayland winit has no drag and drop (`drops`).
            WindowEvent::DroppedFile(path) => self.files.send(path),
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let (true, Some(input), DeviceEvent::MouseMotion { delta }) =
            (self.captured, &self.input, event)
        {
            let (rx, ry) = (self.motion_rest.0 + delta.0, self.motion_rest.1 + delta.1);
            let (dx, dy) = (rx.trunc(), ry.trunc());
            self.motion_rest = (rx - dx, ry - dy);
            if dx != 0.0 || dy != 0.0 {
                input.push(InputEvent::MouseRel {
                    dx: dx as i32,
                    dy: dy as i32,
                });
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, e: UserEvent) {
        self.redraw = true;
        match e {
            UserEvent::Done => event_loop.exit(),
            UserEvent::Keys(codes) => {
                if let Some(input) = &self.input {
                    for e in fernsicht_client::chord_events(&codes) {
                        input.push(e);
                    }
                }
            }
            UserEvent::Gaming(on) => self.set_gaming(on),
            UserEvent::Stats(s) => self.stats = Some(s),
            UserEvent::Away(away) => self.away = away,
            UserEvent::Session { view_only } => {
                self.connecting = false;
                if self.shown_pointer.is_none() && self.input.is_some() {
                    // From now on the host's pointer is drawn in the
                    // picture instead, until the window can show it as its
                    // own (`update_pointer`).
                    if let Some(w) = &self.window {
                        w.set_cursor_visible(false);
                    }
                }
                if view_only {
                    self.only_watch();
                }
            }
            UserEvent::File(f) => self.file = Some(files::shown(f, Instant::now())),
        }
    }
}

/// Runs the client in a window until it is closed, the client ends or
/// `stop` is set.
pub fn run(
    mut cfg: ClientConfig,
    options: Options,
    stop: Arc<AtomicBool>,
) -> anyhow::Result<RunSummary> {
    let input = options.send_input.then(|| Arc::new(InputHandle::default()));
    cfg.input = input.clone();
    let monitors = cfg.monitors.clone();
    let pointer = cfg.pointer.clone();
    let (hud, muted, talking) = (cfg.hud.clone(), cfg.muted.clone(), cfg.talking.clone());
    let tearing = cfg.gaming.clone();
    tearing.store(options.gaming, Ordering::Relaxed);
    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    // Mode switches from the app arrive on another thread.
    let proxy = event_loop.create_proxy();
    let commands = options.commands;
    std::thread::spawn(move || {
        for command in commands {
            let event = match command {
                crate::AppCommand::Mode(gaming) => UserEvent::Gaming(gaming),
                crate::AppCommand::Keys(codes) => UserEvent::Keys(codes),
            };
            if proxy.send_event(event).is_err() {
                return;
            }
        }
    });
    let proxy = event_loop.create_proxy();
    hud.on_away(move |away| {
        let _ = proxy.send_event(UserEvent::Away(away));
    });
    let proxy = event_loop.create_proxy();
    hud.on_session(move |view_only| {
        let _ = proxy.send_event(UserEvent::Session { view_only });
    });
    let proxy = event_loop.create_proxy();
    hud.on_stats(move |s| {
        let _ = proxy.send_event(UserEvent::Stats(s));
    });
    let proxy = event_loop.create_proxy();
    let files = cfg.files.clone();
    files.on_progress(move |f| {
        let _ = proxy.send_event(UserEvent::File(f.clone()));
    });
    let pads_focused = Arc::new(AtomicBool::new(false));
    let _gamepads = match (&input, options.gamepads) {
        (Some(input), true) => fernsicht_input::gamepad::Gamepads::start(
            "/dev/input".into(),
            true,
            fernsicht_client::pad_events_while_focused(input.clone(), pads_focused.clone()),
        )
        .map_err(|e| log::warn!("no gamepads: {e}"))
        .ok()
        .map(|pads| {
            log::info!("gamepads through {}", pads.backend());
            // The host's games rumble the pads here.
            let pads = Arc::new(pads);
            let to = pads.clone();
            input.set_rumble(Arc::new(move |r| to.rumble(r)));
            pads
        }),
        _ => None,
    };
    let opened = window_state::load(&options.state_file);
    let mut app = App {
        cfg: Some(cfg),
        stop,
        proxy: event_loop.create_proxy(),
        window: None,
        client: None,
        error: None,
        input,
        modifiers: ModifiersState::empty(),
        scroll_rest: (0.0, 0.0),
        gaming: options.gaming,
        tearing,
        captured: false,
        motion_rest: (0.0, 0.0),
        focused: false,
        pads_focused,
        shortcuts: None,
        awake: None,
        drops: None,
        monitors,
        pointer,
        shown_pointer: None,
        state: opened,
        title: options.title,
        language: options.language,
        toolbar: Toolbar::Closed,
        pointer_at: (0.0, 0.0),
        shown: Shown::default(),
        redraw: true,
        hud,
        muted,
        talking,
        stats: None,
        away: false,
        connecting: true,
        refused: false,
        captured_until: None,
        hint_until: None,
        files,
        file: None,
        held: Vec::new(),
    };
    event_loop.run_app(&mut app)?;
    if app.state != opened
        && let Err(e) = window_state::save(&options.state_file, &app.state)
    {
        log::warn!("remembering the window's size: {e}");
    }
    app.stop.store(true, Ordering::Relaxed);
    if let Some(e) = app.error {
        return Err(e);
    }
    let client = app
        .client
        .take()
        .ok_or_else(|| anyhow::anyhow!("no window was opened"))?;
    #[cfg(windows)]
    answer_until_done(&client);
    client.join().expect("client thread panicked")
}

/// Lets the session's thread finish what it does with the window: on
/// Windows a new title, and what drivers do for a swapchain, are messages
/// to the window's thread, and the sender waits for the answer. Looking for
/// messages answers them (PeekMessageW: "dispatches incoming nonqueued
/// messages"), so neither thread waits for the other forever.
#[cfg(windows)]
fn answer_until_done<T>(client: &JoinHandle<T>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, PM_NOREMOVE, PeekMessageW};
    while !client.is_finished() {
        let mut message = MSG::default();
        // SAFETY: the out-pointer is a local; nothing is taken from the queue.
        unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_rate_follows_the_fastest_monitor() {
        // 59.94 Hz is a 60 fps session: one flip a frame.
        assert_eq!(frame_rate(0, [59_940].into_iter()), 60);
        assert_eq!(frame_rate(0, [59_940, 143_856].into_iter()), 144);
        assert_eq!(frame_rate(30, [143_856].into_iter()), 30);
        assert_eq!(frame_rate(0, std::iter::empty()), 0);
    }

    #[test]
    fn a_panicking_session_still_closes_the_window() {
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            let _done = OnDrop(Some(move || tx.send("done").unwrap()));
            panic!("the session broke");
        });
        assert!(t.join().is_err());
        assert_eq!(rx.recv().unwrap(), "done");
    }
}
