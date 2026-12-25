//! Gamepads on the client, read straight from the kernel (evdev, no
//! extra library), as protocol events for up to [`MAX_PADS`] pads.
//!
//! Every pad with face buttons and a stick counts. Sticks, triggers and
//! the d-pad are scaled to the protocol's ranges whatever the device
//! reports; d-pads as buttons and digital triggers become axes. Buttons
//! travel by position (`BTN_SOUTH` = bottom); pads with the `xpad`
//! layout, where X and Y are swapped, are turned around.
//!
//! Our own virtual pads (the host's, if client and host share a machine)
//! are skipped, or they would feed themselves. Pads come and go: the
//! directory is looked at again every two seconds, and a pad that is
//! unplugged leaves its buttons released and sticks centered.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use fernsicht_proto::{BTN_PAD_FIRST, BTN_PAD_LAST, InputEvent, PadAxis};

#[cfg(not(windows))]
mod evdev;
#[cfg(not(windows))]
pub use evdev::is_own_device;

/// On Windows no host runs beside the client.
#[cfg(windows)]
pub fn is_own_device(_path: &str) -> bool {
    false
}

pub(crate) const EV_KEY: u16 = 0x01;
pub(crate) const EV_ABS: u16 = 0x03;
pub(crate) const BTN_SOUTH: u16 = 0x130;
pub(crate) const BTN_NORTH: u16 = 0x133;
pub(crate) const BTN_WEST: u16 = 0x134;
pub(crate) const BTN_TL2: u16 = 0x138;
pub(crate) const BTN_TR2: u16 = 0x139;
pub(crate) const BTN_DPAD_UP: u16 = 0x220;
pub(crate) const BTN_DPAD_DOWN: u16 = 0x221;
pub(crate) const BTN_DPAD_LEFT: u16 = 0x222;
pub(crate) const BTN_DPAD_RIGHT: u16 = 0x223;
pub(crate) const ABS_X: u16 = 0x00;
pub(crate) const ABS_Y: u16 = 0x01;
pub(crate) const ABS_Z: u16 = 0x02;
pub(crate) const ABS_RX: u16 = 0x03;
pub(crate) const ABS_RY: u16 = 0x04;
pub(crate) const ABS_RZ: u16 = 0x05;
const ABS_GAS: u16 = 0x09;
const ABS_BRAKE: u16 = 0x0a;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

/// One device axis and how it maps to the protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisMap {
    pub axis: PadAxis,
    pub min: i32,
    pub max: i32,
}

/// What a device reports and how to read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mapping {
    /// Device axis code → protocol axis.
    pub axes: BTreeMap<u16, AxisMap>,
    /// X and Y are swapped (the `xpad` layout).
    pub swap_xy: bool,
    /// Triggers only as buttons (no analog trigger axes).
    pub digital_triggers: bool,
}

impl Mapping {
    /// The mapping for a device with these axes (code → (min, max)).
    ///
    /// Xbox-style pads put the right stick on RX/RY and the triggers on
    /// Z/RZ; generic (DirectInput, HID) pads without RX/RY have the right
    /// stick on Z/RZ and their triggers, if analog, on BRAKE/GAS. Each
    /// protocol axis takes the first device axis that has it, so two
    /// device axes never fight over one.
    pub fn new(abs: &BTreeMap<u16, (i32, i32)>, swap_xy: bool) -> Self {
        let has = |code| abs.get(&code).is_some_and(|&(min, max)| max > min);
        let right_on_z = !has(ABS_RX) && !has(ABS_RY) && (has(ABS_Z) || has(ABS_RZ));
        let (right_x, right_y): (&[u16], &[u16]) = if right_on_z {
            (&[ABS_Z], &[ABS_RZ])
        } else {
            (&[ABS_RX], &[ABS_RY])
        };
        let (left_trigger, right_trigger): (&[u16], &[u16]) = if right_on_z {
            (&[ABS_BRAKE], &[ABS_GAS])
        } else {
            (&[ABS_Z, ABS_BRAKE], &[ABS_RZ, ABS_GAS])
        };
        let sources: [(PadAxis, &[u16]); 8] = [
            (PadAxis::LeftX, &[ABS_X]),
            (PadAxis::LeftY, &[ABS_Y]),
            (PadAxis::RightX, right_x),
            (PadAxis::RightY, right_y),
            (PadAxis::LeftTrigger, left_trigger),
            (PadAxis::RightTrigger, right_trigger),
            (PadAxis::DpadX, &[ABS_HAT0X]),
            (PadAxis::DpadY, &[ABS_HAT0Y]),
        ];
        let axes: BTreeMap<u16, AxisMap> = sources
            .iter()
            .filter_map(|&(axis, codes)| {
                let code = *codes.iter().find(|&&c| has(c))?;
                let (min, max) = abs[&code];
                Some((code, AxisMap { axis, min, max }))
            })
            .collect();
        let analog = |a| axes.values().any(|m: &AxisMap| m.axis == a);
        let digital_triggers = !analog(PadAxis::LeftTrigger) && !analog(PadAxis::RightTrigger);
        Self {
            axes,
            swap_xy,
            digital_triggers,
        }
    }
}

