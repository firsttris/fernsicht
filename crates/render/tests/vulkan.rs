//! The Vulkan renderer against reference colours: NV12 in, RGBA read back.
//!
//! Runs on any Vulkan 1.3 device; CI uses the software rasterizer
//! (llvmpipe). Without a device the tests skip, unless
//! `FERNSICHT_REQUIRE_VULKAN=1` (set in CI so they cannot skip silently).
//! With feature `vaapi` and `FERNSICHT_GPU=amd|intel`, pictures also come
//! from the VAAPI decoder, by DMA-BUF without a copy; with feature `nvidia`
//! and `FERNSICHT_GPU=nvidia`, from NVDEC through memory CUDA exported.
#![cfg(feature = "vulkan")]

use std::sync::{Arc, OnceLock};

use fernsicht_capture::CursorImage;
use fernsicht_codec::Picture;
use fernsicht_core::colour::{Colour, Depth, Primaries, Transfer};
use fernsicht_render::vulkan::{Gpu, Renderer};
use fernsicht_render::{CursorOverlay, Over, Panel};

/// Colour stripes left to right, as (R, G, B).
const STRIPES: [(u8, u8, u8); 6] = [
    (255, 0, 0),
    (0, 255, 0),
    (0, 0, 255),
    (255, 255, 255),
    (16, 16, 16),
    (200, 120, 40),
];

/// One device for all tests of the process, like the client has one.
fn gpu() -> &'static Result<Arc<Gpu>, String> {
    static GPU: OnceLock<Result<Arc<Gpu>, String>> = OnceLock::new();
    GPU.get_or_init(|| {
        // RUST_LOG=fernsicht_render=debug shows the steps of the setup.
        let _ = env_logger::builder().is_test(true).try_init();
        let gpu = Gpu::new().map(Arc::new);
        if let Ok(g) = &gpu {
            eprintln!("Vulkan device: {}", g.name());
        }
        gpu
    })
}

/// A fresh renderer on the shared device.
fn renderer() -> Option<Renderer> {
    match gpu() {
        Ok(gpu) => Some(Renderer::new(gpu.clone()).expect("renderer")),
        Err(e) if std::env::var_os("FERNSICHT_REQUIRE_VULKAN").is_none() => {
            eprintln!("skipped, no Vulkan: {e}");
            None
        }
        Err(e) => panic!("FERNSICHT_REQUIRE_VULKAN is set but: {e}"),
    }
}

/// BT.709 limited range, what the encoder produces.
fn ycbcr(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let (r, g, b) = (
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
    );
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let q = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    (
        q(16.0 + 219.0 * y),
        q(128.0 + 224.0 * (b - y) / 1.8556),
        q(128.0 + 224.0 * (r - y) / 1.5748),
    )
}

/// NV12 picture of the stripes.
fn stripes_nv12(w: usize, h: usize) -> Vec<u8> {
    let stripe = |x: usize| STRIPES[x * STRIPES.len() / w];
    let mut img = vec![0u8; w * h * 3 / 2];
    for y in 0..h {
        for x in 0..w {
            let (r, g, b) = stripe(x);
            img[y * w + x] = ycbcr(r, g, b).0;
        }
    }
    for y in 0..h / 2 {
        for x in 0..w / 2 {
            let (r, g, b) = stripe(x * 2);
            let (_, cb, cr) = ycbcr(r, g, b);
            img[w * h + y * w + x * 2] = cb;
            img[w * h + y * w + x * 2 + 1] = cr;
        }
    }
    img
}

fn pixel(rgba: &[u8], w: usize, x: usize, y: usize) -> (u8, u8, u8) {
    let p = &rgba[(y * w + x) * 4..][..4];
    (p[0], p[1], p[2])
}

/// The middle of every stripe matches its colour within `tolerance`.
fn assert_stripes(rgba: &[u8], w: usize, h: usize, tolerance: i32) {
    for (i, &want) in STRIPES.iter().enumerate() {
        let x = (2 * i + 1) * w / (2 * STRIPES.len());
        for y in [h / 4, h / 2, 3 * h / 4] {
            let got = pixel(rgba, w, x, y);
            let close = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() <= tolerance;
            assert!(
                close(got.0, want.0) && close(got.1, want.1) && close(got.2, want.2),
                "stripe {i} at ({x},{y}): got {got:?}, want {want:?}"
            );
        }
    }
}

