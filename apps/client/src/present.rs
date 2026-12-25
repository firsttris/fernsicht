//! The decode/present thread: decoders, the reference chain and the
//! presenter.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, select};
use fernsicht_codec::synthetic::SyntheticDecoder;
use fernsicht_codec::{CodecError, DecodedFrame, Decoder};
use fernsicht_core::colour::Depth;
use fernsicht_core::latency::{FrameTimings, LatencyStats};
use fernsicht_core::now_us;
use fernsicht_net::keyframe::RefChain;
use fernsicht_proto::Codec;
use fernsicht_render::overlay::StreamInfo;
use fernsicht_render::{Over, Presenter, overlay};
use serde::{Deserialize, Serialize};

use crate::config::{DecoderChoice, OverlayOutput};
use crate::cursor::PointerShare;
use crate::failure::{Failure, FailureCode};
use crate::hud::HudShare;
use crate::input::InputHandle;
use crate::monitors::{MonitorControl, MonitorList};
use crate::network::{OVERLAY_INTERVAL, ReceivedFrame};

/// What the present thread needs to create a hardware decoder.
pub(crate) struct Hw {
    #[cfg_attr(not(any(feature = "vaapi", feature = "vulkan")), allow(dead_code))]
    pub(crate) render_node: String,
    pub(crate) decoder: DecoderChoice,
    /// A Vulkan device of our own, for Vulkan Video without a window
    /// (and to ask what it decodes); made when first needed.
    #[cfg(feature = "vulkan")]
    own_gpu: std::sync::OnceLock<Option<std::sync::Arc<fernsicht_gpu::Gpu>>>,
}

impl Hw {
    /// The hardware decoders `cfg` allows.
    pub(crate) fn of(cfg: &crate::ClientConfig) -> Self {
        Self {
            render_node: cfg.render_node.clone(),
            decoder: cfg.decoder,
            #[cfg(feature = "vulkan")]
            own_gpu: std::sync::OnceLock::new(),
        }
    }

    /// The GPU the window would take (the VAAPI decoder's), with Vulkan.
    #[cfg(feature = "vulkan")]
    fn own_gpu(&self) -> Option<std::sync::Arc<fernsicht_gpu::Gpu>> {
        self.own_gpu
            .get_or_init(|| {
                let prefer = fernsicht_gpu::Prefer::render_node(&self.render_node);
                fernsicht_gpu::Gpu::preferring(prefer)
                    .inspect_err(|e| log::info!("no Vulkan for decoding: {e}"))
                    .ok()
                    .map(std::sync::Arc::new)
            })
            .clone()
    }

    /// Whether one of the allowed hardware decoders reports `codec`.
    pub(crate) fn decodes(&self, codec: Codec) -> bool {
        self.chosen_decodes(codec, Depth::Eight).is_some()
    }

    /// Whether the decoder that would take `codec` (the first allowed one
    /// that decodes it, in the order [`make_hw_decoder`] tries them) also
    /// decodes it in 10 bit: only then may the host send 10 bit.
    pub(crate) fn decodes_ten_bit(&self, codec: Codec) -> bool {
        self.chosen_decodes(codec, Depth::Ten) == Some(true)
    }

    /// For the first allowed decoder that decodes `codec`: whether it does
    /// at `depth`. `None` if none decodes it.
    #[allow(unused_variables)]
    fn chosen_decodes(&self, codec: Codec, depth: Depth) -> Option<bool> {
        #[cfg(feature = "vulkan")]
        if matches!(self.decoder, DecoderChoice::Auto | DecoderChoice::Vulkan)
            && let Some(g) = self.own_gpu()
            && fernsicht_codec::vulkan::decodes(&g, codec)
        {
            return Some(fernsicht_codec::vulkan::decodes_in(&g, codec, depth));
        }
        #[cfg(feature = "vaapi")]
        if matches!(self.decoder, DecoderChoice::Auto | DecoderChoice::Vaapi)
            && fernsicht_codec::vaapi::decodes(&self.render_node, codec)
        {
            return Some(fernsicht_codec::vaapi::decodes_in(
                &self.render_node,
                codec,
                depth,
            ));
        }
        #[cfg(feature = "nvidia")]
        if matches!(self.decoder, DecoderChoice::Auto | DecoderChoice::Nvdec)
            && fernsicht_codec::nvidia::decodes(0, codec)
        {
            return Some(fernsicht_codec::nvidia::decodes_in(0, codec, depth));
        }
        None
    }
}

