//! Capture of the scanout plane over KMS/DRM.
//!
//! Each frame: wait for the vblank of the monitor's CRTC, read which
//! framebuffer its primary plane shows, and export that framebuffer as a
//! DMA-BUF. Nothing is copied; the encoder imports the buffer directly.
//! This is what Sunshine's KMS backend does. It works without a desktop
//! session (login screen, gamescope) and needs no confirmation dialog.
//!
//! The monitors of every card are offered ([`ScreenInfo::active`]); a
//! switch to one on another card opens that card, and the frames say which
//! GPU they come from ([`Frame::gpu`]) so that the encoder can follow.
//!
//! The pointer is on its own plane (the cursor plane) and not in the
//! picture. It is reported with every frame instead ([`Frame::cursor`]):
//! its position each frame, its image when it changes. Overlay planes are
//! not captured.
//!
//! The kernel only hands out buffer handles of another client's
//! framebuffer to processes with `CAP_SYS_ADMIN`. Without it, GetFB2
//! returns no handles and [`KmsCapture::open`] fails with
//! [`NEEDS_CAP_SYS_ADMIN`] in its message; see docs/kms-capture.md.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use drm::control::{self, Device as _, ResourceHandles, framebuffer, plane};
use drm::{ClientCapability, Device as _, VblankWaitFlags, VblankWaitTarget};
use fernsicht_core::colour::{Colour, Primaries, Transfer};
use fernsicht_core::{clock, now_us};

use crate::dmabuf::{DmaBuf, DmaBufPlane, depth_of, formats};
use crate::hdr;
use crate::{CaptureError, CursorImage, CursorState, Frame, FrameSource, PixelFormat, ScreenInfo};

/// Part of the error message when the process lacks the capability.
pub const NEEDS_CAP_SYS_ADMIN: &str = "KMS capture needs CAP_SYS_ADMIN";

/// What to capture.
#[derive(Clone, Debug, Default)]
pub struct KmsConfig {
    /// DRM card node, e.g. `/dev/dri/card1`. `None`: the first card with
    /// an active display.
    pub card: Option<PathBuf>,
    /// Connector name as the kernel calls it, e.g. `DP-1` or `HDMI-A-1`.
    /// `None`: the first active one.
    pub connector: Option<String>,
    /// Frames per second to deliver. Faster monitors are sampled at the
    /// vblank closest to the frame grid.
    pub fps: u32,
}

struct Card(std::fs::File);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for Card {}
impl control::Device for Card {}

fn backend(what: &str, e: impl std::fmt::Display) -> CaptureError {
    CaptureError::Backend(format!("{what}: {e}"))
}

/// A plane as far as choosing one is concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaneCandidate {
    pub id: u32,
    pub primary: bool,
    pub crtc: Option<u32>,
    pub fb: Option<u32>,
}

/// A CRTC (one display pipeline) with the connectors it drives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrtcCandidate {
    pub id: u32,
    /// Position in the card's CRTC list: the vblank "pipe".
    pub index: u32,
    pub active: bool,
    pub connectors: Vec<String>,
}

/// The chosen plane, its CRTC and the CRTC's pipe index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub plane: u32,
    pub crtc: u32,
    pub pipe: u32,
}

/// Picks the primary plane of the wanted (or the first active) display.
pub fn choose(
    planes: &[PlaneCandidate],
    crtcs: &[CrtcCandidate],
    connector: Option<&str>,
) -> Result<Selection, String> {
    let active: Vec<&CrtcCandidate> = crtcs
        .iter()
        .filter(|c| c.active && !c.connectors.is_empty())
        .collect();
    let crtc = match connector {
        Some(name) => active
            .iter()
            .find(|c| c.connectors.iter().any(|n| n == name))
            .ok_or_else(|| {
                let names: Vec<&str> = active
                    .iter()
                    .flat_map(|c| c.connectors.iter().map(String::as_str))
                    .collect();
                format!("connector {name} is not active (active: {names:?})")
            })?,
        None => active.first().ok_or("no active display")?,
    };
    let plane = planes
        .iter()
        .find(|p| p.primary && p.crtc == Some(crtc.id) && p.fb.is_some())
        .ok_or_else(|| {
            format!(
                "CRTC {} has no primary plane showing a framebuffer",
                crtc.id
            )
        })?;
    Ok(Selection {
        plane: plane.id,
        crtc: crtc.id,
        pipe: crtc.index,
    })
}

/// Whether a vblank at `t` is the one to capture for a frame due at `due`,
/// given the monitor's refresh period: the first vblank no more than half a
/// refresh period before the due time.
pub fn vblank_is_due(t: Instant, due: Instant, refresh: Duration) -> bool {
    t + refresh / 2 >= due
}

pub struct KmsCapture {
    card: Card,
    sel: Selection,
    /// The cursor plane of our CRTC, if the driver has one.
    cursor: Option<CursorPlane>,
    screen: ScreenInfo,
    /// The card of each monitor in `screen.active`, for switching to it.
    owners: Vec<PathBuf>,
    /// This capture's card node (`/dev/dri/cardN`, links resolved).
    card_path: PathBuf,
    /// Its GPU's render node number (`/dev/dri/renderD<n>`).
    gpu: Option<u32>,
    fps: u32,
    width: u32,
    height: u32,
    refresh: Duration,
    /// The same as a rate, for the session's frame rate.
    hz: u32,
    interval: Duration,
    next_due: Option<Instant>,
    vblank_works: bool,
    /// After a failed vblank wait (CRTC off, a modeset): when to try again
    /// instead of pacing by timer for good.
    vblank_retry_at: Option<Instant>,
    seq: u64,
    flips: FlipWatch,
    /// What the monitor gets (HDR or not), read again every second.
    signal: (Primaries, Transfer),
}

