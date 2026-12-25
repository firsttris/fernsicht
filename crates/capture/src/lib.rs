//! Screen capture.
//!
//! A [`FrameSource`] fills a caller-owned [`Frame`], so buffers are
//! allocated once and recycled through the pipeline slots.
//!
//! Backends:
//! - [`TestPattern`]: synthetic moving bar at a fixed frame rate, runs
//!   anywhere (CI, containers) and drives the pipeline end to end.
//! - [`kms`] (feature `kms`): the scanout plane of a monitor as DMA-BUF,
//!   paced by vblank. Needs `CAP_SYS_ADMIN`, works on the login screen and
//!   unattended.
//! - PipeWire via xdg-desktop-portal ScreenCast (planned, phase 1):
//!   DMA-BUF frames, user confirmation, restore token.

pub mod cursor;
pub mod dmabuf;
pub mod handle;
pub mod hdr;
#[cfg(feature = "kms")]
pub mod kms;
mod test_pattern;

pub use cursor::{CursorImage, CursorState};

pub use dmabuf::{DmaBuf, DmaBufPlane};
pub use test_pattern::TestPattern;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use fernsicht_core::colour::Colour;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// 8-bit B, G, R, unused — what KMS and PipeWire usually hand out.
    Bgrx,
    /// Y plane followed by interleaved UV at half resolution — encoder input.
    Nv12,
}

impl PixelFormat {
    pub fn frame_bytes(self, width: u32, height: u32) -> usize {
        let (w, h) = (width as usize, height as usize);
        match self {
            PixelFormat::Bgrx => w * h * 4,
            PixelFormat::Nv12 => w * h + w * h.div_ceil(2),
        }
    }
}

/// One captured frame: pixels in CPU memory (`data`), or an image that
/// stays on the GPU (`dmabuf`, then `data` is empty and `format` is unused).
#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub data: Vec<u8>,
    pub dmabuf: Option<DmaBuf>,
    /// The picture differs from the previous frame's (sources that cannot
    /// tell say `true`).
    pub changed: bool,
    /// Source sequence number, increments per captured frame.
    pub seq: u64,
    /// Local monotonic clock (µs): when the image was produced (vblank).
    pub capture_us: u64,
    /// Local monotonic clock (µs): when the frame was available to us.
    pub ready_us: u64,
    /// How its values are to be read: the depth the screen has, and
    /// whether it is HDR.
    pub colour: Colour,
    /// The GPU whose memory holds `dmabuf`, as its render node's number
    /// (`/dev/dri/renderD<n>`); `None` where the source does not know it.
    pub gpu: Option<u32>,
}

impl Frame {
    pub fn new(width: u32, height: u32, format: PixelFormat) -> Self {
        Self {
            width,
            height,
            format,
            data: vec![0; format.frame_bytes(width, height)],
            dmabuf: None,
            changed: true,
            seq: 0,
            capture_us: 0,
            ready_us: 0,
            colour: Colour::SDR,
            gpu: None,
        }
    }

    /// A frame for a GPU image; capture backends fill the timestamps.
    pub fn from_dmabuf(image: DmaBuf) -> Self {
        Self {
            colour: Colour::SDR.with_depth(dmabuf::depth_of(image.fourcc)),
            width: image.width,
            height: image.height,
            format: PixelFormat::Bgrx,
            data: Vec::new(),
            dmabuf: Some(image),
            changed: true,
            seq: 0,
            capture_us: 0,
            ready_us: 0,
            gpu: None,
        }
    }
}

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("frame buffer does not match source format")]
    FormatMismatch,
    #[error("capture backend: {0}")]
    Backend(String),
}

/// The captured monitor, for mapping input onto it and offering the others.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScreenInfo {
    /// Connector name as the kernel and compositors call it, e.g. `DP-1`.
    pub connector: String,
    /// The captured monitor's card, e.g. `card1`; empty where unknown.
    pub card: String,
    /// All monitors that are on, captured or not, on any GPU, by the name
    /// they are offered and switched by: the connector, and for a name
    /// another card has too, the card (`DP-1 (card0)`).
    pub active: Vec<String>,
    /// Their sizes (mode), in the order of `active`.
    pub sizes: Vec<(u32, u32)>,
    /// Where each of `active` is, in its order; empty where unknown.
    pub ports: Vec<Port>,
}

/// A monitor's place: its card (`card0`) and the kernel's connector name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Port {
    pub card: String,
    pub connector: String,
}

pub trait FrameSource: Send {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn format(&self) -> PixelFormat;

    /// Blocks until the next frame is available and writes it into `frame`.
    fn next_frame(&mut self, frame: &mut Frame) -> Result<(), CaptureError>;

    /// Set while a keyframe is wanted: the next frame comes as soon as it
    /// can, not at its turn. Kept across [`Self::switch_to`]; a source that
    /// cannot hurry ignores it.
    fn hurry_on(&mut self, _wanted: Arc<AtomicBool>) {}

    /// The pointer with the last frame (it is not in the image), `None`
    /// where the source does not know it. Asked once that frame has gone
    /// on to the encoder.
    fn cursor(&mut self) -> Option<CursorState> {
        None
    }

    /// Which monitor is captured, if the source shows one.
    fn screen(&self) -> Option<ScreenInfo> {
        None
    }

    /// Reads again which monitors there are (hotplug); [`Self::screen`]
    /// tells the result.
    fn rescan(&mut self) {}

    /// The captured monitor's refresh rate (Hz): more frames per second
    /// than that cannot come. `None` for sources without one.
    fn refresh_hz(&self) -> Option<u32> {
        None
    }

    /// The GPU the frames come from, as in [`Frame::gpu`].
    fn gpu(&self) -> Option<u32> {
        None
    }

    /// Shows another monitor (by connector name, one of
    /// [`ScreenInfo::active`]) from the next frame on, also one on another
    /// GPU.
    fn switch_to(&mut self, connector: &str) -> Result<(), CaptureError> {
        Err(CaptureError::Backend(format!(
            "this source shows one picture only, not {connector}"
        )))
    }

    /// What the screen holds now (the frames say it from then on): its
    /// depth and whether it is HDR. The test pattern is 8-bit SDR.
    fn colour(&self) -> Colour {
        Colour::SDR
    }

    /// A frame buffer matching this source.
    fn alloc_frame(&self) -> Frame {
        Frame::new(self.width(), self.height(), self.format())
    }
}
