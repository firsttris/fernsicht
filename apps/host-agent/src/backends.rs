//! Choosing and making the picture source and the encoder, and the
//! stream's size, frame rate and bitrate.

use std::path::{Path, PathBuf};

use fernsicht_capture::{FrameSource, TestPattern};
use fernsicht_codec::Encoder;
use fernsicht_codec::synthetic::SyntheticEncoder;
#[cfg(feature = "vaapi")]
use fernsicht_codec::vaapi::{VaapiEncoder, VaapiEncoderConfig};
use fernsicht_core::colour::{Colour, Depth};
use fernsicht_proto::{Codec, CodecSet};

use crate::config::{CaptureKind, EncoderKind, SessionParams};

/// Size of the test pattern when the client leaves the size to the host.
pub const TEST_PATTERN_SIZE: (u32, u32) = (1920, 1080);

/// `native` scaled down to fit `max` (aspect ratio kept), even sizes.
pub(crate) fn fit(native: (u32, u32), max: (u16, u16)) -> (u16, u16) {
    let (w, h) = (native.0.max(2) as f64, native.1.max(2) as f64);
    let s = (f64::from(max.0) / w).min(f64::from(max.1) / h).min(1.0);
    let even = |v: f64| ((v.round() as u32).max(2) & !1).min(u32::from(u16::MAX) & !1) as u16;
    (even(w * s), even(h * s))
}

/// The session's frame rate: what the client asked for, but no more than
/// the monitor shows. An encoder told 144 fps on a 60 Hz monitor sizes each
/// frame for 144 and spends less than half the bitrate.
pub(crate) fn frame_rate(wanted: u16, refresh_hz: Option<u32>) -> u16 {
    match refresh_hz {
        Some(hz) if hz > 0 => wanted.min(hz.min(u32::from(u16::MAX)) as u16),
        _ => wanted,
    }
}

/// About what 20 Mbit/s are for 1080p60, the same bits per pixel for any
/// size and rate. Desktop text needs that much to stay sharp.
pub(crate) fn default_bitrate_kbps(width: u16, height: u16, fps: u16) -> u32 {
    let pixels_per_sec = f64::from(width) * f64::from(height) * f64::from(fps);
    let per_1080p60 = 1920.0 * 1080.0 * 60.0;
    (20_000.0 * pixels_per_sec / per_1080p60)
        .round()
        .clamp(1_000.0, 200_000.0) as u32
}

/// The picture source. `all_cards`: KMS offers the monitors of every GPU,
/// for an encoder that follows the capture there.
pub(crate) fn make_source(
    kind: &CaptureKind,
    p: &SessionParams,
    all_cards: bool,
) -> anyhow::Result<Box<dyn FrameSource>> {
    match kind {
        CaptureKind::TestPattern | CaptureKind::TestPatternWith { .. } => {
            let (w, h) = if p.width == 0 || p.height == 0 {
                TEST_PATTERN_SIZE
            } else {
                (u32::from(p.width), u32::from(p.height))
            };
            let pattern = TestPattern::new(w, h, u32::from(p.fps));
            Ok(Box::new(match kind {
                CaptureKind::TestPatternWith { off, still } => {
                    pattern.with_outage(off.clone()).with_still(still.clone())
                }
                _ => pattern,
            }))
        }
        #[cfg(feature = "kms")]
        CaptureKind::Kms { card, connector } => {
            let cap =
                fernsicht_capture::kms::KmsCapture::open(&fernsicht_capture::kms::KmsConfig {
                    card: card.as_ref().map(Into::into),
                    connector: connector.clone(),
                    fps: u32::from(p.fps),
                    all_cards,
                })?;
            log::info!(
                "capturing {}×{} over KMS ({:?})",
                cap.width(),
                cap.height(),
                cap.selection()
            );
            Ok(Box::new(cap))
        }
        #[cfg(not(feature = "kms"))]
        CaptureKind::Kms { .. } => {
            let _ = all_cards;
            anyhow::bail!("this build has no KMS capture (cargo feature \"kms\")")
        }
    }
}

pub(crate) const NVIDIA: u16 = 0x10de;

/// The hardware encoder for the GPUs found (render node, PCI vendor), in
/// order: VAAPI on AMD/Intel, NVENC on NVIDIA, as far as this build
/// supports them (`vaapi`, `nvenc`).
pub fn choose_encoder(gpus: &[(String, u16)], vaapi: bool, nvenc: bool) -> Option<EncoderKind> {
    gpus.iter().find_map(|(node, vendor)| match *vendor {
        NVIDIA if nvenc => Some(EncoderKind::Nvenc { gpu: 0 }),
        NVIDIA => None,
        _ if vaapi => Some(EncoderKind::Vaapi {
            render_node: node.clone(),
        }),
        _ => None,
    })
}