/// Tells from the framebuffers the plane shows whether the picture
/// changed. Compositors draw into two or three buffers in turn and flip:
/// the same one again means nothing new. Some draw into the shown buffer
/// itself (X11 without page flips); until a buffer has been seen to come
/// back after others, every frame counts as changed.
#[derive(Debug, Default)]
struct FlipWatch {
    /// Framebuffer ids seen, the last one last.
    recent: Vec<u32>,
    flips: bool,
}

/// Framebuffers remembered: a compositor uses two or three per output.
const FLIP_HISTORY: usize = 4;

impl FlipWatch {
    fn changed(&mut self, fb: u32) -> bool {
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

/// How long to pace by timer after a failed vblank wait before trying the
/// vblank again.
const VBLANK_RETRY: Duration = Duration::from_secs(1);

impl KmsCapture {
    pub fn open(cfg: &KmsConfig) -> Result<Self, CaptureError> {
        let cards = match &cfg.card {
            Some(card) => vec![card.clone()],
            None => list_cards(Path::new("/dev/dri")),
        };
        let mut errors = Vec::new();
        for path in cards {
            match Self::open_card(&path, cfg) {
                Ok(cap) => return Ok(cap),
                // A missing capability is the same on every card.
                Err(e) if e.to_string().contains(NEEDS_CAP_SYS_ADMIN) => return Err(e),
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            }
        }
        Err(CaptureError::Backend(format!(
            "no display to capture ({})",
            if errors.is_empty() {
                "no /dev/dri/card* found".into()
            } else {
                errors.join("; ")
            }
        )))
    }

    fn open_card(path: &Path, cfg: &KmsConfig) -> Result<Self, CaptureError> {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let card = open_node(&path)?;
        card.set_client_capability(ClientCapability::UniversalPlanes, true)
            .map_err(|e| backend("enable universal planes", e))?;
        // Plane positions (CRTC_X/Y, for the pointer) are atomic-only
        // properties: without this they read as absent.
        if let Err(e) = card.set_client_capability(ClientCapability::Atomic, true) {
            log::warn!("no atomic KMS ({e}): the pointer position is not reported");
        }
        let res = card
            .resource_handles()
            .map_err(|e| backend("read KMS resources", e))?;
        let Outputs {
            crtcs,
            refresh,
            mode_size,
        } = read_outputs(&card, &res)?;
        let mut planes = Vec::new();
        for h in card
            .plane_handles()
            .map_err(|e| backend("list planes", e))?
        {
            let info = card.get_plane(h).map_err(|e| backend("read plane", e))?;
            planes.push(PlaneCandidate {
                id: h.into(),
                primary: is_primary(&card, h),
                crtc: info.crtc().map(Into::into),
                fb: info.framebuffer().map(Into::into),
            });
        }
        let sel =
            choose(&planes, &crtcs, cfg.connector.as_deref()).map_err(CaptureError::Backend)?;
        let hz = refresh.get(&sel.crtc).copied().unwrap_or(60).max(1);

        let cursor = find_cursor_plane(&card, &res, sel.crtc);
        let own = CardMonitors {
            path: path.clone(),
            crtcs,
            mode_size,
        };
        let (screen, owners) = screen_info(&with_other_cards(own), (&path, sel.crtc));
        if cursor.is_none() {
            log::info!("no cursor plane for the captured display; the pointer is not reported");
        }
        let mut cap = Self {
            cursor,
            screen,
            owners,
            gpu: render_node_of(Path::new("/sys"), &path),
            card_path: path,
            fps: cfg.fps,
            card,
            sel,
            width: 0,
            height: 0,
            refresh: Duration::from_micros(1_000_000 / u64::from(hz)),
            hz,
            interval: Duration::from_micros(clock::frame_interval_us(cfg.fps)),
            next_due: None,
            vblank_works: true,
            vblank_retry_at: None,
            seq: 0,
            flips: FlipWatch::default(),
            signal: (Primaries::Bt709, Transfer::Sdr),
        };
        cap.signal = read_signal(&cap.card, cap.sel.crtc);
        if cap.signal.1 == Transfer::Pq {
            log::info!("the captured monitor runs in HDR (PQ, BT.2020)");
        }
        // Export once: fails early without the capability and tells us the
        // framebuffer size.
        let (first, _) = cap.export()?;
        cap.width = first.width;
        cap.height = first.height;
        Ok(cap)
    }

    /// The plane, CRTC and pipe being captured.
    pub fn selection(&self) -> Selection {
        self.sel
    }

    /// Exports the framebuffer the plane shows right now; with its id.
    fn export(&self) -> Result<(DmaBuf, u32), CaptureError> {
        let plane = self
            .card
            .get_plane(plane::Handle::from(nonzero(self.sel.plane)?))
            .map_err(|e| backend("read plane", e))?;
        let fb: framebuffer::Handle = plane
            .framebuffer()
            .ok_or_else(|| CaptureError::Backend("display is off (no framebuffer)".into()))?;
        let info = self
            .card
            .get_planar_framebuffer(fb)
            .map_err(|e| backend("read framebuffer (GetFB2)", e))?;

        let handles = info.buffers();
        // GetFB2 gives us new GEM handles; close them whatever happens.
        let mut unique: Vec<drm::buffer::Handle> = Vec::new();
        for h in handles.iter().flatten() {
            if !unique.contains(h) {
                unique.push(*h);
            }
        }
        let result = (|| {
            if handles[0].is_none() {
                return Err(CaptureError::Backend(format!(
                    "{NEEDS_CAP_SYS_ADMIN} (the kernel withheld the framebuffer's buffer handles)"
                )));
            }
            let mut objects = Vec::new();
            for &h in &unique {
                let fd = self
                    .card
                    .buffer_to_prime_fd(h, libc::O_CLOEXEC as u32)
                    .map_err(|e| backend("export framebuffer as DMA-BUF", e))?;
                objects.push(Arc::new(fd));
            }
            let mut planes = Vec::new();
            for (i, h) in handles.iter().enumerate() {
                let Some(h) = h else { break };
                planes.push(DmaBufPlane {
                    object: unique.iter().position(|u| u == h).expect("collected above"),
                    offset: info.offsets()[i],
                    pitch: info.pitches()[i],
                });
            }
            let (width, height) = info.size();
            let image = DmaBuf {
                width,
                height,
                fourcc: info.pixel_format() as u32,
                modifier: info.modifier().map_or(formats::MOD_INVALID, u64::from),
                objects,
                planes,
            };
            Ok((image, u32::from(fb)))
        })();
        for h in unique {
            let _ = self.card.close_buffer(h);
        }
        result
    }

    /// Waits for the vblank that starts the next frame and returns its
    /// time on our clock (µs).
    fn wait_for_frame(&mut self) -> u64 {
        let due = *self.next_due.get_or_insert_with(Instant::now);
        if !self.vblank_works && self.vblank_retry_at.is_some_and(|t| Instant::now() >= t) {
            self.vblank_works = true;
        }
        let captured = loop {
            if self.vblank_works {
                match self.card.wait_vblank(
                    VblankWaitTarget::Relative(1),
                    VblankWaitFlags::empty(),
                    self.sel.pipe,
                    0,
                ) {
                    Ok(reply) => {
                        if self.vblank_retry_at.take().is_some() {
                            log::info!("vblank works again");
                        }
                        let at = reply.time().map_or_else(Instant::now, monotonic_to_instant);
                        if vblank_is_due(at, due, self.refresh) {
                            break at;
                        }
                        continue;
                    }
                    Err(e) => {
                        if self.vblank_retry_at.is_none() {
                            log::warn!("vblank wait failed ({e}); pacing by timer for now");
                        }
                        self.vblank_works = false;
                        self.vblank_retry_at = Some(Instant::now() + VBLANK_RETRY);
                    }
                }
            }
            let now = Instant::now();
            if due > now {
                std::thread::sleep(due - now);
            }
            break Instant::now();
        };
        // Stay on the grid; after a stall, restart from now instead of
        // bursting.
        let mut next = due + self.interval;
        if next < captured {
            next = captured + self.interval;
        }
        self.next_due = Some(next);
        let age = Instant::now().saturating_duration_since(captured);
        now_us().saturating_sub(age.as_micros() as u64)
    }
}

/// Opens a card node for reading its state (and exporting its
/// framebuffers).
fn open_node(path: &Path) -> Result<Card, CaptureError> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map(Card)
        .map_err(|e| backend("open", e))
}

/// One card's CRTCs with their monitors and mode sizes.
#[derive(Clone, Debug, Default)]
pub struct CardMonitors {
    /// The card node, e.g. `/dev/dri/card1`.
    pub path: PathBuf,
    pub crtcs: Vec<CrtcCandidate>,
    pub mode_size: HashMap<u32, (u32, u32)>,
}

/// `own` and the monitors of the machine's other cards, by card number.
/// The other cards are opened only for reading and closed again: a card
/// node held open could make this process its DRM master while no
/// compositor is (a VT switch).
fn with_other_cards(own: CardMonitors) -> Vec<CardMonitors> {
    let others = list_cards(Path::new("/dev/dri"))
        .into_iter()
        .filter(|p| *p != own.path)
        .filter_map(|path| {
            let card = open_node(&path).ok()?;
            let res = card.resource_handles().ok()?;
            let o = read_outputs(&card, &res).ok()?;
            Some(CardMonitors {
                path,
                crtcs: o.crtcs,
                mode_size: o.mode_size,
            })
        })
        .collect::<Vec<_>>();
    let mut cards: Vec<CardMonitors> = std::iter::once(own).chain(others).collect();
    cards.sort_by_key(|c| card_number(&c.path));
    cards
}

/// The render node of the same GPU as card node `card` (by number, e.g.
/// 128 for `/dev/dri/renderD128`): the one in the device's `drm` directory
/// under `sys` (`/sys`, or a stand-in in tests).
pub fn render_node_of(sys: &Path, card: &Path) -> Option<u32> {
    let name = card.file_name()?.to_str()?;
    std::fs::read_dir(sys.join("class/drm").join(name).join("device/drm"))
        .ok()?
        .flatten()
        .find_map(|e| {
            e.file_name()
                .to_str()?
                .strip_prefix("renderD")?
                .parse()
                .ok()
        })
}

/// The card's CRTCs with their monitors, refresh rates and mode sizes.
struct Outputs {
    crtcs: Vec<CrtcCandidate>,
    refresh: HashMap<u32, u32>,
    mode_size: HashMap<u32, (u32, u32)>,
}

/// Reads which monitors are on, on which CRTC, at which mode (no probing:
/// cheap enough to repeat every few seconds for hotplug).
fn read_outputs(card: &Card, res: &ResourceHandles) -> Result<Outputs, CaptureError> {
    let mut crtcs = Vec::new();
    let mut refresh = HashMap::new();
    let mut mode_size = HashMap::new();
    for (index, &h) in res.crtcs().iter().enumerate() {
        let info = card.get_crtc(h).map_err(|e| backend("read CRTC", e))?;
        if let Some(mode) = info.mode() {
            refresh.insert(u32::from(h), mode.vrefresh());
            let (w, h2) = mode.size();
            mode_size.insert(u32::from(h), (u32::from(w), u32::from(h2)));
        }
        crtcs.push(CrtcCandidate {
            id: h.into(),
            index: index as u32,
            active: info.mode().is_some(),
            connectors: Vec::new(),
        });
    }
    for &h in res.connectors() {
        let Ok(info) = card.get_connector(h, false) else {
            continue;
        };
        if info.state() != control::connector::State::Connected {
            continue;
        }
        let crtc = info
            .current_encoder()
            .and_then(|e| card.get_encoder(e).ok())
            .and_then(|e| e.crtc());
        if let Some(crtc) = crtc {
            let name = format!("{}-{}", info.interface().as_str(), info.interface_id());
            if let Some(c) = crtcs.iter_mut().find(|c| c.id == u32::from(crtc)) {
                c.connectors.push(name);
            }
        }
    }
    Ok(Outputs {
        crtcs,
        refresh,
        mode_size,
    })
}

/// The monitor on CRTC `crtc` of card `card`, and all monitors that are on,
/// card by card; with the card of each. A name an earlier card has already
/// (two cards with a `DP-1`) is left out: monitors are switched by name.
pub fn screen_info(
    cards: &[CardMonitors],
    (card, crtc): (&Path, u32),
) -> (ScreenInfo, Vec<PathBuf>) {
    let all: Vec<(&String, (u32, u32), &PathBuf)> = cards
        .iter()
        .flat_map(|c| {
            c.crtcs.iter().filter(|x| x.active).flat_map(move |x| {
                let size = c.mode_size.get(&x.id).copied().unwrap_or_default();
                x.connectors.iter().map(move |name| (name, size, &c.path))
            })
        })
        .collect();
    let unique: Vec<_> = all
        .iter()
        .enumerate()
        .filter(|(i, (name, _, _))| !all[..*i].iter().any(|(n, _, _)| n == name))
        .map(|(_, m)| *m)
        .collect();
    let screen = ScreenInfo {
        connector: cards
            .iter()
            .filter(|c| c.path == card)
            .flat_map(|c| &c.crtcs)
            .find(|x| x.id == crtc)
            .and_then(|x| x.connectors.first().cloned())
            .unwrap_or_default(),
        active: unique.iter().map(|(name, _, _)| (*name).clone()).collect(),
        sizes: unique.iter().map(|(_, size, _)| *size).collect(),
    };
    (
        screen,
        unique.into_iter().map(|(_, _, p)| p.clone()).collect(),
    )
}

fn nonzero(id: u32) -> Result<control::RawResourceHandle, CaptureError> {
    control::RawResourceHandle::new(id)
        .ok_or_else(|| CaptureError::Backend("invalid KMS object id 0".into()))
}

fn is_primary(card: &Card, plane: plane::Handle) -> bool {
    plane_property(card, plane, "type") == Some(control::PlaneType::Primary as u64)
}

/// The raw value of a plane property, by name.
fn plane_property(card: &Card, plane: plane::Handle, name: &str) -> Option<u64> {
    let props = card.get_properties(plane).ok()?;
    props.iter().find_map(|(id, value)| {
        card.get_property(*id)
            .is_ok_and(|p| p.name().to_bytes() == name.as_bytes())
            .then_some(*value)
    })
}

/// How often the cursor image is read again although its framebuffer did
/// not change (a compositor may redraw into the same buffer).
const CURSOR_REFRESH: Duration = Duration::from_secs(2);

/// The cursor plane and what we last read from it.
struct CursorPlane {
    plane: plane::Handle,
    /// Ids of its `CRTC_X` and `CRTC_Y` properties, looked up once.
    position: (u32, u32),
    /// Framebuffer the image was read from, and when.
    fb: Option<(u32, Instant)>,
    /// The visible part of the image and where it starts in the buffer.
    image: Option<(Arc<CursorImage>, u32, u32)>,
    serial: u32,
    failed: bool,
}

/// A cursor plane that can show on `crtc`.
fn find_cursor_plane(
    card: &Card,
    res: &control::ResourceHandles,
    crtc: u32,
) -> Option<CursorPlane> {
    card.plane_handles().ok()?.into_iter().find_map(|h| {
        let info = card.get_plane(h).ok()?;
        let fits = res
            .filter_crtcs(info.possible_crtcs())
            .iter()
            .any(|c| u32::from(*c) == crtc);
        let cursor = plane_property(card, h, "type") == Some(control::PlaneType::Cursor as u64);
        if !(fits && cursor) {
            return None;
        }
        let props = card.get_properties(h).ok()?;
        let names: Vec<(u32, Vec<u8>)> = props
            .iter()
            .filter_map(|(id, _)| {
                let p = card.get_property(*id).ok()?;
                Some((u32::from(*id), p.name().to_bytes().to_vec()))
            })
            .collect();
        let position = position_ids(names.iter().map(|(id, n)| (*id, n.as_slice())))?;
        Some(CursorPlane {
            plane: h,
            position,
            fb: None,
            image: None,
            serial: 0,
            failed: false,
        })
    })
}

/// The ids of the `CRTC_X` and `CRTC_Y` properties among (id, name).
fn position_ids<'a>(props: impl IntoIterator<Item = (u32, &'a [u8])>) -> Option<(u32, u32)> {
    let (mut x, mut y) = (None, None);
    for (id, name) in props {
        match name {
            b"CRTC_X" => x = Some(id),
            b"CRTC_Y" => y = Some(id),
            _ => {}
        }
    }
    x.zip(y)
}