/// A device value scaled into the protocol axis's range.
pub fn scale(m: &AxisMap, value: i32) -> i32 {
    let r = m.axis.range();
    let (lo, hi) = (i64::from(*r.start()), i64::from(*r.end()));
    if m.axis == PadAxis::DpadX || m.axis == PadAxis::DpadY {
        return value.signum();
    }
    let v = i64::from(value.clamp(m.min, m.max));
    let span = i64::from(m.max) - i64::from(m.min);
    (lo + (v - i64::from(m.min)) * (hi - lo) / span) as i32
}

/// The state of one pad, to turn device events into protocol events and
/// to let go of everything when it is unplugged. Fixed fields: events come
/// hundreds of times a second, and none allocates.
#[derive(Debug, Default)]
pub struct PadState {
    /// Buttons held, bit `code - BTN_PAD_FIRST`.
    held: u16,
    /// Protocol axes away from rest, in the order of [`AXES`].
    axes: [i32; AXES.len()],
    /// D-pad buttons held (pads that report it as buttons), bit
    /// `code - BTN_DPAD_UP`.
    dpad: u8,
}

/// The protocol's axes, in the order they are let go of.
const AXES: [PadAxis; 8] = [
    PadAxis::LeftX,
    PadAxis::LeftY,
    PadAxis::RightX,
    PadAxis::RightY,
    PadAxis::LeftTrigger,
    PadAxis::RightTrigger,
    PadAxis::DpadX,
    PadAxis::DpadY,
];

fn axis_slot(axis: PadAxis) -> usize {
    AXES.iter()
        .position(|&a| a == axis)
        .expect("every axis is listed")
}

impl PadState {
    /// The protocol events for one device event (`kind`, `code`, `value`),
    /// handed to `emit`.
    pub fn translate(
        &mut self,
        map: &Mapping,
        pad: u8,
        kind: u16,
        code: u16,
        value: i32,
        mut emit: impl FnMut(InputEvent),
    ) {
        let mut axis = |state: &mut Self, axis: PadAxis, v: i32| {
            let slot = &mut state.axes[axis_slot(axis)];
            if *slot != v {
                *slot = v;
                emit(InputEvent::PadAxis {
                    pad,
                    axis,
                    value: v,
                });
            }
        };
        match (kind, code) {
            (EV_ABS, _) => {
                if let Some(m) = map.axes.get(&code) {
                    axis(self, m.axis, scale(m, value));
                }
            }
            (EV_KEY, BTN_TL2 | BTN_TR2) => {
                if map.digital_triggers {
                    let a = if code == BTN_TL2 {
                        PadAxis::LeftTrigger
                    } else {
                        PadAxis::RightTrigger
                    };
                    axis(self, a, if value != 0 { 255 } else { 0 });
                }
            }
            (EV_KEY, BTN_DPAD_UP..=BTN_DPAD_RIGHT) => {
                let bit = 1u8 << (code - BTN_DPAD_UP);
                if value != 0 {
                    self.dpad |= bit;
                } else {
                    self.dpad &= !bit;
                }
                let held = |c: u16| i32::from(self.dpad & (1 << (c - BTN_DPAD_UP)) != 0);
                let x = held(BTN_DPAD_RIGHT) - held(BTN_DPAD_LEFT);
                let y = held(BTN_DPAD_DOWN) - held(BTN_DPAD_UP);
                axis(self, PadAxis::DpadX, x);
                axis(self, PadAxis::DpadY, y);
            }
            (EV_KEY, BTN_PAD_FIRST..=BTN_PAD_LAST) => {
                let code = match (map.swap_xy, code) {
                    (true, BTN_NORTH) => BTN_WEST,
                    (true, BTN_WEST) => BTN_NORTH,
                    _ => code,
                };
                // value 2 is the kernel's key repeat: not a change.
                let pressed = match value {
                    0 => false,
                    1 => true,
                    _ => return,
                };
                let bit = 1u16 << (code - BTN_PAD_FIRST);
                if pressed == (self.held & bit != 0) {
                    return;
                }
                if pressed {
                    self.held |= bit;
                } else {
                    self.held &= !bit;
                }
                emit(InputEvent::PadButton { pad, code, pressed });
            }
            _ => {}
        }
    }