/// A decoder and what it is called in the overlay (`None`: synthetic).
type Made = (Box<dyn Decoder>, Option<&'static str>);

fn make_decoder(codec: Codec, hw: &Hw, presenter: &dyn Presenter) -> Result<Made, CodecError> {
    match codec {
        Codec::Synthetic => Ok((Box::new(SyntheticDecoder::default()), None)),
        Codec::H264 | Codec::Hevc | Codec::Av1 => make_hw_decoder(codec, hw, presenter),
    }
}

#[allow(unused_variables)]
fn make_hw_decoder(codec: Codec, hw: &Hw, presenter: &dyn Presenter) -> Result<Made, CodecError> {
    let label = overlay::codec_label(codec);
    let mut errors = Vec::new();
    if matches!(hw.decoder, DecoderChoice::Auto | DecoderChoice::Vulkan) {
        // On the window's device, so its pictures are drawn in place.
        #[cfg(feature = "vulkan")]
        match presenter.gpu().or_else(|| hw.own_gpu()) {
            Some(gpu) if fernsicht_codec::vulkan::decodes(&gpu, codec) => {
                let name = gpu.name().to_string();
                match fernsicht_codec::vulkan::VulkanDecoder::for_codec(gpu, codec) {
                    Ok(d) => {
                        log::info!("decoding {label} with Vulkan Video ({name})");
                        return Ok((Box::new(d), Some("Vulkan Video")));
                    }
                    Err(e) => errors.push(format!("Vulkan Video: {e}")),
                }
            }
            Some(gpu) => errors.push(format!(
                "Vulkan Video: {} does not decode {label}",
                gpu.name()
            )),
            None => errors.push("Vulkan Video: no Vulkan device".to_string()),
        }
        #[cfg(not(feature = "vulkan"))]
        errors.push("Vulkan Video: not in this build (cargo feature \"vulkan\")".to_string());
    }
    if matches!(hw.decoder, DecoderChoice::Auto | DecoderChoice::Vaapi) {
        #[cfg(feature = "vaapi")]
        if !fernsicht_codec::vaapi::decodes(&hw.render_node, codec) {
            errors.push(format!("VAAPI: {} does not decode {label}", hw.render_node));
        } else {
            match fernsicht_codec::vaapi::VaapiDecoder::for_codec(&hw.render_node, codec) {
                Ok(d) => {
                    log::info!("decoding {label} with VAAPI ({})", hw.render_node);
                    return Ok((Box::new(d), Some("VAAPI")));
                }
                Err(e) => errors.push(format!("VAAPI: {e}")),
            }
        }
        #[cfg(not(feature = "vaapi"))]
        errors.push("VAAPI: not in this build (cargo feature \"vaapi\")".to_string());
    }
    if matches!(hw.decoder, DecoderChoice::Auto | DecoderChoice::Nvdec) {
        #[cfg(feature = "nvidia")]
        if !fernsicht_codec::nvidia::decodes(0, codec) {
            errors.push(format!("NVDEC: this GPU does not decode {label}"));
        } else {
            match fernsicht_codec::nvidia::NvdecDecoder::for_codec(0, codec) {
                Ok(d) => {
                    log::info!("decoding {label} with NVDEC");
                    return Ok((Box::new(d), Some("NVDEC")));
                }
                Err(e) => errors.push(format!("NVDEC: {e}")),
            }
        }
        #[cfg(not(feature = "nvidia"))]
        errors.push("NVDEC: not in this build (cargo feature \"nvidia\")".to_string());
    }
    Err(CodecError::Backend(format!(
        "no {label} decoder: {}",
        errors.join("; ")
    )))
}

/// What the client tells the app once a second (`--app`, one JSON line on
/// stdout): the overlay's numbers, the host's monitors once it listed them,
/// and what the window's own toolbar may have switched.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AppStats {
    #[serde(flatten)]
    pub overlay: overlay::Stats,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub monitors: Option<MonitorList>,
    /// Gaming mode is on.
    #[serde(default)]
    pub gaming: bool,
    #[serde(default)]
    pub muted: bool,
}

/// What the present thread shares with the window and the app.
pub(crate) struct WindowShare {
    pub(crate) monitors: Arc<MonitorControl>,
    pub(crate) hud: Arc<HudShare>,
    pub(crate) gaming: Arc<AtomicBool>,
    pub(crate) muted: Arc<AtomicBool>,
}