/// The plane's position from its property values (id, value).
fn position(values: impl IntoIterator<Item = (u32, u64)>, (x_id, y_id): (u32, u32)) -> (i32, i32) {
    values.into_iter().fold((0, 0), |(x, y), (id, v)| match id {
        _ if id == x_id => (signed(v), y),
        _ if id == y_id => (x, signed(v)),
        _ => (x, y),
    })
}

/// A KMS signed-range property value (stored as two's complement).
fn signed(v: u64) -> i32 {
    v as i64 as i32
}

impl KmsCapture {
    /// The pointer now: position every frame, image when it changed. A
    /// failure only switches pointer reporting off; capture goes on.
    fn read_cursor(&mut self) -> Option<CursorState> {
        let crtc = self.sel.crtc;
        let cp = self.cursor.as_mut()?;
        if cp.failed {
            return None;
        }
        let info = self.card.get_plane(cp.plane).ok()?;
        let fb = info
            .framebuffer()
            .filter(|_| info.crtc().is_some_and(|c| u32::from(c) == crtc));
        let Some(fb) = fb else {
            // Hidden; say so if a pointer was shown before.
            let (image, dx, dy) = cp.image.clone()?;
            return Some(CursorState {
                visible: false,
                x: dx as i32,
                y: dy as i32,
                serial: cp.serial,
                image,
            });
        };
        let fb_id = u32::from(fb);
        let stale = cp
            .fb
            .is_none_or(|(id, at)| id != fb_id || at.elapsed() >= CURSOR_REFRESH);
        if stale {
            match read_cursor_image(&self.card, fb) {
                Ok(raw) => {
                    cp.fb = Some((fb_id, Instant::now()));
                    let trimmed = raw.trimmed();
                    let changed = match (&cp.image, &trimmed) {
                        (Some((old, ox, oy)), Some((new, nx, ny))) => {
                            **old != *new || (ox, oy) != (nx, ny)
                        }
                        (None, None) => false,
                        _ => true,
                    };
                    if changed {
                        cp.serial = cp.serial.wrapping_add(1).max(1);
                        cp.image = trimmed.map(|(img, dx, dy)| (Arc::new(img), dx, dy));
                    }
                }
                Err(e) => {
                    log::warn!("cannot read the pointer image ({e}); the pointer is not reported");
                    cp.failed = true;
                    return None;
                }
            }
        }
        let (image, dx, dy) = cp.image.clone()?;
        // Both in one call, by the ids found once.
        let values = self.card.get_properties(cp.plane).ok()?;
        let (x, y) = position(
            values.iter().map(|(id, v)| (u32::from(*id), *v)),
            cp.position,
        );
        Some(CursorState {
            visible: true,
            x: x + dx as i32,
            y: y + dy as i32,
            serial: cp.serial,
            image,
        })
    }
}