#[test]
fn cpu_nv12_becomes_the_right_rgb() {
    let Some(mut r) = renderer() else { return };
    let (w, h) = (640, 360);
    let data = stripes_nv12(w, h);
    let pic = Picture::Nv12 {
        width: w as u32,
        height: h as u32,
        data: &data,
        colour: Colour::SDR,
    };
    let rgba = r
        .render_to_rgba(Some(&pic), Over::default(), w as u32, h as u32)
        .unwrap();
    assert_stripes(&rgba, w, h, 3);
    // Top-left is the first stripe: no flip in either direction.
    assert!(pixel(&rgba, w, 2, 2).0 > 200, "red must be top left");
}

/// The stripes in `colour` (its limited range and matrix), tightly packed:
/// NV12, or P010 (16-bit little-endian words, the 10 bits on top).
fn stripes_in(w: usize, h: usize, colour: Colour) -> Vec<u8> {
    let (kr, kb) = colour.kr_kb();
    let (kr, kb) = (f64::from(kr), f64::from(kb));
    let (black, span, mid, cspan) = colour.depth.limited_range();
    let top = f64::from((1u32 << colour.depth.bits()) - 1);
    let code = |v: f64| v.round().clamp(0.0, top) as u16;
    let ycc = |(r, g, b): (u8, u8, u8)| {
        let (r, g, b) = (
            f64::from(r) / 255.0,
            f64::from(g) / 255.0,
            f64::from(b) / 255.0,
        );
        let y = kr * r + (1.0 - kr - kb) * g + kb * b;
        (
            code(f64::from(black) + f64::from(span) * y),
            code(f64::from(mid) + f64::from(cspan) * (b - y) / (2.0 * (1.0 - kb))),
            code(f64::from(mid) + f64::from(cspan) * (r - y) / (2.0 * (1.0 - kr))),
        )
    };
    let stripe = |x: usize| STRIPES[x * STRIPES.len() / w];
    let mut samples = vec![0u16; w * h * 3 / 2];
    for y in 0..h {
        for x in 0..w {
            samples[y * w + x] = ycc(stripe(x)).0;
        }
    }
    for y in 0..h / 2 {
        for x in 0..w / 2 {
            let (_, cb, cr) = ycc(stripe(x * 2));
            samples[w * h + y * w + x * 2] = cb;
            samples[w * h + y * w + x * 2 + 1] = cr;
        }
    }
    match colour.depth {
        Depth::Eight => samples.iter().map(|&v| v as u8).collect(),
        Depth::Ten => samples
            .iter()
            .flat_map(|&v| (v << 6).to_le_bytes())
            .collect(),
    }
}

#[test]
fn p010_in_either_matrix_becomes_the_right_rgb() {
    let Some(mut r) = renderer() else { return };
    let (w, h) = (640, 360);
    let wide = Colour {
        depth: Depth::Ten,
        primaries: Primaries::Bt2020,
        transfer: Transfer::Sdr,
    };
    for colour in [Colour::SDR.with_depth(Depth::Ten), wide] {
        let data = stripes_in(w, h, colour);
        assert_eq!(data.len(), w * h * 3);
        let pic = Picture::Nv12 {
            width: w as u32,
            height: h as u32,
            data: &data,
            colour,
        };
        let rgba = r
            .render_to_rgba(Some(&pic), Over::default(), w as u32, h as u32)
            .unwrap();
        assert_stripes(&rgba, w, h, 2);
    }
    // And back to 8 bit: the plane images follow the depth.
    let data = stripes_in(w, h, Colour::SDR);
    let pic = Picture::Nv12 {
        width: w as u32,
        height: h as u32,
        data: &data,
        colour: Colour::SDR,
    };
    let rgba = r
        .render_to_rgba(Some(&pic), Over::default(), w as u32, h as u32)
        .unwrap();
    assert_stripes(&rgba, w, h, 3);
}

#[test]
fn hdr10_is_tone_mapped_for_an_sdr_display() {
    let Some(mut r) = renderer() else { return };
    let (w, h) = (640, 360);
    // The stripes' values read as PQ-encoded BT.2020: from black through
    // HDR highlights (255 is 10,000 nits).
    let data = stripes_in(w, h, Colour::HDR10);
    let pic = Picture::Nv12 {
        width: w as u32,
        height: h as u32,
        data: &data,
        colour: Colour::HDR10,
    };
    let rgba = r
        .render_to_rgba(Some(&pic), Over::default(), w as u32, h as u32)
        .unwrap();
    for (i, &(sr, sg, sb)) in STRIPES.iter().enumerate() {
        let unit = |v: u8| f32::from(v) / 255.0;
        let want = fernsicht_render::colour::pq_to_sdr([unit(sr), unit(sg), unit(sb)])
            .map(|v| (v * 255.0).round() as i32);
        let x = (2 * i + 1) * w / (2 * STRIPES.len());
        let got = pixel(&rgba, w, x, h / 2);
        let got = [got.0, got.1, got.2].map(i32::from);
        assert!(
            got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 3),
            "stripe {i}: got {got:?}, the tone mapping wants {want:?}"
        );
    }
}