/// A line the client prints for the app (`--app`): the overlay once a
/// second, whether the host is away when that changes, and why the session
/// failed as its last line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AppLine {
    Failed {
        failure: crate::Failure,
    },
    /// The host went away (the client tries to get it back) or is back.
    Away {
        away: bool,
    },
    /// A file for the host is on its way, there, or failed.
    File {
        file: crate::files::FileProgress,
    },
    Stats(AppStats),
}

#[derive(Default)]
pub(crate) struct PresentResult {
    pub(crate) stats: LatencyStats,
    pub(crate) presented: u64,
    pub(crate) skipped: u64,
    pub(crate) keyframes: u64,
    pub(crate) awaiting_keyframe: u64,
    pub(crate) decode_errors: u64,
    /// The overlay's name of the last decoder made.
    pub(crate) decoder: Option<&'static str>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn present_loop(
    queue: &Receiver<ReceivedFrame>,
    info: &Mutex<StreamInfo>,
    free_tx: &Sender<ReceivedFrame>,
    need_keyframe: &AtomicBool,
    broken: &OnceLock<Failure>,
    print_overlay: OverlayOutput,
    hw: &Hw,
    mut record: Option<&mut dyn std::io::Write>,
    presenter: &mut dyn Presenter,
    cursor: &PointerShare,
    window: &WindowShare,
    input: Option<&InputHandle>,
) -> PresentResult {
    // Created on the first frame, from the codec the host announced.
    // Made anew for a session that takes up a lost one: its stream starts
    // from the beginning.
    let mut decoder: Option<((Codec, u32), Box<dyn Decoder>)> = None;
    let mut decoded = DecodedFrame::default();
    let mut chain = RefChain::default();
    let mut r = PresentResult::default();
    let mut last_overlay = Instant::now();

    // The decoder holds a picture to show again.
    let mut has_picture = false;

    loop {
        let rf = select! {
            recv(queue) -> rf => match rf {
                Ok(rf) => rf,
                Err(_) => break,
            },
            recv(window.hud.changes()) -> _ => {
                // A frame that waits shows the change itself, and one
                // follows soon after a picture that did not decode.
                if queue.is_empty() && (has_picture || r.presented == 0) {
                    let last = decoder.as_mut().filter(|_| has_picture);
                    let last = last.map(|(_, d)| d.as_mut() as &mut dyn Decoder);
                    show(presenter, last, &decoded, cursor, &window.hud);
                }
                continue;
            }
        };
        let stream = (rf.codec, rf.header.session_id);
        if decoder.as_ref().is_none_or(|(s, _)| *s != stream) {
            let (made, name) = match make_decoder(rf.codec, hw, &*presenter) {
                Ok(made) => made,
                Err(e) => {
                    // No later frame would find one either: the session
                    // ends and says so, instead of a black window.
                    let label = overlay::codec_label(rf.codec);
                    log::error!("no decoder for {label}: {e}");
                    let _ = broken.set(Failure::new(
                        FailureCode::NoDecoder,
                        format!("nothing here decodes {label}: {e}"),
                    ));
                    break;
                }
            };
            r.decoder = name;
            if let Ok(mut i) = info.lock() {
                i.decoder = r.decoder;
            }
            decoder = Some((stream, made));
            chain = RefChain::default();
        }
        chain.set_refresh(rf.refresh);
        let Some((_, decoder)) = decoder.as_mut() else {
            continue;
        };
        if !chain.accept(rf.header.frame_id, rf.header.keyframe) {
            r.awaiting_keyframe += 1;
        } else {
            if let Some(w) = record.as_mut()
                && let Err(e) = w.write_all(&rf.data)
            {
                log::error!("recording stopped: {e}");
                record = None;
            }
            let result = decoder.decode(&rf.data, &mut decoded);
            has_picture = result.is_ok();
            match result {
                Ok(()) => {
                    let decoded_us = now_us();
                    if let Ok(mut i) = info.lock()
                        && i.colour != decoded.colour
                    {
                        i.colour = decoded.colour;
                    }
                    r.keyframes += u64::from(decoded.keyframe);
                    // The host's stream takes the shape of the monitor shown;
                    // clicks map onto the picture as it is now.
                    if decoded.keyframe
                        && decoded.width > 0
                        && let Some(input) = input
                    {
                        input.set_stream((decoded.width, decoded.height));
                    }
                    // Latest frame wins at presentation: if a newer frame is
                    // already queued, showing this one would only add latency.
                    if !queue.is_empty() {
                        r.skipped += 1;
                    } else if show(
                        presenter,
                        Some(decoder.as_mut()),
                        &decoded,
                        cursor,
                        &window.hud,
                    ) {
                        r.presented += 1;
                        r.stats.record(&timings(&rf, decoded_us, now_us()));
                    } else if presenter.gpu_lost() {
                        // Nothing will show any more: the session ends.
                        let _ = broken.set(gpu_lost());
                        break;
                    }
                }
                Err(CodecError::GpuLost) => {
                    let _ = broken.set(gpu_lost());
                    break;
                }
                Err(e) => {
                    chain.break_chain();
                    if matches!(e, CodecError::NeedKeyframe) {
                        r.awaiting_keyframe += 1;
                    } else {
                        r.decode_errors += 1;
                        log::debug!("decode: {e}");
                    }
                }
            }
        }
        need_keyframe.store(chain.needs_keyframe(), Ordering::Relaxed);
        let _ = free_tx.send(rf);

        if last_overlay.elapsed() >= OVERLAY_INTERVAL {
            show_overlay(&r.stats, info, presenter, print_overlay, window);
            last_overlay = Instant::now();
        }
    }
    r
}