/// `DMA_BUF_IOCTL_SYNC` and its flags (linux/dma-buf.h).
const DMA_BUF_IOCTL_SYNC: libc::c_ulong = 0x4008_6200;
const DMA_BUF_SYNC_READ: u64 = 1;
const DMA_BUF_SYNC_END: u64 = 4;

/// Copies a cursor framebuffer (linear ARGB8888, as cursor planes use) to
/// memory through a mapping of its DMA-BUF.
fn read_cursor_image(card: &Card, fb: framebuffer::Handle) -> Result<CursorImage, String> {
    let info = card
        .get_planar_framebuffer(fb)
        .map_err(|e| format!("GetFB2: {e}"))?;
    let format = info.pixel_format() as u32;
    if format != formats::ARGB8888 {
        return Err(format!("format {}", crate::dmabuf::fourcc_name(format)));
    }
    if info
        .modifier()
        .is_some_and(|m| !matches!(u64::from(m), formats::MOD_LINEAR | formats::MOD_INVALID))
    {
        return Err("tiled cursor buffer".into());
    }
    let handle = info.buffers()[0].ok_or(NEEDS_CAP_SYS_ADMIN)?;
    let result = (|| {
        let fd = card
            .buffer_to_prime_fd(handle, libc::O_CLOEXEC as u32)
            .map_err(|e| format!("export: {e}"))?;
        let (w, h) = info.size();
        let (pitch, offset) = (info.pitches()[0] as usize, info.offsets()[0] as usize);
        let row = w as usize * 4;
        if pitch < row || w == 0 || h == 0 || w > 512 || h > 512 {
            return Err(format!("odd cursor buffer {w}×{h}, pitch {pitch}"));
        }
        let len = offset + pitch * h as usize;
        use std::os::fd::AsRawFd;
        // SAFETY: a read-only shared mapping of a DMA-BUF we own; unmapped
        // below; reads stay within `len`.
        unsafe {
            let map = libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            );
            if map == libc::MAP_FAILED {
                return Err(format!("mmap: {}", std::io::Error::last_os_error()));
            }
            let sync = |flags: u64| libc::ioctl(fd.as_raw_fd(), DMA_BUF_IOCTL_SYNC, &flags);
            sync(DMA_BUF_SYNC_READ);
            let base = (map as *const u8).add(offset);
            let mut pixels = Vec::with_capacity(row * h as usize);
            for y in 0..h as usize {
                pixels.extend_from_slice(std::slice::from_raw_parts(base.add(y * pitch), row));
            }
            sync(DMA_BUF_SYNC_READ | DMA_BUF_SYNC_END);
            libc::munmap(map, len);
            Ok(CursorImage {
                width: w,
                height: h,
                pixels,
            })
        }
    })();
    let _ = card.close_buffer(handle);
    result
}