#[test]
fn chroma_is_read_sited_left() {
    let Some(mut r) = renderer() else { return };
    // Grey, with red in chroma sample 1 alone, which sits on column 2.
    let (w, h) = (8usize, 2usize);
    let mut nv12 = vec![126u8; w * h];
    nv12.extend([128u8; 8]);
    let cr_of = |k: usize| w * h + 2 * k + 1;
    nv12[cr_of(1)] = 240;
    let pic = Picture::Nv12 {
        width: w as u32,
        height: h as u32,
        data: &nv12,
        colour: Colour::SDR,
    };
    let rgba = r
        .render_to_rgba(Some(&pic), Over::default(), w as u32, h as u32)
        .unwrap();
    let red = |x: usize| i32::from(pixel(&rgba, w, x, 0).0);
    // Column 2 gets all of it, its neighbours half each.
    assert!(red(2) > red(1) + 20, "{} vs {}", red(2), red(1));
    assert!((red(1) - red(3)).abs() <= 3, "{} vs {}", red(1), red(3));
    assert!(red(1) > red(0) + 20 && (red(0) - red(4)).abs() <= 3);
}

#[test]
fn other_aspect_ratios_get_black_bars() {
    let Some(mut r) = renderer() else { return };
    let data = stripes_nv12(640, 360);
    let pic = Picture::Nv12 {
        width: 640,
        height: 360,
        data: &data,
        colour: Colour::SDR,
    };
    // 16:9 in a square: picture 400×225 in the middle, bars above and below.
    let rgba = r
        .render_to_rgba(Some(&pic), Over::default(), 400, 400)
        .unwrap();
    assert_eq!(pixel(&rgba, 400, 200, 20), (0, 0, 0), "bar on top");
    assert_eq!(pixel(&rgba, 400, 200, 380), (0, 0, 0), "bar at the bottom");
    assert_ne!(
        pixel(&rgba, 400, 200, 200),
        (0, 0, 0),
        "picture in the middle"
    );
    // Scaled down 2×, the stripes still have their colours.
    let rgba = r
        .render_to_rgba(Some(&pic), Over::default(), 320, 180)
        .unwrap();
    assert_stripes(&rgba, 320, 180, 3);
}

#[test]
fn size_changes_and_no_picture() {
    let Some(mut r) = renderer() else { return };
    for (w, h) in [(320usize, 180usize), (1280, 720), (320, 180)] {
        let data = stripes_nv12(w, h);
        let pic = Picture::Nv12 {
            width: w as u32,
            height: h as u32,
            data: &data,
            colour: Colour::SDR,
        };
        let rgba = r
            .render_to_rgba(Some(&pic), Over::default(), w as u32, h as u32)
            .unwrap();
        assert_stripes(&rgba, w, h, 3);
    }
    // Synthetic streams have no picture: a black frame.
    let rgba = r.render_to_rgba(None, Over::default(), 64, 64).unwrap();
    assert!(rgba.chunks(4).all(|p| p == [0, 0, 0, 255]));
}

#[test]
fn bad_pictures_are_errors_not_crashes() {
    let Some(mut r) = renderer() else { return };
    let short = Picture::Nv12 {
        width: 64,
        height: 64,
        data: &[0; 10],
        colour: Colour::SDR,
    };
    assert!(
        r.render_to_rgba(Some(&short), Over::default(), 64, 64)
            .is_err()
    );
    let odd = Picture::Nv12 {
        width: 63,
        height: 64,
        data: &[0; 63 * 96],
        colour: Colour::SDR,
    };
    assert!(
        r.render_to_rgba(Some(&odd), Over::default(), 64, 64)
            .is_err()
    );
    let nothing = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let not_nv12 = fernsicht_capture::DmaBuf {
        width: 64,
        height: 64,
        fourcc: fernsicht_capture::dmabuf::formats::XRGB8888,
        modifier: 0,
        objects: vec![Arc::new(std::fs::File::open(nothing).unwrap().into())],
        planes: vec![fernsicht_capture::DmaBufPlane {
            object: 0,
            offset: 0,
            pitch: 256,
        }],
    };
    let e = r
        .render_to_rgba(
            Some(&Picture::DmaBuf {
                image: &not_nv12,
                key: 1,
                colour: Colour::SDR,
            }),
            Over::default(),
            64,
            64,
        )
        .unwrap_err();
    assert!(
        matches!(e, fernsicht_render::vulkan::RenderError::Import(_)),
        "{e}"
    );
    // Still usable afterwards.
    let data = stripes_nv12(64, 64);
    let ok = Picture::Nv12 {
        width: 64,
        height: 64,
        data: &data,
        colour: Colour::SDR,
    };
    r.render_to_rgba(Some(&ok), Over::default(), 64, 64)
        .unwrap();
}