    /// Everything released and centered (the pad went away).
    pub fn release(&mut self, pad: u8) -> Vec<InputEvent> {
        let held = std::mem::take(&mut self.held);
        let axes = std::mem::take(&mut self.axes);
        self.dpad = 0;
        let buttons = (BTN_PAD_FIRST..=BTN_PAD_LAST)
            .filter(|c| held & (1 << (c - BTN_PAD_FIRST)) != 0)
            .map(|code| InputEvent::PadButton {
                pad,
                code,
                pressed: false,
            });
        let moved = AXES
            .iter()
            .zip(axes)
            .filter(|(_, v)| *v != 0)
            .map(|(&axis, _)| InputEvent::PadAxis {
                pad,
                axis,
                value: 0,
            });
        buttons.chain(moved).collect()
    }
}

/// Reads the machine's gamepads on a thread until dropped: through SDL3
/// where it loads ([`crate::sdl`]: its controller database, rumble),
/// else from evdev.
pub struct Gamepads {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// Which backend reads them ("SDL" or "evdev").
    backend: &'static str,
    /// Rumble goes to SDL's thread (none with evdev).
    rumbles: Option<crate::sdl::Rumbles>,
}

impl Gamepads {
    /// Watches the machine's pads (evdev: in `dir`, `/dev/input`) and
    /// hands every pad event to `sink`. `skip_own`: leave out Fernsicht's
    /// own virtual devices.
    pub fn start(
        dir: PathBuf,
        skip_own: bool,
        sink: impl FnMut(InputEvent) + Send + 'static,
    ) -> std::io::Result<Self> {
        let sdl = std::env::var_os("FERNSICHT_NO_SDL").is_none();
        Self::spawn(dir, skip_own, sdl, sink)
    }

    /// [`Self::start`] with evdev only.
    #[cfg(not(windows))]
    pub fn evdev(
        dir: PathBuf,
        skip_own: bool,
        sink: impl FnMut(InputEvent) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn(dir, skip_own, false, sink)
    }

    fn spawn(
        dir: PathBuf,
        skip_own: bool,
        sdl_wanted: bool,
        mut sink: impl FnMut(InputEvent) + Send + 'static,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let (rumbles, rumble_rx) = crate::sdl::rumble_channel();
        let (ready_tx, ready) = std::sync::mpsc::channel();
        // The pads' input goes out from here: as hot as the network's.
        let thread = fernsicht_core::thread::spawn_hot("gamepads", move || {
            if sdl_wanted {
                match crate::sdl::run(skip_own, &s, rumble_rx, &ready_tx, &mut sink) {
                    Ok(()) => return,
                    Err(e) => log::info!("gamepads not through SDL: {e}"),
                }
            }
            #[cfg(windows)]
            let _ = (dir, ready_tx.send(Err("gamepads need SDL3".into())));
            #[cfg(not(windows))]
            {
                let _ = ready_tx.send(Ok("evdev"));
                evdev::read_pads(&dir, skip_own, &s, &mut sink);
            }
        })?;
        let backend = ready
            .recv()
            .map_err(|_| std::io::Error::other("the gamepad thread ended"))?
            .map_err(std::io::Error::other)?;
        Ok(Self {
            stop,
            thread: Some(thread),
            backend,
            rumbles: (backend == "SDL").then_some(rumbles),
        })
    }

    pub fn backend(&self) -> &'static str {
        self.backend
    }

    /// Plays `r` on the client's pad (SDL only; evdev pads stay still).
    pub fn rumble(&self, r: crate::sdl::Rumble) {
        if let Some(rumbles) = &self.rumbles
            && rumbles.tx.send(r).is_ok()
        {
            rumbles.waker.wake();
        }
    }
}