/// `/dev/dri/card*`, by number (the host's automatic encoder choice ranks
/// GPUs in the same order).
fn list_cards(dir: &Path) -> Vec<PathBuf> {
    let mut cards: Vec<(u32, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| Some((card_number(&p)?, p)))
        .collect();
    cards.sort();
    cards.into_iter().map(|(_, p)| p).collect()
}

/// `N` of a card node `…/cardN`.
fn card_number(path: &Path) -> Option<u32> {
    path.file_name()?
        .to_str()?
        .strip_prefix("card")?
        .parse()
        .ok()
}

/// Converts a CLOCK_MONOTONIC timestamp (what vblank events carry) into an
/// `Instant`, which uses the same clock on Linux.
fn monotonic_to_instant(t: Duration) -> Instant {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: valid out-pointer; CLOCK_MONOTONIC always exists on Linux.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let mono_now = Duration::new(now.tv_sec as u64, now.tv_nsec as u32);
    let age = mono_now.saturating_sub(t);
    Instant::now().checked_sub(age).unwrap_or_else(Instant::now)
}

/// How the framebuffer's values are to be read: its depth, and the signal
/// the monitor gets.
fn colour_of(image: &DmaBuf, (primaries, transfer): (Primaries, Transfer)) -> Colour {
    Colour {
        depth: depth_of(image.fourcc),
        primaries,
        transfer,
    }
}