/// A square pointer image in one colour (BGRA, premultiplied).
fn square(size: u32, bgra: [u8; 4]) -> Arc<CursorImage> {
    Arc::new(CursorImage {
        width: size,
        height: size,
        pixels: bgra.repeat((size * size) as usize),
    })
}

#[test]
fn the_pointer_is_drawn_where_the_host_says() {
    let Some(mut r) = renderer() else { return };
    let (w, h) = (640usize, 360usize);
    let data = stripes_nv12(w, h);
    let pic = Picture::Nv12 {
        width: w as u32,
        height: h as u32,
        data: &data,
        colour: Colour::SDR,
    };
    // A magenta 16×16 pointer at (100, 50) on a screen twice the video
    // size: it shows as 8×8 at (50, 25).
    let pointer = CursorOverlay {
        serial: 1,
        image: square(16, [255, 0, 255, 255]),
        x: 100,
        y: 50,
        screen_width: 1280,
        screen_height: 720,
    };
    let rgba = r
        .render_to_rgba(Some(&pic), Some(&pointer).into(), w as u32, h as u32)
        .unwrap();
    assert_eq!(pixel(&rgba, w, 54, 29), (255, 0, 255), "inside the pointer");
    assert_eq!(pixel(&rgba, w, 52, 31), (255, 0, 255));
    assert_ne!(pixel(&rgba, w, 47, 29), (255, 0, 255), "left of it");
    assert_ne!(pixel(&rgba, w, 61, 29), (255, 0, 255), "right of it");
    assert_ne!(pixel(&rgba, w, 54, 35), (255, 0, 255), "below it");
    // Away from the pointer, the video is unchanged.
    assert_stripes(&rgba, w, h, 3);

    // Moved, same image (no new upload): drawn at the new place.
    let moved = CursorOverlay {
        x: 600,
        y: 400,
        ..pointer.clone()
    };
    let rgba = r
        .render_to_rgba(Some(&pic), Some(&moved).into(), w as u32, h as u32)
        .unwrap();
    assert_eq!(pixel(&rgba, w, 304, 204), (255, 0, 255));
    assert_ne!(pixel(&rgba, w, 54, 29), (255, 0, 255), "old place is clear");
}

#[test]
fn pointer_transparency_is_premultiplied_alpha() {
    let Some(mut r) = renderer() else { return };
    let (w, h) = (64usize, 64usize);
    // Black video: Y 16, Cb/Cr 128.
    let mut data = vec![16u8; w * h];
    data.extend(std::iter::repeat_n(128u8, w * h / 2));
    let pic = Picture::Nv12 {
        width: w as u32,
        height: h as u32,
        data: &data,
        colour: Colour::SDR,
    };
    // Half-transparent white, premultiplied: (128, 128, 128, 128).
    // Fully transparent pixels leave the video alone.
    let mut pixels = [128u8, 128, 128, 128].repeat(4 * 4);
    pixels.extend([0u8, 0, 0, 0].repeat(4 * 4));
    let pointer = CursorOverlay {
        serial: 7,
        image: Arc::new(CursorImage {
            width: 4,
            height: 8,
            pixels,
        }),
        x: 10,
        y: 10,
        screen_width: 64,
        screen_height: 64,
    };
    let rgba = r
        .render_to_rgba(Some(&pic), Some(&pointer).into(), w as u32, h as u32)
        .unwrap();
    let (gray, _, _) = pixel(&rgba, w, 11, 11);
    assert!((125..=131).contains(&gray), "half white over black: {gray}");
    assert_eq!(pixel(&rgba, w, 11, 16), (0, 0, 0), "transparent part");
}