/// This machine's GPUs under `sys` (`/sys`, or a stand-in in tests):
/// render node and PCI vendor. The GPU that KMS captures from comes first,
/// then the others that drive a monitor: an encoder on the captured GPU
/// takes the picture without crossing devices (a laptop's iGPU before its
/// dGPU, and on a desktop with two cards the one whose monitor is shown;
/// another GPU would read the framebuffer in a tiling it does not use).
pub(crate) fn render_nodes(sys: &Path, capture: &CaptureKind) -> Vec<(String, u16)> {
    let drm = sys.join("class/drm");
    let entries: Vec<(String, PathBuf)> = std::fs::read_dir(&drm)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .collect();
    let device = |path: &Path| path.join("device").canonicalize().ok();
    let lights = |card: &str, connector: Option<&str>| {
        entries.iter().any(|(other, path)| {
            other
                .strip_prefix(card)
                .and_then(|rest| rest.strip_prefix('-'))
                .is_some_and(|name| connector.is_none_or(|want| name == want))
                && std::fs::read_to_string(path.join("enabled"))
                    .is_ok_and(|s| s.trim() == "enabled")
        })
    };
    let mut cards: Vec<(u32, &str, &Path)> = entries
        .iter()
        .filter_map(|(name, path)| {
            Some((
                name.strip_prefix("card")?.parse().ok()?,
                name.as_str(),
                path.as_path(),
            ))
        })
        .collect();
    cards.sort();
    let showing: Vec<PathBuf> = cards
        .iter()
        .filter(|(_, name, _)| lights(name, None))
        .filter_map(|(_, _, path)| device(path))
        .collect();
    let captured = kms_card(capture, &cards, lights).and_then(device);
    let mut gpus: Vec<(u8, String, u16)> = entries
        .iter()
        .filter(|(name, _)| name.starts_with("renderD"))
        .filter_map(|(name, path)| {
            let vendor = pci_vendor(path)?;
            let gpu = device(path);
            let rank = match gpu {
                Some(d) if captured.as_ref() == Some(&d) => 0,
                Some(d) if showing.contains(&d) => 1,
                _ => 2,
            };
            Some((rank, format!("/dev/dri/{name}"), vendor))
        })
        .collect();
    gpus.sort();
    gpus.into_iter()
        .map(|(_, node, vendor)| (node, vendor))
        .collect()
}

/// The PCI vendor of the device behind a node in `class/drm`.
fn pci_vendor(node: &Path) -> Option<u16> {
    let vendor = std::fs::read_to_string(node.join("device/vendor")).ok()?;
    u16::from_str_radix(vendor.trim().trim_start_matches("0x"), 16).ok()
}

/// The encoder [`choose_encoder`] picks for the GPU with render node
/// `/dev/dri/renderD<n>`, found under `sys`: where a switch to a monitor on
/// that GPU moves an encoder that follows the capture.
pub(crate) fn encoder_on(sys: &Path, n: u32) -> Option<EncoderKind> {
    let name = format!("renderD{n}");
    let vendor = pci_vendor(&sys.join("class/drm").join(&name))?;
    let kind = choose_encoder(
        &[(format!("/dev/dri/{name}"), vendor)],
        cfg!(feature = "vaapi"),
        cfg!(feature = "nvidia"),
    )?;
    log::info!("encoder for the GPU of /dev/dri/{name}: {kind:?}");
    Some(kind)
}

/// The card node KMS capture opens, as `KmsCapture::open` picks it: the
/// card named, else the first (by number) with the connector asked for, or
/// with any monitor on.
fn kms_card<'a>(
    capture: &CaptureKind,
    cards: &[(u32, &str, &'a Path)],
    lights: impl Fn(&str, Option<&str>) -> bool,
) -> Option<&'a Path> {
    let CaptureKind::Kms { card, connector } = capture else {
        return None;
    };
    let find = |want: &dyn Fn(&str) -> bool| {
        cards
            .iter()
            .find(|(_, name, _)| want(name))
            .map(|(_, _, path)| *path)
    };
    match card {
        Some(card) => {
            let node = std::fs::canonicalize(card).unwrap_or_else(|_| PathBuf::from(card));
            let name = node.file_name()?.to_str()?.to_owned();
            find(&|n: &str| n == name)
        }
        None => find(&|n: &str| lights(n, connector.as_deref())),
    }
}

/// [`choose_encoder`] for this machine's GPUs, the one `capture` reads
/// from first.
pub fn auto_encoder(capture: &CaptureKind) -> anyhow::Result<EncoderKind> {
    let gpus = render_nodes(Path::new("/sys"), capture);
    let kind = choose_encoder(&gpus, cfg!(feature = "vaapi"), cfg!(feature = "nvidia"))
        .ok_or_else(|| {
            anyhow::anyhow!("no GPU this build can encode with (found {gpus:x?}); pick --encoder")
        })?;
    log::info!("encoder: {kind:?}");
    Ok(kind)
}