/// What the compositor tells the monitor on `crtc`'s connector: its HDR
/// metadata's EOTF and its colorspace ([`hdr::signal`]). SDR where the
/// properties are missing (older kernels, drivers without HDR).
fn read_signal(card: &Card, crtc: u32) -> (Primaries, Transfer) {
    let Ok(res) = card.resource_handles() else {
        return hdr::signal(None, None);
    };
    let on_crtc = |h: &control::connector::Handle| {
        card.get_connector(*h, false)
            .ok()
            .and_then(|c| c.current_encoder())
            .and_then(|e| card.get_encoder(e).ok())
            .and_then(|e| e.crtc())
            .is_some_and(|c| u32::from(c) == crtc)
    };
    let Some(&connector) = res.connectors().iter().find(|h| on_crtc(h)) else {
        return hdr::signal(None, None);
    };
    let Ok(props) = card.get_properties(connector) else {
        return hdr::signal(None, None);
    };
    let (mut eotf, mut colorspace) = (None, None);
    for (id, &value) in props.iter() {
        let Ok(p) = card.get_property(*id) else {
            continue;
        };
        match p.name().to_bytes() {
            b"HDR_OUTPUT_METADATA" if value != 0 => {
                eotf = card
                    .get_property_blob(value)
                    .ok()
                    .and_then(|b| hdr::eotf(&b));
            }
            b"Colorspace" => {
                if let control::property::ValueType::Enum(e) = p.value_type() {
                    colorspace = e
                        .get_value_from_raw_value(value)
                        .map(|v| v.name().to_string_lossy().into_owned());
                }
            }
            _ => {}
        }
    }
    hdr::signal(eotf, colorspace.as_deref())
}

impl FrameSource for KmsCapture {
    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn format(&self) -> PixelFormat {
        PixelFormat::Bgrx
    }

    fn refresh_hz(&self) -> Option<u32> {
        Some(self.hz)
    }

    fn colour(&self) -> Colour {
        self.export()
            .map_or(Colour::SDR, |(image, _)| colour_of(&image, self.signal))
    }

    fn screen(&self) -> Option<ScreenInfo> {
        Some(self.screen.clone())
    }

    fn gpu(&self) -> Option<u32> {
        self.gpu
    }

    fn rescan(&mut self) {
        let Ok(res) = self.card.resource_handles() else {
            return;
        };
        if let Ok(o) = read_outputs(&self.card, &res) {
            let own = CardMonitors {
                path: self.card_path.clone(),
                crtcs: o.crtcs,
                mode_size: o.mode_size,
            };
            let (mut screen, owners) =
                screen_info(&with_other_cards(own), (&self.card_path, self.sel.crtc));
            // The captured monitor unplugged: capture fails until another
            // is chosen; its name stays for the client meanwhile.
            if screen.connector.is_empty() {
                screen.connector = self.screen.connector.clone();
            }
            (self.screen, self.owners) = (screen, owners);
        }
    }