#[test]
fn panels_lie_pixel_for_pixel_over_the_window() {
    let Some(mut r) = renderer() else { return };
    let panel = |serial, bgra, x, y| {
        Some(Panel {
            serial,
            image: square(8, bgra),
            x,
            y,
        })
    };
    // Without a picture (the host is away), the middle place empty.
    let (red, blue) = ([0, 0, 255, 255], [255, 0, 0, 255]);
    let panels = [panel(1, red, 3, 5), None, panel(1, blue, 50, 40)];
    let over = Over {
        pointer: None,
        panels: &panels,
    };
    let rgba = r.render_to_rgba(None, over, 64, 64).unwrap();
    for y in 0..64 {
        for x in 0..64 {
            let want = match (x, y) {
                (3..11, 5..13) => (255, 0, 0),
                (50..58, 40..48) => (0, 0, 255),
                _ => (0, 0, 0),
            };
            assert_eq!(pixel(&rgba, 64, x, y), want, "at ({x},{y})");
        }
    }
    // The same serial keeps the texture, a new one replaces it; what sticks
    // out of the window is cut off.
    let panels = [panel(1, blue, 0, 0), None, panel(2, red, -4, 60)];
    let over = Over {
        pointer: None,
        panels: &panels,
    };
    let rgba = r.render_to_rgba(None, over, 64, 64).unwrap();
    assert_eq!(pixel(&rgba, 64, 1, 1), (255, 0, 0), "still the first image");
    assert_eq!(pixel(&rgba, 64, 0, 63), (255, 0, 0));
    assert_eq!(pixel(&rgba, 64, 4, 63), (0, 0, 0));
}

#[test]
fn no_pointer_without_a_picture() {
    let Some(mut r) = renderer() else { return };
    let pointer = CursorOverlay {
        serial: 1,
        image: square(8, [255, 255, 255, 255]),
        x: 0,
        y: 0,
        screen_width: 64,
        screen_height: 64,
    };
    let rgba = r
        .render_to_rgba(None, Some(&pointer).into(), 64, 64)
        .unwrap();
    assert!(rgba.chunks(4).all(|p| p == [0, 0, 0, 255]));
}

#[cfg(feature = "vaapi")]
mod vaapi {
    use std::time::Instant;

    use fernsicht_capture::{Frame, PixelFormat};
    use fernsicht_codec::vaapi::{
        DEFAULT_RENDER_NODE, VaapiDecoder, VaapiEncoder, VaapiEncoderConfig,
    };
    use fernsicht_codec::{DecodedFrame, Decoder, EncodedFrame, Encoder, PictureKind};

    use super::*;

    fn render_node() -> Option<String> {
        match std::env::var("FERNSICHT_GPU").as_deref() {
            Ok("amd" | "intel") => {
                Some(std::env::var("FERNSICHT_RENDER_NODE").unwrap_or(DEFAULT_RENDER_NODE.into()))
            }
            _ => {
                eprintln!("skipped: set FERNSICHT_GPU=amd|intel");
                None
            }
        }
    }

    fn median(mut v: Vec<f64>) -> f64 {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    }

    #[test]
    fn decoder_dmabuf_is_shown_without_a_copy() {
        let Some(node) = render_node() else { return };
        let Some(mut r) = renderer() else { return };
        assert!(
            r.gpu().can_import_dmabuf(),
            "{} lacks DMA-BUF import",
            r.gpu().name()
        );
        let (w, h) = (1920u32, 1080u32);
        let mut enc = VaapiEncoder::new(&VaapiEncoderConfig {
            render_node: node.clone(),
            codec: fernsicht_proto::Codec::H264,
            width: w,
            height: h,
            fps: 60,
            bitrate_kbps: 20_000,
            colour: Colour::SDR,
        })
        .unwrap();
        let mut dec = VaapiDecoder::new(&node).unwrap();
        let mut frame = Frame::new(w, h, PixelFormat::Nv12);
        frame.data = stripes_nv12(w as usize, h as usize);
        let (mut out, mut d) = (EncodedFrame::default(), DecodedFrame::default());
        let (mut zero_copy_ms, mut download_ms) = (Vec::new(), Vec::new());
        // Rendering into a small target measures import + conversion +
        // draw without the cost of reading 8 MB back for the comparison.
        let (mut via_dmabuf, mut via_cpu) = (Vec::new(), Vec::new());
        for i in 0..60u64 {
            frame.seq = i;
            enc.encode(&frame, &mut out).unwrap();
            dec.decode(&out.data, &mut d).unwrap();

            let t = Instant::now();
            let pic = dec.picture(PictureKind::Gpu).unwrap().unwrap();
            assert!(matches!(pic, Picture::DmaBuf { .. }));
            r.render_to_rgba(Some(&pic), Over::default(), 16, 16)
                .unwrap();
            zero_copy_ms.push(t.elapsed().as_secs_f64() * 1e3);
            if i == 59 {
                via_dmabuf = r.render_to_rgba(Some(&pic), Over::default(), w, h).unwrap();
            }

            let t = Instant::now();
            let pic = dec.picture(PictureKind::Nv12).unwrap().unwrap();
            r.render_to_rgba(Some(&pic), Over::default(), 16, 16)
                .unwrap();
            download_ms.push(t.elapsed().as_secs_f64() * 1e3);
            if i == 59 {
                via_cpu = r.render_to_rgba(Some(&pic), Over::default(), w, h).unwrap();
            }
        }
        // Both ways show the stripes (encoding costs a little accuracy).
        assert_stripes(&via_dmabuf, w as usize, h as usize, 6);
        assert_stripes(&via_cpu, w as usize, h as usize, 6);
        let differ = via_dmabuf
            .iter()
            .zip(&via_cpu)
            .filter(|(a, b)| (i32::from(**a) - i32::from(**b)).abs() > 2)
            .count();
        assert!(
            differ < via_cpu.len() / 1000,
            "{differ} bytes differ between the two paths"
        );

        let summary = format!(
            "### Vulkan-Anzeige des VAAPI-Decoders, 1080p ({})\n\
             | Weg | Median: Bild holen, umrechnen, zeichnen |\n|---|---|\n\
             | DMA-BUF, ohne Kopie | {:.2} ms |\n\
             | Download über die CPU | {:.2} ms |\n",
            r.gpu().name(),
            median(zero_copy_ms.clone()),
            median(download_ms.clone()),
        );
        println!("{summary}");
        if let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            writeln!(f, "{summary}").unwrap();
        }
        assert!(
            median(zero_copy_ms) < median(download_ms),
            "zero copy should beat the download"
        );
    }
}

