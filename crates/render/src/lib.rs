//! Client-side presentation.
//!
//! - [`vulkan`] (feature `vulkan`): converts NV12 pictures to RGB on the
//!   GPU, from CPU memory or straight from the decoder's DMA-BUF.
//! - [`vulkan::window`] (feature `window`): the native video window,
//!   Mailbox/Immediate present.
//! - [`hud`] (feature `window`): the images of the window's toolbar,
//!   latency panel and notices, drawn on the CPU when they change.
//! - [`HeadlessPresenter`]: discards frames, so the pipeline and the
//!   latency overlay run anywhere (CI, `--headless`).

pub mod colour;
#[cfg(feature = "window")]
pub mod hud;
pub mod overlay;
#[cfg(feature = "vulkan")]
pub mod vulkan;

use std::sync::Arc;

use fernsicht_capture::CursorImage;
use fernsicht_codec::{DecodedFrame, Picture, PictureKind};

/// The pointer to draw over the video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorOverlay {
    /// Changes with the image (presenters cache the uploaded texture).
    pub serial: u32,
    /// BGRA, premultiplied alpha.
    pub image: Arc<CursorImage>,
    /// Top-left on the host's screen, in its pixels.
    pub x: i32,
    pub y: i32,
    /// The host's screen size; the video may be scaled from it.
    pub screen_width: u32,
    pub screen_height: u32,
}

/// Panels over the picture at most (the window's toolbar, the latency
/// overlay, a notice).
pub const PANELS: usize = 3;

/// An image over the picture at a fixed place in the window, pixel for
/// pixel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    /// Changes with the image (presenters cache the uploaded texture).
    pub serial: u32,
    /// BGRA, premultiplied alpha.
    pub image: Arc<CursorImage>,
    /// Top-left in the window, in its pixels.
    pub x: i32,
    pub y: i32,
}

/// What is drawn over a picture.
#[derive(Clone, Copy, Debug, Default)]
pub struct Over<'a> {
    pub pointer: Option<&'a CursorOverlay>,
    /// At most [`PANELS`]; each keeps its place in the list, so that its
    /// texture is found again.
    pub panels: &'a [Option<Panel>],
}

impl<'a> From<Option<&'a CursorOverlay>> for Over<'a> {
    fn from(pointer: Option<&'a CursorOverlay>) -> Self {
        Self {
            pointer,
            panels: &[],
        }
    }
}

pub trait Presenter {
    /// The picture form wanted from the decoder; `None` needs no picture.
    fn wants(&self) -> Option<PictureKind> {
        None
    }

    /// Shows `frame`; returns once it has been handed to the display (the
    /// GPU may still be drawing it). `picture` is `None` for codecs without
    /// pictures (synthetic) or when [`Self::wants`] is `None`.
    fn present(
        &mut self,
        frame: &DecodedFrame,
        picture: Option<&Picture<'_>>,
        over: Over<'_>,
    ) -> Result<(), String>;

    /// Waits until the GPU is done with the last picture shown: the
    /// decoder may reuse its memory afterwards.
    fn settle(&mut self) {}

    /// The latency overlay, about once per second.
    fn overlay(&mut self, _lines: &[String]) {}

    /// Whether the GPU it draws with stopped responding and was given up:
    /// nothing will be shown any more.
    fn gpu_lost(&self) -> bool {
        false
    }

    /// The Vulkan device it draws with, for a decoder whose pictures it
    /// can then sample where they were decoded.
    #[cfg(feature = "vulkan")]
    fn gpu(&self) -> Option<Arc<fernsicht_gpu::Gpu>> {
        None
    }
}

/// The picture's size relative to a target of `dst` pixels when `src` is
/// shown as large as possible without distortion (1.0 = full width or
/// height); the rest are black bars.
pub fn letterbox_size(src: (u32, u32), dst: (u32, u32)) -> [f32; 2] {
    let (sw, sh) = (src.0.max(1) as f32, src.1.max(1) as f32);
    let (dw, dh) = (dst.0.max(1) as f32, dst.1.max(1) as f32);
    let s = (dw / sw).min(dh / sh);
    [sw * s / dw, sh * s / dh]
}

/// Discards frames. Presentation time is then just the hand-off cost.
#[derive(Default)]
pub struct HeadlessPresenter {
    pub presented: u64,
}

impl Presenter for HeadlessPresenter {
    fn present(
        &mut self,
        _frame: &DecodedFrame,
        _picture: Option<&Picture<'_>>,
        _over: Over<'_>,
    ) -> Result<(), String> {
        self.presented += 1;
        Ok(())
    }
}