    /// Opens the card of `connector` (this one or another) for it; the old
    /// capture stays if that fails.
    fn switch_to(&mut self, connector: &str) -> Result<(), CaptureError> {
        let Some(card) = self
            .screen
            .active
            .iter()
            .position(|c| c == connector)
            .and_then(|i| self.owners.get(i))
        else {
            return Err(CaptureError::Backend(format!(
                "{connector} is not an active monitor ({:?})",
                self.screen.active
            )));
        };
        let next = Self::open_card(
            card,
            &KmsConfig {
                card: Some(card.clone()),
                connector: Some(connector.into()),
                fps: self.fps,
            },
        )?;
        log::info!(
            "now capturing {connector} on {}, {}×{}",
            next.card_path.display(),
            next.width,
            next.height
        );
        *self = next;
        Ok(())
    }

    fn cursor(&mut self) -> Option<CursorState> {
        self.read_cursor()
    }

    fn next_frame(&mut self, frame: &mut Frame) -> Result<(), CaptureError> {
        let captured_us = self.wait_for_frame();
        let (image, fb) = self.export()?;
        frame.changed = self.flips.changed(fb);
        frame.width = image.width;
        frame.height = image.height;
        frame.format = PixelFormat::Bgrx;
        // HDR switched on or off is a modeset: noticed within a second.
        if self.seq.is_multiple_of(u64::from(self.hz)) {
            let signal = read_signal(&self.card, self.sel.crtc);
            if signal != self.signal {
                log::info!("the captured monitor now gets {signal:?}");
                self.signal = signal;
            }
        }
        frame.colour = colour_of(&image, self.signal);
        frame.gpu = self.gpu;
        frame.data.clear();
        frame.dmabuf = Some(image);
        frame.seq = self.seq;
        self.seq += 1;
        frame.capture_us = captured_us;
        frame.ready_us = now_us();
        Ok(())
    }