#[cfg(feature = "nvidia")]
mod nvidia {
    use std::time::Instant;

    use fernsicht_capture::{Frame, PixelFormat};
    use fernsicht_codec::nvidia::{NvdecDecoder, NvencConfig, NvencEncoder};
    use fernsicht_codec::{DecodedFrame, Decoder, EncodedFrame, Encoder, PictureKind};

    use super::*;

    fn nvidia() -> bool {
        let on = std::env::var("FERNSICHT_GPU").as_deref() == Ok("nvidia");
        if !on {
            eprintln!("skipped: set FERNSICHT_GPU=nvidia");
        }
        on
    }

    fn median(mut v: Vec<f64>) -> f64 {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    }

    #[test]
    fn nvdec_pictures_stay_on_the_gpu() {
        if !nvidia() {
            return;
        }
        let Some(mut r) = renderer() else { return };
        let (w, h) = (1920u32, 1080u32);
        let mut enc = NvencEncoder::new(&NvencConfig {
            gpu: 0,
            codec: fernsicht_proto::Codec::H264,
            width: w,
            height: h,
            fps: 60,
            bitrate_kbps: 20_000,
            intra_refresh: false,
            colour: Colour::SDR,
        })
        .unwrap();
        let mut dec = NvdecDecoder::new(0).unwrap();
        let mut frame = Frame::new(w, h, PixelFormat::Nv12);
        frame.data = stripes_nv12(w as usize, h as usize);
        let (mut out, mut d) = (EncodedFrame::default(), DecodedFrame::default());
        let (mut gpu_ms, mut download_ms) = (Vec::new(), Vec::new());
        // A small target measures copy + conversion + draw without reading
        // 8 MB back for the comparison.
        let (mut via_gpu, mut via_cpu) = (Vec::new(), Vec::new());
        for i in 0..60u64 {
            frame.seq = i;
            enc.encode(&frame, &mut out).unwrap();
            dec.decode(&out.data, &mut d).unwrap();

            let t = Instant::now();
            let pic = dec.picture(PictureKind::Gpu).unwrap().unwrap();
            assert!(
                matches!(pic, Picture::Exported { .. }),
                "NVDEC handed out {pic:?}"
            );
            r.render_to_rgba(Some(&pic), Over::default(), 16, 16)
                .unwrap();
            gpu_ms.push(t.elapsed().as_secs_f64() * 1e3);
            if i == 59 {
                via_gpu = r.render_to_rgba(Some(&pic), Over::default(), w, h).unwrap();
            }

            let t = Instant::now();
            let pic = dec.picture(PictureKind::Nv12).unwrap().unwrap();
            r.render_to_rgba(Some(&pic), Over::default(), 16, 16)
                .unwrap();
            download_ms.push(t.elapsed().as_secs_f64() * 1e3);
            if i == 59 {
                via_cpu = r.render_to_rgba(Some(&pic), Over::default(), w, h).unwrap();
            }
        }
        // Both ways show the stripes, and the same picture.
        assert_stripes(&via_gpu, w as usize, h as usize, 6);
        assert_stripes(&via_cpu, w as usize, h as usize, 6);
        let differ = via_gpu
            .iter()
            .zip(&via_cpu)
            .filter(|(a, b)| (i32::from(**a) - i32::from(**b)).abs() > 2)
            .count();
        assert!(
            differ < via_cpu.len() / 1000,
            "{differ} bytes differ between the two paths"
        );

        let summary = format!(
            "### Vulkan-Anzeige des NVDEC-Decoders, 1080p ({})\n\
             | Weg | Median: Bild holen, umrechnen, zeichnen |\n|---|---|\n\
             | CUDA-Speicher, auf der GPU kopiert | {:.2} ms |\n\
             | Download über die CPU | {:.2} ms |\n",
            r.gpu().name(),
            median(gpu_ms.clone()),
            median(download_ms.clone()),
        );
        println!("{summary}");
        if let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            writeln!(f, "{summary}").unwrap();
        }
        assert!(
            median(gpu_ms) < median(download_ms),
            "the GPU path should beat the download"
        );
    }
}