impl Drop for Gamepads {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Whether a device name is one of Fernsicht's virtual devices (the
/// host's pads, if client and host share a machine).
pub fn is_own(name: &str) -> bool {
    name.starts_with("Fernsicht")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The events one device event makes.
    fn events(
        s: &mut PadState,
        m: &Mapping,
        pad: u8,
        kind: u16,
        code: u16,
        value: i32,
    ) -> Vec<InputEvent> {
        let mut out = Vec::new();
        s.translate(m, pad, kind, code, value, |e| out.push(e));
        out
    }

    /// An Xbox-like pad: sticks ±32768, triggers 0..1023, hat.
    fn xbox(swap: bool) -> Mapping {
        let abs = [
            (ABS_X, (-32768, 32767)),
            (ABS_Y, (-32768, 32767)),
            (ABS_RX, (-32768, 32767)),
            (ABS_RY, (-32768, 32767)),
            (ABS_Z, (0, 1023)),
            (ABS_RZ, (0, 1023)),
            (ABS_HAT0X, (-1, 1)),
            (ABS_HAT0Y, (-1, 1)),
            (0x28, (0, 255)), // ABS_MISC: not ours
        ]
        .into_iter()
        .collect();
        Mapping::new(&abs, swap)
    }

    #[test]
    fn axes_are_scaled_to_the_protocol() {
        let m = xbox(false);
        assert_eq!(m.axes.len(), 8);
        assert!(!m.digital_triggers);
        let lx = m.axes[&ABS_X];
        assert_eq!(scale(&lx, -32768), -32768);
        assert_eq!(scale(&lx, 32767), 32767);
        let lt = m.axes[&ABS_Z];
        assert_eq!(scale(&lt, 1023), 255);
        assert_eq!(scale(&lt, 0), 0);
        assert_eq!(scale(&lt, 5000), 255, "clamped");
        // A PlayStation-like stick 0..255, centered at 128.
        let ps = AxisMap {
            axis: PadAxis::LeftX,
            min: 0,
            max: 255,
        };
        assert_eq!(scale(&ps, 0), -32768);
        assert_eq!(scale(&ps, 255), 32767);
        assert!(scale(&ps, 128).abs() < 200);
        let hat = m.axes[&ABS_HAT0Y];
        assert_eq!(scale(&hat, -1), -1);
        assert_eq!(scale(&hat, 1), 1);
        // A device axis with no range is left out.
        let flat = Mapping::new(&[(ABS_X, (0, 0))].into_iter().collect(), false);
        assert!(flat.axes.is_empty());
    }

    #[test]
    fn events_become_protocol_events() {
        let m = xbox(false);
        let mut s = PadState::default();
        let t = |s: &mut PadState, kind, code, value| events(s, &m, 1, kind, code, value);
        assert_eq!(
            t(&mut s, EV_KEY, BTN_SOUTH, 1),
            [InputEvent::PadButton {
                pad: 1,
                code: BTN_SOUTH,
                pressed: true
            }]
        );
        assert!(t(&mut s, EV_KEY, BTN_SOUTH, 2).is_empty(), "key repeat");
        assert!(t(&mut s, EV_KEY, BTN_SOUTH, 1).is_empty(), "no change");
        assert_eq!(
            t(&mut s, EV_ABS, ABS_RZ, 1023),
            [InputEvent::PadAxis {
                pad: 1,
                axis: PadAxis::RightTrigger,
                value: 255
            }]
        );
        assert!(t(&mut s, EV_ABS, ABS_RZ, 1023).is_empty(), "no change");
        assert!(t(&mut s, EV_ABS, 0x28, 7).is_empty(), "unknown axis");
        assert!(t(&mut s, EV_KEY, 0x110, 1).is_empty(), "not a pad button");
        assert!(t(&mut s, 0x00, 0, 0).is_empty(), "SYN");
        // With analog triggers, the digital trigger buttons say nothing.
        assert!(t(&mut s, EV_KEY, BTN_TL2, 1).is_empty());
        // Unplugged: everything back.
        let mut released = s.release(1);
        released.sort_by_key(|e| format!("{e:?}"));
        assert_eq!(
            released,
            [
                InputEvent::PadAxis {
                    pad: 1,
                    axis: PadAxis::RightTrigger,
                    value: 0
                },
                InputEvent::PadButton {
                    pad: 1,
                    code: BTN_SOUTH,
                    pressed: false
                },
            ]
        );
        assert!(s.release(1).is_empty());
    }

    #[test]
    fn xpad_layout_is_turned_into_positions() {
        let m = xbox(true);
        let mut s = PadState::default();
        assert_eq!(
            events(&mut s, &m, 0, EV_KEY, BTN_NORTH, 1),
            [InputEvent::PadButton {
                pad: 0,
                code: BTN_WEST,
                pressed: true
            }]
        );
        assert_eq!(
            events(&mut s, &m, 0, EV_KEY, BTN_WEST, 1),
            [InputEvent::PadButton {
                pad: 0,
                code: BTN_NORTH,
                pressed: true
            }]
        );
    }

    #[test]
    fn a_generic_pad_has_its_right_stick_on_z() {
        // DirectInput layout (8BitDo in D-mode, many USB pads): no RX/RY,
        // the right stick on Z/RZ, triggers as buttons.
        let stick = (0, 255);
        let m = Mapping::new(
            &[
                (ABS_X, stick),
                (ABS_Y, stick),
                (ABS_Z, stick),
                (ABS_RZ, stick),
            ]
            .into_iter()
            .collect(),
            false,
        );
        assert_eq!(m.axes[&ABS_Z].axis, PadAxis::RightX);
        assert_eq!(m.axes[&ABS_RZ].axis, PadAxis::RightY);
        assert!(m.digital_triggers);
        // With analog triggers on BRAKE/GAS.
        let m = Mapping::new(
            &[
                (ABS_Z, stick),
                (ABS_RZ, stick),
                (ABS_BRAKE, stick),
                (ABS_GAS, stick),
            ]
            .into_iter()
            .collect(),
            false,
        );
        assert_eq!(m.axes[&ABS_BRAKE].axis, PadAxis::LeftTrigger);
        assert_eq!(m.axes[&ABS_GAS].axis, PadAxis::RightTrigger);
        assert!(!m.digital_triggers);
    }

    #[test]
    fn one_device_axis_per_protocol_axis() {
        // An Xbox pad that also reports BRAKE/GAS: Z/RZ are the triggers,
        // BRAKE/GAS are left out instead of fighting over them.
        let full = (0, 1023);
        let m = Mapping::new(
            &[
                (ABS_RX, (-32768, 32767)),
                (ABS_RY, (-32768, 32767)),
                (ABS_Z, full),
                (ABS_RZ, full),
                (ABS_BRAKE, full),
                (ABS_GAS, full),
            ]
            .into_iter()
            .collect(),
            false,
        );
        assert_eq!(m.axes[&ABS_Z].axis, PadAxis::LeftTrigger);
        assert_eq!(m.axes[&ABS_RZ].axis, PadAxis::RightTrigger);
        assert!(!m.axes.contains_key(&ABS_BRAKE) && !m.axes.contains_key(&ABS_GAS));
    }

    #[test]
    fn dpad_buttons_and_digital_triggers_become_axes() {
        // Only sticks: triggers and d-pad are buttons.
        let m = Mapping::new(
            &[(ABS_X, (0, 255)), (ABS_Y, (0, 255))].into_iter().collect(),
            false,
        );
        assert!(m.digital_triggers);
        let mut s = PadState::default();
        let axis = |axis, value| InputEvent::PadAxis {
            pad: 0,
            axis,
            value,
        };
        assert_eq!(
            events(&mut s, &m, 0, EV_KEY, BTN_TR2, 1),
            [axis(PadAxis::RightTrigger, 255)]
        );
        assert_eq!(
            events(&mut s, &m, 0, EV_KEY, BTN_DPAD_LEFT, 1),
            [axis(PadAxis::DpadX, -1)]
        );
        assert_eq!(
            events(&mut s, &m, 0, EV_KEY, BTN_DPAD_DOWN, 1),
            [axis(PadAxis::DpadY, 1)]
        );
        assert_eq!(
            events(&mut s, &m, 0, EV_KEY, BTN_DPAD_LEFT, 0),
            [axis(PadAxis::DpadX, 0)]
        );
        assert_eq!(
            events(&mut s, &m, 0, EV_KEY, BTN_TR2, 0),
            [axis(PadAxis::RightTrigger, 0)]
        );
    }
}