    /// Frames carry DMA-BUFs only, so no pixel memory is allocated.
    fn alloc_frame(&self) -> Frame {
        let mut f = Frame::new(0, 0, PixelFormat::Bgrx);
        f.width = self.width;
        f.height = self.height;
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crtc(id: u32, index: u32, active: bool, connectors: &[&str]) -> CrtcCandidate {
        CrtcCandidate {
            id,
            index,
            active,
            connectors: connectors.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn plane(id: u32, primary: bool, crtc: Option<u32>, fb: Option<u32>) -> PlaneCandidate {
        PlaneCandidate {
            id,
            primary,
            crtc,
            fb,
        }
    }

    fn setup() -> (Vec<PlaneCandidate>, Vec<CrtcCandidate>) {
        (
            vec![
                plane(31, false, Some(80), Some(200)), // overlay on DP-1
                plane(32, true, None, None),           // unused primary
                plane(33, true, Some(80), Some(201)),  // primary of DP-1
                plane(34, true, Some(81), Some(202)),  // primary of HDMI-A-1
                plane(35, false, Some(81), None),      // cursor-ish
            ],
            vec![
                crtc(79, 0, false, &[]),
                crtc(80, 1, true, &["DP-1"]),
                crtc(81, 2, true, &["HDMI-A-1"]),
            ],
        )
    }

    #[test]
    fn the_screen_lists_the_monitors_that_are_on() {
        let crtc = |id, active, connectors: &[&str]| CrtcCandidate {
            id,
            index: id,
            active,
            connectors: connectors.iter().map(|c| c.to_string()).collect(),
        };
        let crtcs = [
            crtc(40, true, &["DP-2"]),
            crtc(41, false, &[]),
            crtc(42, true, &["HDMI-A-1"]),
        ];
        let sizes = HashMap::from([(40, (2560, 1440)), (42, (3440, 1440))]);
        let card = CardMonitors {
            path: "/dev/dri/card0".into(),
            crtcs: crtcs.to_vec(),
            mode_size: sizes,
        };
        let cards = [card];
        let (s, _) = screen_info(&cards, (Path::new("/dev/dri/card0"), 42));
        assert_eq!(s.connector, "HDMI-A-1");
        assert_eq!(s.active, ["DP-2", "HDMI-A-1"]);
        assert_eq!(s.sizes, [(2560, 1440), (3440, 1440)]);
        // The captured CRTC lost its monitor (unplugged): no name.
        let (s, _) = screen_info(&cards, (Path::new("/dev/dri/card0"), 41));
        assert_eq!(s.connector, "");
    }

    #[test]
    fn the_screen_lists_the_monitors_of_every_card() {
        let crtc = |id, connectors: &[&str]| CrtcCandidate {
            id,
            index: id,
            active: true,
            connectors: connectors.iter().map(|c| c.to_string()).collect(),
        };
        // An iGPU with HDMI-A-2 and a card with DP-2 and DP-3; both have
        // CRTC 40. The second card's DP-1 has a name the first has too.
        let igpu = CardMonitors {
            path: "/dev/dri/card0".into(),
            crtcs: vec![crtc(40, &["HDMI-A-2"]), crtc(41, &["DP-1"])],
            mode_size: HashMap::from([(40, (3840, 2160)), (41, (1920, 1080))]),
        };
        let dgpu = CardMonitors {
            path: "/dev/dri/card1".into(),
            crtcs: vec![
                crtc(40, &["DP-2"]),
                crtc(41, &["DP-3"]),
                crtc(42, &["DP-1"]),
            ],
            mode_size: HashMap::from([(40, (2560, 1440)), (41, (3840, 2160))]),
        };
        let cards = [igpu, dgpu];
        let (s, owners) = screen_info(&cards, (Path::new("/dev/dri/card1"), 40));
        assert_eq!(s.connector, "DP-2");
        assert_eq!(s.active, ["HDMI-A-2", "DP-1", "DP-2", "DP-3"]);
        assert_eq!(
            s.sizes,
            [(3840, 2160), (1920, 1080), (2560, 1440), (3840, 2160)]
        );
        let card = |n| PathBuf::from(format!("/dev/dri/card{n}"));
        assert_eq!(owners, [card(0), card(0), card(1), card(1)]);
        let (s, _) = screen_info(&cards, (Path::new("/dev/dri/card0"), 40));
        assert_eq!(s.connector, "HDMI-A-2");
    }

    #[test]
    fn a_card_has_the_render_node_of_its_device() {
        let sys = std::env::temp_dir().join(format!("fernsicht-sys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&sys);
        for (pci, nodes) in [
            ("0000:0c:00.0", ["card0", "renderD129"]),
            ("0000:01:00.0", ["card1", "renderD128"]),
        ] {
            let dev = sys.join("devices/pci").join(pci);
            for node in nodes {
                std::fs::create_dir_all(dev.join("drm").join(node)).unwrap();
                std::fs::create_dir_all(sys.join("class/drm")).unwrap();
                std::os::unix::fs::symlink(
                    dev.join("drm").join(node),
                    sys.join("class/drm").join(node),
                )
                .unwrap();
                std::os::unix::fs::symlink(&dev, dev.join("drm").join(node).join("device"))
                    .unwrap();
            }
        }
        let of = |card: &str| render_node_of(&sys, Path::new(card));
        let found = (
            of("/dev/dri/card0"),
            of("/dev/dri/card1"),
            of("/dev/dri/card7"),
        );
        std::fs::remove_dir_all(&sys).unwrap();
        assert_eq!(found, (Some(129), Some(128), None));
    }

    #[test]
    fn first_active_display_by_default() {
        let (p, c) = setup();
        assert_eq!(
            choose(&p, &c, None),
            Ok(Selection {
                plane: 33,
                crtc: 80,
                pipe: 1
            })
        );
    }

    #[test]
    fn display_by_connector_name() {
        let (p, c) = setup();
        assert_eq!(
            choose(&p, &c, Some("HDMI-A-1")),
            Ok(Selection {
                plane: 34,
                crtc: 81,
                pipe: 2
            })
        );
        let err = choose(&p, &c, Some("DP-2")).unwrap_err();
        assert!(err.contains("DP-2") && err.contains("HDMI-A-1"), "{err}");
    }

    #[test]
    fn overlay_planes_and_dark_displays_are_not_chosen() {
        let (mut p, c) = setup();
        p.retain(|p| p.id != 33);
        // DP-1 is lit but only an overlay shows something: no primary.
        assert!(choose(&p, &c, Some("DP-1")).is_err());
        assert!(choose(&p, &[crtc(80, 0, false, &["DP-1"])], None).is_err());
        assert!(choose(&[], &[], None).is_err());
    }

    #[test]
    fn active_crtc_without_connector_is_skipped() {
        let (p, mut c) = setup();
        c[1].connectors.clear();
        assert_eq!(choose(&p, &c, None).unwrap().crtc, 81);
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
    fn the_pointer_position_is_read_by_property_id() {
        let props = [
            (5u32, &b"type"[..]),
            (9, b"CRTC_Y"),
            (8, b"CRTC_X"),
            (11, b"SRC_X"),
        ];
        let ids = position_ids(props).unwrap();
        assert_eq!(ids, (8, 9));
        assert_eq!(
            position([(5, 2), (8, 300), (9, 200), (11, 7)], ids),
            (300, 200)
        );
        // Off the screen's left edge: a negative position.
        assert_eq!(position([(8, (-12i64) as u64), (9, 4)], ids), (-12, 4));
        assert_eq!(position_ids([(1u32, &b"CRTC_X"[..])]), None);
    }

    #[test]
    fn signed_plane_positions() {
        assert_eq!(signed(5), 5);
        assert_eq!(signed((-12i64) as u64), -12);
        assert_eq!(signed(u64::MAX), -1);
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

    #[test]
    fn card_nodes_are_listed_in_order() {
        let dir = std::env::temp_dir().join(format!("fernsicht-dri-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "card10",
            "card1",
            "renderD128",
            "card0",
            "card-x",
            "by-path",
        ] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let cards = list_cards(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            cards,
            vec![dir.join("card0"), dir.join("card1"), dir.join("card10")]
        );
        assert!(list_cards(Path::new("/does/not/exist")).is_empty());
    }

    #[test]
    fn monotonic_conversion_is_close_to_now() {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: valid out-pointer.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
        let mono = Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32);
        let at = monotonic_to_instant(mono - Duration::from_millis(5));
        let age = Instant::now() - at;
        assert!(
            age >= Duration::from_millis(5) && age < Duration::from_millis(50),
            "{age:?}"
        );
    }

    #[test]
    fn missing_card_is_a_clear_error() {
        let cfg = KmsConfig {
            card: Some("/dev/dri/card-does-not-exist".into()),
            connector: None,
            fps: 60,
        };
        let err = KmsCapture::open(&cfg).err().unwrap().to_string();
        assert!(err.contains("card-does-not-exist"), "{err}");
    }
}