#[cfg(all(feature = "nvidia", feature = "vulkan-video"))]
mod vulkan_video {
    use std::time::Instant;

    use fernsicht_capture::{Frame, PixelFormat};
    use fernsicht_codec::nvidia::{NvencConfig, NvencEncoder};
    use fernsicht_codec::vulkan::{VulkanDecoder, decodes};
    use fernsicht_codec::{DecodedFrame, Decoder, EncodedFrame, Encoder, PictureKind};
    use fernsicht_proto::Codec;

    use super::*;

    fn median(mut v: Vec<f64>) -> f64 {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    }

    /// NVENC makes the stream; the Vulkan decoder decodes it on the
    /// renderer's device, which draws the decoded image where it is.
    fn decode_and_show(codec: Codec) {
        if std::env::var("FERNSICHT_GPU").as_deref() != Ok("nvidia") {
            eprintln!("skipped: set FERNSICHT_GPU=nvidia");
            return;
        }
        let Some(mut r) = renderer() else { return };
        if !decodes(r.gpu(), codec) {
            eprintln!(
                "skipped: {} has no Vulkan decoder for {codec:?}",
                r.gpu().name()
            );
            return;
        }
        let (w, h) = (1920u32, 1080u32);
        let mut enc = NvencEncoder::new(&NvencConfig {
            gpu: 0,
            codec,
            width: w,
            height: h,
            fps: 60,
            bitrate_kbps: 20_000,
            intra_refresh: false,
            colour: Colour::SDR,
        })
        .unwrap();
        let mut dec = VulkanDecoder::for_codec(r.gpu().clone(), codec).unwrap();
        let mut frame = Frame::new(w, h, PixelFormat::Nv12);
        frame.data = stripes_nv12(w as usize, h as usize);
        let (mut out, mut d) = (EncodedFrame::default(), DecodedFrame::default());
        let (mut in_place_ms, mut download_ms) = (Vec::new(), Vec::new());
        let (mut in_place, mut via_cpu) = (Vec::new(), Vec::new());
        for i in 0..60u64 {
            frame.seq = i;
            enc.encode(&frame, &mut out).unwrap();
            dec.decode(&out.data, &mut d).unwrap();
            assert_eq!((d.width, d.height), (w, h));
            let pic = dec.picture(PictureKind::Gpu).unwrap().unwrap();
            assert!(
                matches!(pic, Picture::Vulkan(_)),
                "the Vulkan decoder handed out {pic:?}"
            );
            // Waits for the decoder: both ways below start from a
            // decoded picture.
            r.render_to_rgba(Some(&pic), Over::default(), 16, 16)
                .unwrap();

            let t = Instant::now();
            let pic = dec.picture(PictureKind::Gpu).unwrap().unwrap();
            r.render_to_rgba(Some(&pic), Over::default(), 16, 16)
                .unwrap();
            in_place_ms.push(t.elapsed().as_secs_f64() * 1e3);
            if i == 59 {
                in_place = r.render_to_rgba(Some(&pic), Over::default(), w, h).unwrap();
            }

            let t = Instant::now();
            let pic = dec.picture(PictureKind::Nv12).unwrap().unwrap();
            r.render_to_rgba(Some(&pic), Over::default(), 16, 16)
                .unwrap();
            download_ms.push(t.elapsed().as_secs_f64() * 1e3);
            if i == 59 {
                via_cpu = r.render_to_rgba(Some(&pic), Over::default(), w, h).unwrap();
            }
        }
        assert!(dec.last_frame_is_bt709_limited());
        // Both ways show the stripes (no padding rows: the picture is
        // cropped from the larger image), and the same picture.
        assert_stripes(&in_place, w as usize, h as usize, 6);
        assert_stripes(&via_cpu, w as usize, h as usize, 6);
        let differ = in_place
            .iter()
            .zip(&via_cpu)
            .filter(|(a, b)| (i32::from(**a) - i32::from(**b)).abs() > 2)
            .count();
        assert!(
            differ < via_cpu.len() / 1000,
            "{differ} bytes differ between the two paths"
        );

        let summary = format!(
            "### Vulkan-Video-Decoder ({codec:?}), 1080p ({})\n\
             | Weg | Median: Bild holen, umrechnen, zeichnen |\n|---|---|\n\
             | Bild des Decoders, an Ort und Stelle | {:.2} ms |\n\
             | Download über die CPU | {:.2} ms |\n",
            r.gpu().name(),
            median(in_place_ms.clone()),
            median(download_ms.clone()),
        );
        println!("{summary}");
        if let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            writeln!(f, "{summary}").unwrap();
        }
        assert!(
            median(in_place_ms) < median(download_ms),
            "sampling in place should beat the download"
        );
    }

    #[test]
    fn vulkan_decoded_h264_is_sampled_in_place() {
        decode_and_show(Codec::H264);
    }

    #[test]
    fn vulkan_decoded_hevc_is_sampled_in_place() {
        decode_and_show(Codec::Hevc);
    }

    /// The stripes as a 10-bit screen buffer (XRGB2101010).
    fn stripes_xr30(w: usize, h: usize) -> Vec<u8> {
        let ten = |v: u8| (u32::from(v) * 1023 + 127) / 255;
        (0..w * h)
            .flat_map(|i| {
                let (r, g, b) = STRIPES[(i % w) * STRIPES.len() / w];
                (3 << 30 | ten(r) << 20 | ten(g) << 10 | ten(b)).to_le_bytes()
            })
            .collect()
    }

    #[test]
    fn ten_bit_pictures_from_nvdec_and_vulkan_video_show_right() {
        use fernsicht_capture::dmabuf::formats;
        use fernsicht_codec::nvidia::NvdecDecoder;
        if std::env::var("FERNSICHT_GPU").as_deref() != Ok("nvidia") {
            eprintln!("skipped: set FERNSICHT_GPU=nvidia");
            return;
        }
        let Some(mut r) = renderer() else { return };
        let (w, h) = (1280u32, 720u32);
        let image = fernsicht_gpu::testimage::upload_as_dmabuf(
            r.gpu(),
            w,
            h,
            formats::XRGB2101010,
            &stripes_xr30(w as usize, h as usize),
        )
        .unwrap();
        let colour = Colour::SDR.with_depth(Depth::Ten);
        let mut enc = NvencEncoder::new(&NvencConfig {
            gpu: 0,
            codec: Codec::Hevc,
            width: w,
            height: h,
            fps: 60,
            bitrate_kbps: 8_000,
            intra_refresh: false,
            colour,
        })
        .unwrap();
        let mut nvdec = NvdecDecoder::for_codec(0, Codec::Hevc).unwrap();
        let mut vulkan = VulkanDecoder::for_codec(r.gpu().clone(), Codec::Hevc).unwrap();
        let (mut out, mut d) = (EncodedFrame::default(), DecodedFrame::default());
        for i in 0..3 {
            let mut frame = Frame::from_dmabuf(image.clone());
            frame.seq = i;
            enc.encode(&frame, &mut out).unwrap();
            nvdec.decode(&out.data, &mut d).unwrap();
            vulkan.decode(&out.data, &mut d).unwrap();
        }
        let (w, h) = (w as usize, h as usize);
        let pic = nvdec.picture(PictureKind::Gpu).unwrap().unwrap();
        assert!(matches!(pic, Picture::Exported { colour: c, .. } if c == colour));
        let rgba = r
            .render_to_rgba(Some(&pic), Over::default(), w as u32, h as u32)
            .unwrap();
        assert_stripes(&rgba, w, h, 6);
        let pic = vulkan.picture(PictureKind::Gpu).unwrap().unwrap();
        assert!(matches!(&pic, Picture::Vulkan(p) if p.colour == colour));
        let rgba = r
            .render_to_rgba(Some(&pic), Over::default(), w as u32, h as u32)
            .unwrap();
        assert_stripes(&rgba, w, h, 6);
    }
}