/// The GPU was given up: nothing will show any more.
fn gpu_lost() -> Failure {
    Failure::new(
        FailureCode::GpuLost,
        "this computer's GPU stopped responding; the session ended \
         (on NVIDIA the kernel log shows an Xid)",
    )
}

/// Shows a decoded frame (the decoder's GPU picture where the presenter
/// takes one; none without a decoder) with the pointer and the window's
/// panels; whether that worked.
fn show(
    presenter: &mut dyn Presenter,
    decoder: Option<&mut dyn Decoder>,
    decoded: &DecodedFrame,
    cursor: &PointerShare,
    hud: &HudShare,
) -> bool {
    // The last picture's memory is free for the decoder once the GPU has
    // shown it (long done by now).
    presenter.settle();
    let picture = match presenter.wants().zip(decoder) {
        Some((kind, decoder)) => decoder.picture(kind).unwrap_or_else(|e| {
            log::debug!("picture: {e}");
            None
        }),
        None => None,
    };
    // Not when the window shows the pointer as its own.
    let pointer = cursor.overlay();
    let panels = hud.panels();
    let over = Over {
        pointer: pointer.as_ref(),
        panels: &panels,
    };
    presenter
        .present(decoded, picture.as_ref(), over)
        .inspect_err(|e| log::warn!("present: {e}"))
        .is_ok()
}

/// A frame's way from capture to screen on this machine's clock: the
/// host's times moved by the clock offset when the frame completed.
pub(crate) fn timings(rf: &ReceivedFrame, decoded_us: u64, presented_us: u64) -> FrameTimings {
    let h = &rf.header;
    let captured = h.capture_us as i64 - rf.offset_us;
    FrameTimings {
        captured,
        capture_ready: captured + i64::from(h.capture_ready_delta_us),
        encoded: captured + i64::from(h.encoded_delta_us),
        received: rf.completed_us as i64,
        decoded: decoded_us as i64,
        presented: presented_us as i64,
    }
}

/// The overlay on the picture, and on stdout as text or JSON if asked.
fn show_overlay(
    stats: &LatencyStats,
    info: &Mutex<StreamInfo>,
    presenter: &mut dyn Presenter,
    print: OverlayOutput,
    window: &WindowShare,
) {
    let info = *info.lock().unwrap();
    let lines = overlay::lines(stats, &info);
    presenter.overlay(&lines);
    window.hud.tell_stats(|| overlay::stats(stats, &info));
    match print {
        OverlayOutput::Off => {}
        OverlayOutput::Text => {
            for line in &lines {
                println!("{line}");
            }
            println!();
        }
        OverlayOutput::Json => {
            let line = AppStats {
                overlay: overlay::stats(stats, &info),
                monitors: window.monitors.list(),
                gaming: window.gaming.load(Ordering::Relaxed),
                muted: window.muted.load(Ordering::Relaxed),
            };
            if let Ok(json) = serde_json::to_string(&line) {
                println!("{json}");
            }
        }
    }
}