/// Codecs in the order the host prefers them: each is as fast as the next
/// in hardware and needs less bitrate for the same picture (HEVC 30–50 %
/// less than H.264, AV1 another 10–20 % less than HEVC).
pub const CODEC_PREFERENCE: [Codec; 3] = [Codec::Av1, Codec::Hevc, Codec::H264];

/// The codecs to try for a client that can decode `client`, best first.
pub fn codec_candidates(client: CodecSet) -> Vec<Codec> {
    CODEC_PREFERENCE
        .iter()
        .copied()
        .filter(|&c| client.contains(c))
        .collect()
}

/// An encoder of `kind` with the best codec the client can decode and the
/// GPU can encode: a GPU without HEVC encoding falls back to H.264.
pub(crate) fn make_encoder(
    kind: &EncoderKind,
    p: &SessionParams,
) -> anyhow::Result<Box<dyn Encoder>> {
    if *kind == EncoderKind::Synthetic {
        return Ok(Box::new(SyntheticEncoder::new(
            p.bitrate_kbps,
            u32::from(p.fps),
        )));
    }
    let candidates = codec_candidates(p.codecs);
    if candidates.is_empty() {
        anyhow::bail!("the client decodes none of AV1, HEVC and H.264");
    }
    let mut errors = Vec::new();
    for codec in candidates {
        let colour = stream_colour(p.screen, p.ten_bit.contains(codec));
        // In 10 bit where the screen and the client have it, else (or if
        // the GPU does not encode it) in 8.
        let colours = [colour, colour.with_depth(Depth::Eight)];
        for colour in colours
            .iter()
            .take(if colour.depth == Depth::Ten { 2 } else { 1 })
        {
            match make_hardware_encoder(kind, p, codec, *colour) {
                Ok(e) => return Ok(e),
                Err(e) => {
                    log::info!("no {codec:?} encoder in {} bit: {e:#}", colour.depth.bits());
                    errors.push(format!("{codec:?}: {e:#}"));
                }
            }
        }
    }
    anyhow::bail!("no encoder ({})", errors.join("; "))
}

/// The stream's colour for a screen in `screen`: 10 bit where the screen
/// has more than 8 bits (or is HDR) and the client decodes the codec in
/// 10 bit; its primaries and transfer as the screen's.
pub fn stream_colour(screen: Colour, ten_bit: bool) -> Colour {
    let deep = screen.depth == Depth::Ten || screen.is_hdr();
    screen.with_depth(if deep && ten_bit {
        Depth::Ten
    } else {
        Depth::Eight
    })
}

#[allow(unused_variables)]
fn make_hardware_encoder(
    kind: &EncoderKind,
    p: &SessionParams,
    codec: Codec,
    colour: Colour,
) -> anyhow::Result<Box<dyn Encoder>> {
    match kind {
        EncoderKind::Synthetic => unreachable!("handled by make_encoder"),
        #[cfg(feature = "vaapi")]
        EncoderKind::Vaapi { render_node } => {
            Ok(Box::new(VaapiEncoder::new(&VaapiEncoderConfig {
                render_node: render_node.clone(),
                codec,
                width: u32::from(p.width),
                height: u32::from(p.height),
                fps: u32::from(p.fps),
                bitrate_kbps: p.bitrate_kbps,
                colour,
            })?))
        }
        #[cfg(not(feature = "vaapi"))]
        EncoderKind::Vaapi { .. } => {
            anyhow::bail!("this build has no VAAPI support (cargo feature \"vaapi\")")
        }
        #[cfg(feature = "nvidia")]
        EncoderKind::Nvenc { gpu } => Ok(Box::new(fernsicht_codec::nvidia::NvencEncoder::new(
            &fernsicht_codec::nvidia::NvencConfig {
                gpu: *gpu,
                codec,
                width: u32::from(p.width),
                height: u32::from(p.height),
                fps: u32::from(p.fps),
                bitrate_kbps: p.bitrate_kbps,
                intra_refresh: p.refresh,
                colour,
            },
        )?)),
        #[cfg(not(feature = "nvidia"))]
        EncoderKind::Nvenc { .. } => {
            anyhow::bail!("this build has no NVENC support (cargo feature \"nvidia\")")
        }
        #[cfg(feature = "vulkan")]
        EncoderKind::Vulkan { render_node } => {
            Ok(Box::new(fernsicht_codec::vulkan::VulkanEncoder::new(
                &fernsicht_codec::vulkan::VulkanEncoderConfig {
                    render_node: render_node.clone(),
                    codec,
                    width: u32::from(p.width),
                    height: u32::from(p.height),
                    fps: u32::from(p.fps),
                    bitrate_kbps: p.bitrate_kbps,
                    colour,
                },
            )?))
        }
        #[cfg(not(feature = "vulkan"))]
        EncoderKind::Vulkan { .. } => {
            anyhow::bail!("this build has no Vulkan Video support (cargo feature \"vulkan\")")
        }
    }
}
