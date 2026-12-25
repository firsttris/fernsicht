//! H.264, HEVC and AV1 encode and decode in hardware over VAAPI, via FFmpeg.
//!
//! Works with AMD (radeonsi) and Intel (iHD). Settings follow what Sunshine
//! uses for low latency:
//!
//! - no B-frames, so every input frame produces its packet immediately
//! - an endless GOP: keyframes only on request (stream start, loss)
//! - CBR with a buffer of one frame, so frame sizes stay even
//! - `async_depth = 1`: the encoder does not queue frames internally
//!
//! Input is either NV12 in CPU memory, uploaded per frame, or an RGB
//! DMA-BUF (KMS capture). A DMA-BUF is imported without a copy and
//! converted to NV12 (BT.709, limited range) and scaled to the stream size
//! by the GPU's video processor (`scale_vaapi`).

use std::ffi::{CStr, CString, c_char, c_int};
use std::ptr;

use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::sync::Arc;

use fernsicht_capture::dmabuf::{BufferIdentity, DmaBuf, DmaBufPlane, formats, fourcc_name};
use fernsicht_capture::{Frame, PixelFormat};
use fernsicht_core::colour::{Colour, Depth, Primaries, Transfer};
use fernsicht_core::now_us;
use fernsicht_proto::Codec;
use ffmpeg_next::ffi;

use crate::ff;
use crate::ff::{
    check, eagain, ff_err, is_bt709_limited, nv12_from_frame, nv12_into_frame, signal_colour,
    yuv_format,
};
use crate::{CodecError, DecodedFrame, Decoder, EncodedFrame, Encoder, Picture, PictureKind};

/// Render node used when none is given.
pub const DEFAULT_RENDER_NODE: &str = "/dev/dri/renderD128";

#[link(name = "va")]
unsafe extern "C" {
    /// The driver's name and version, owned by the display.
    fn vaQueryVendorString(dpy: ffi::VADisplay) -> *const c_char;
    fn vaMaxNumProfiles(dpy: ffi::VADisplay) -> c_int;
    fn vaQueryConfigProfiles(dpy: ffi::VADisplay, profiles: *mut c_int, num: *mut c_int) -> c_int;
    fn vaMaxNumEntrypoints(dpy: ffi::VADisplay) -> c_int;
    fn vaQueryConfigEntrypoints(
        dpy: ffi::VADisplay,
        profile: c_int,
        entrypoints: *mut c_int,
        num: *mut c_int,
    ) -> c_int;
    /// Blocks until all work on `surface` (here: decoding into it) is done.
    fn vaSyncSurface(dpy: ffi::VADisplay, surface: ffi::VASurfaceID) -> c_int;
    fn vaCreateSurfaces(
        dpy: ffi::VADisplay,
        format: u32,
        width: u32,
        height: u32,
        surfaces: *mut ffi::VASurfaceID,
        num_surfaces: u32,
        attrib_list: *mut VaSurfaceAttrib,
        num_attribs: u32,
    ) -> c_int;
    fn vaDestroySurfaces(
        dpy: ffi::VADisplay,
        surfaces: *mut ffi::VASurfaceID,
        num_surfaces: c_int,
    ) -> c_int;
    fn vaGetConfigAttributes(
        dpy: ffi::VADisplay,
        profile: c_int,
        entrypoint: c_int,
        attrib_list: *mut VaConfigAttrib,
        num_attribs: c_int,
    ) -> c_int;
}

/// `VAConfigAttrib` (va.h).
#[repr(C)]
struct VaConfigAttrib {
    kind: c_int,
    value: u32,
}

/// `VAConfigAttribRTFormat` and its 10-bit 4:2:0 bit (va.h).
const VA_CONFIG_ATTRIB_RT_FORMAT: c_int = 0;
const VA_RT_FORMAT_YUV420_10: u32 = 0x100;
const VA_ATTRIB_NOT_SUPPORTED: u32 = 0x8000_0000;

// libva types FFmpeg's bindings leave opaque (va.h, va_drmcommon.h).
#[repr(C)]
#[derive(Clone, Copy)]
union VaGenericValueUnion {
    i: i32,
    p: *mut std::ffi::c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VaGenericValue {
    kind: c_int,
    value: VaGenericValueUnion,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VaSurfaceAttrib {
    kind: c_int,
    flags: u32,
    value: VaGenericValue,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VaDrmObject {
    fd: c_int,
    size: u32,
    drm_format_modifier: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VaDrmLayer {
    drm_format: u32,
    num_planes: u32,
    object_index: [u32; 4],
    offset: [u32; 4],
    pitch: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VaDrmPrimeSurfaceDescriptor {
    fourcc: u32,
    width: u32,
    height: u32,
    num_objects: u32,
    objects: [VaDrmObject; 4],
    num_layers: u32,
    layers: [VaDrmLayer; 4],
}

const VA_SURFACE_ATTRIB_SETTABLE: u32 = 2;
const VA_SURFACE_ATTRIB_MEMORY_TYPE: c_int = 6;
const VA_SURFACE_ATTRIB_EXTERNAL_BUFFER_DESCRIPTOR: c_int = 7;
const VA_GENERIC_VALUE_INTEGER: c_int = 1;
const VA_GENERIC_VALUE_POINTER: c_int = 3;
const VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2: i32 = 0x4000_0000;
const VA_RT_FORMAT_RGB32: u32 = 0x0002_0000;
const VA_RT_FORMAT_RGB32_10: u32 = 0x0020_0000;
const VA_FOURCC_BGRX: u32 = 0x5852_4742;
const VA_FOURCC_RGBX: u32 = 0x5842_4752;
const VA_FOURCC_X2R10G10B10: u32 = 0x3033_5258;
const VA_FOURCC_X2B10G10R10: u32 = 0x3033_4258;

const VA_PROFILE_H264_HIGH: c_int = 7;
const VA_PROFILE_HEVC_MAIN: c_int = 17;
const VA_PROFILE_HEVC_MAIN10: c_int = 18;
const VA_PROFILE_AV1_PROFILE0: c_int = 32;
const VA_ENTRYPOINT_VLD: c_int = 1;
const VA_ENTRYPOINT_ENC_SLICE: c_int = 6;
const VA_ENTRYPOINT_ENC_SLICE_LP: c_int = 8;

/// The VA driver behind `render_node` as it names itself, e.g. `Mesa
/// Gallium driver 26.2.4 for AMD Radeon RX 7800 XT (radeonsi, …)`; `None`
/// if the node cannot be opened.
pub fn driver(render_node: &str) -> Option<String> {
    let device = VaapiDevice::open(render_node).ok()?;
    // SAFETY: an open display; the string lives as long as the display and
    // is copied before the device is dropped.
    unsafe {
        let s = vaQueryVendorString(device.display());
        (!s.is_null()).then(|| CStr::from_ptr(s).to_string_lossy().into_owned())
    }
}

/// Whether this driver (as [`driver`] names it) on this kernel release
/// (`/proc/sys/kernel/osrelease`) is known to hang the GPU's video encoder
/// when an encoder is made anew at a size used before: Mesa 26.2 (26.2.4
/// seen) with Linux 7.3 fails to map the output buffer ("Failed to map
/// output buffers"), the VCN ring times out and the kernel resets the GPU.
/// Mesa 26.0.3 on Linux 7.3 and Mesa 26.2.4 on Linux 7.2 are fine.
pub fn known_encoder_hang(driver: &str, kernel: &str) -> bool {
    let version = |s: &str, after: &str| -> Option<(u32, u32)> {
        let rest = s.split(after).nth(1)?.trim_start();
        let mut parts = rest.split(|c: char| !c.is_ascii_digit());
        Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
    };
    let mesa = version(driver, "Mesa Gallium driver");
    let linux = version(&format!(" {kernel}"), " ");
    matches!((mesa, linux), (Some((26, 2)), Some(k)) if k >= (7, 3))
}

/// Whether the GPU behind `render_node` decodes `codec` (H.264 High, HEVC
/// Main or AV1 Main) in hardware. False if the node cannot be opened.
pub fn decodes(render_node: &str, codec: Codec) -> bool {
    decodes_in(render_node, codec, Depth::Eight)
}

/// [`decodes`] at `depth` (10 bit: HEVC Main 10, AV1 Main in 10 bit).
pub fn decodes_in(render_node: &str, codec: Codec, depth: Depth) -> bool {
    supports(render_node, codec, depth, &[VA_ENTRYPOINT_VLD])
}

/// Whether the GPU behind `render_node` encodes `codec` in hardware (full
/// or low-power entry point). False if the node cannot be opened.
pub fn encodes(render_node: &str, codec: Codec) -> bool {
    encodes_in(render_node, codec, Depth::Eight)
}

/// [`encodes`] at `depth`.
pub fn encodes_in(render_node: &str, codec: Codec, depth: Depth) -> bool {
    supports(
        render_node,
        codec,
        depth,
        &[VA_ENTRYPOINT_ENC_SLICE, VA_ENTRYPOINT_ENC_SLICE_LP],
    )
}

/// The VA profile for `codec` at `depth`; `None` where none is (H.264 in
/// 10 bit: no hardware has High 10).
fn va_profile(codec: Codec, depth: Depth) -> Option<c_int> {
    Some(match (codec, depth) {
        (Codec::H264, Depth::Eight) => VA_PROFILE_H264_HIGH,
        (Codec::Hevc, Depth::Eight) => VA_PROFILE_HEVC_MAIN,
        (Codec::Hevc, Depth::Ten) => VA_PROFILE_HEVC_MAIN10,
        // AV1 Main covers 8 and 10 bit; the surface formats tell.
        (Codec::Av1, _) => VA_PROFILE_AV1_PROFILE0,
        _ => return None,
    })
}

/// Whether the driver offers `codec`'s profile with one of `entrypoints`,
/// and at 10 bit with 10-bit 4:2:0 surfaces.
fn supports(render_node: &str, codec: Codec, depth: Depth, entrypoints: &[c_int]) -> bool {
    let Some(profile) = va_profile(codec, depth) else {
        return false;
    };
    let Ok(device) = VaapiDevice::open(render_node) else {
        return false;
    };
    let dpy = device.display();
    // SAFETY: queries on an open display into buffers of the reported size.
    unsafe {
        let mut profiles = vec![0; vaMaxNumProfiles(dpy).max(0) as usize];
        let mut n = 0;
        if vaQueryConfigProfiles(dpy, profiles.as_mut_ptr(), &mut n) != 0 {
            return false;
        }
        profiles.truncate(n.max(0) as usize);
        if !profiles.contains(&profile) {
            return false;
        }
        let mut offered = vec![0; vaMaxNumEntrypoints(dpy).max(0) as usize];
        let mut n = 0;
        if vaQueryConfigEntrypoints(dpy, profile, offered.as_mut_ptr(), &mut n) != 0 {
            return false;
        }
        offered.truncate(n.max(0) as usize);
        entrypoints
            .iter()
            .filter(|e| offered.contains(e))
            .any(|&e| {
                depth == Depth::Eight || {
                    let mut attrib = VaConfigAttrib {
                        kind: VA_CONFIG_ATTRIB_RT_FORMAT,
                        value: 0,
                    };
                    vaGetConfigAttributes(dpy, profile, e, &mut attrib, 1) == 0
                        && attrib.value != VA_ATTRIB_NOT_SUPPORTED
                        && attrib.value & VA_RT_FORMAT_YUV420_10 != 0
                }
            })
    }
}

/// A VAAPI device (one render node), shared by encoder and decoder contexts.
pub struct VaapiDevice {
    ctx: *mut ffi::AVBufferRef,
}

// SAFETY: the device reference is only used by the thread that owns the
// encoder or decoder holding it; FFmpeg device contexts are thread-safe to
// reference-count.
unsafe impl Send for VaapiDevice {}

impl VaapiDevice {
    pub fn open(render_node: &str) -> Result<Self, CodecError> {
        let node = CString::new(render_node)
            .map_err(|_| CodecError::Backend("render node path contains NUL".into()))?;
        let mut ctx = ptr::null_mut();
        // SAFETY: valid out-pointer and NUL-terminated device string.
        check("open VAAPI device", unsafe {
            ffi::av_hwdevice_ctx_create(
                &mut ctx,
                ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
                node.as_ptr(),
                ptr::null_mut(),
                0,
            )
        })?;
        Ok(Self { ctx })
    }

    fn display(&self) -> ffi::VADisplay {
        // SAFETY: a VAAPI device context's hwctx is an AVVAAPIDeviceContext.
        unsafe {
            let dc = (*self.ctx).data as *mut ffi::AVHWDeviceContext;
            (*((*dc).hwctx as *mut ffi::AVVAAPIDeviceContext)).display
        }
    }

    fn new_ref(&self) -> *mut ffi::AVBufferRef {
        // SAFETY: self.ctx is a valid buffer reference.
        unsafe { ffi::av_buffer_ref(self.ctx) }
    }
}

impl Drop for VaapiDevice {
    fn drop(&mut self) {
        // SAFETY: we own this reference.
        unsafe { ffi::av_buffer_unref(&mut self.ctx) };
    }
}

/// Encoder settings.
#[derive(Clone, Debug)]
pub struct VaapiEncoderConfig {
    pub render_node: String,
    /// H.264, HEVC or AV1.
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// The stream's colour: 10 bit takes the screen (DMA-BUF) only, CPU
    /// input is 8-bit NV12.
    pub colour: Colour,
}

pub struct VaapiEncoder {
    _device: VaapiDevice,
    ctx: *mut ffi::AVCodecContext,
    frames: *mut ffi::AVBufferRef,
    sw: *mut ffi::AVFrame,
    hw: *mut ffi::AVFrame,
    pkt: *mut ffi::AVPacket,
    codec: Codec,
    width: u32,
    height: u32,
    fps: u32,
    colour: Colour,
    /// Built on the first DMA-BUF frame, rebuilt when its geometry changes.
    converter: Option<GpuConverter>,
    force_keyframe: bool,
    next_pts: i64,
}

// SAFETY: all FFmpeg objects are owned exclusively by this value and only
// touched through &mut self.
unsafe impl Send for VaapiEncoder {}

impl VaapiEncoder {
    pub fn new(cfg: &VaapiEncoderConfig) -> Result<Self, CodecError> {
        if !cfg.width.is_multiple_of(2) || !cfg.height.is_multiple_of(2) || cfg.fps == 0 {
            return Err(CodecError::Backend(
                "width/height must be even, fps > 0".into(),
            ));
        }
        let device = VaapiDevice::open(&cfg.render_node)?;
        // SAFETY: every pointer below is checked before use and released in
        // Drop; the struct is built incrementally so Drop sees nulls for
        // anything not yet created.
        unsafe {
            let mut enc = Self {
                _device: device,
                ctx: ptr::null_mut(),
                frames: ptr::null_mut(),
                sw: ffi::av_frame_alloc(),
                hw: ffi::av_frame_alloc(),
                pkt: ffi::av_packet_alloc(),
                codec: cfg.codec,
                width: cfg.width,
                height: cfg.height,
                fps: cfg.fps,
                colour: cfg.colour,
                converter: None,
                force_keyframe: true,
                next_pts: 0,
            };
            if enc.sw.is_null() || enc.hw.is_null() || enc.pkt.is_null() {
                return Err(CodecError::Backend("out of memory".into()));
            }

            // Hardware frame pool the uploads go into.
            enc.frames = ffi::av_hwframe_ctx_alloc(enc._device.ctx);
            if enc.frames.is_null() {
                return Err(CodecError::Backend("av_hwframe_ctx_alloc failed".into()));
            }
            let fc = (*enc.frames).data as *mut ffi::AVHWFramesContext;
            (*fc).format = ffi::AVPixelFormat::AV_PIX_FMT_VAAPI;
            (*fc).sw_format = yuv_format(cfg.colour.depth);
            (*fc).width = cfg.width as c_int;
            (*fc).height = cfg.height as c_int;
            (*fc).initial_pool_size = 4;
            check(
                "init VAAPI frame pool",
                ffi::av_hwframe_ctx_init(enc.frames),
            )?;
            enc.ctx = enc.open_codec(cfg.bitrate_kbps)?;

            (*enc.sw).format = yuv_format(cfg.colour.depth) as c_int;
            (*enc.sw).width = cfg.width as c_int;
            (*enc.sw).height = cfg.height as c_int;
            check("allocate upload frame", ffi::av_frame_get_buffer(enc.sw, 0))?;
            Ok(enc)
        }
    }

    /// The codec context: CBR at `kbps`, on this encoder's frame pool.
    ///
    /// # Safety
    /// `self.frames` is an initialised VAAPI frame pool.
    unsafe fn open_codec(&self, kbps: u32) -> Result<*mut ffi::AVCodecContext, CodecError> {
        let names = ff::names(self.codec, ff::Backend::Vaapi, self.colour.depth)?;
        let mut opts = vec![(c"rc_mode", c"CBR"), (c"async_depth", c"1")];
        if let Some(profile) = names.profile {
            opts.push((c"profile", profile));
        }
        let (width, height, fps, frames) = (self.width, self.height, self.fps, self.frames);
        let colour = self.colour;
        // SAFETY: open_encoder hands over a fresh context; frames is valid
        // per the contract.
        unsafe {
            ff::open_encoder(names.encoder, &opts, |c| {
                (*c).width = width as c_int;
                (*c).height = height as c_int;
                (*c).time_base = ffi::AVRational {
                    num: 1,
                    den: fps as c_int,
                };
                (*c).framerate = ffi::AVRational {
                    num: fps as c_int,
                    den: 1,
                };
                (*c).pix_fmt = ffi::AVPixelFormat::AV_PIX_FMT_VAAPI;
                (*c).hw_frames_ctx = ffi::av_buffer_ref(frames);
                (*c).max_b_frames = 0;
                (*c).gop_size = c_int::MAX;
                (*c).keyint_min = c_int::MAX;
                ff::set_cbr(c, kbps, fps);
                (*c).flags |=
                    (ffi::AV_CODEC_FLAG_LOW_DELAY | ffi::AV_CODEC_FLAG_CLOSED_GOP) as c_int;
                (*c).thread_count = 1;
                // The way scale_vaapi converts to YCbCr, written into the
                // stream.
                signal_colour(c, colour);
            })
        }
    }

    /// Screen buffers whose import is kept (see `DmaBuf::identity`).
    pub fn cached_imports(&self) -> usize {
        self.converter.as_ref().map_or(0, |c| c.imports.len())
    }

    /// Copies an NV12 frame into the reusable CPU frame.
    unsafe fn fill_sw(&mut self, frame: &Frame) -> Result<(), CodecError> {
        let (w, h) = (self.width as usize, self.height as usize);
        // SAFETY (whole fn): sw was allocated for w×h NV12 in new(); the
        // source slices are bounds-checked by the caller.
        unsafe {
            check(
                "make upload frame writable",
                ffi::av_frame_make_writable(self.sw),
            )?;
            nv12_into_frame(&frame.data, self.sw, w, h);
        }
        Ok(())
    }
}

impl VaapiEncoder {
    /// CPU NV12 → `self.hw`.
    unsafe fn upload(&mut self, frame: &Frame) -> Result<(), CodecError> {
        if self.colour.depth != Depth::Eight {
            return Err(CodecError::Backend(
                "a 10-bit stream takes the screen (DMA-BUF), not CPU pictures".into(),
            ));
        }
        if frame.format != PixelFormat::Nv12
            || frame.width != self.width
            || frame.height != self.height
            || frame.data.len() < PixelFormat::Nv12.frame_bytes(self.width, self.height)
        {
            return Err(CodecError::Backend(
                "input must be NV12 at the configured size".into(),
            ));
        }
        // SAFETY: see encode().
        unsafe {
            self.fill_sw(frame)?;
            check(
                "get VAAPI surface",
                ffi::av_hwframe_get_buffer(self.frames, self.hw, 0),
            )?;
            check(
                "upload to VAAPI surface",
                ffi::av_hwframe_transfer_data(self.hw, self.sw, 0),
            )?;
        }
        Ok(())
    }

    /// RGB DMA-BUF → NV12 surface in `self.hw`, all on the GPU.
    unsafe fn convert_dmabuf(&mut self, image: &DmaBuf) -> Result<(), CodecError> {
        image
            .validate()
            .map_err(|e| CodecError::Backend(e.to_string()))?;
        let key = (image.fourcc, image.width, image.height);
        if self.converter.as_ref().is_none_or(|c| c.key != key) {
            self.converter = None;
            self.converter = Some(GpuConverter::new(
                &self._device,
                key,
                (self.width, self.height),
                self.fps,
                self.colour,
            )?);
        }
        let conv = self.converter.as_mut().expect("just built");
        // SAFETY: hw is an empty frame owned by us.
        unsafe { conv.convert(image, self.hw) }
    }
}

impl Encoder for VaapiEncoder {
    fn codec(&self) -> Codec {
        self.codec
    }

    fn colour(&self) -> Colour {
        self.colour
    }

    fn encode(&mut self, frame: &Frame, out: &mut EncodedFrame) -> Result<(), CodecError> {
        out.data.clear();
        out.keyframe = false;
        // SAFETY: all pointers were created in new() and stay valid.
        unsafe {
            ffi::av_frame_unref(self.hw);
            match &frame.dmabuf {
                Some(image) => self.convert_dmabuf(image)?,
                None => self.upload(frame)?,
            }
            (*self.hw).pts = self.next_pts;
            self.next_pts += 1;
            if self.force_keyframe {
                // Makes the VAAPI encoder emit an IDR frame.
                (*self.hw).pict_type = ffi::AVPictureType::AV_PICTURE_TYPE_I;
            }
            check("send frame", ffi::avcodec_send_frame(self.ctx, self.hw))?;
            self.force_keyframe = false;

            loop {
                let r = ffi::avcodec_receive_packet(self.ctx, self.pkt);
                if eagain(r) {
                    break;
                }
                check("receive packet", r)?;
                let p = &*self.pkt;
                out.data
                    .extend_from_slice(std::slice::from_raw_parts(p.data, p.size as usize));
                out.keyframe |= p.flags & ffi::AV_PKT_FLAG_KEY as c_int != 0;
                ffi::av_packet_unref(self.pkt);
            }
        }
        crate::filler::strip(self.codec, &mut out.data);
        if out.data.is_empty() {
            // With no B-frames and async_depth 1 this must not happen; a
            // buffering encoder would add a frame of latency.
            return Err(CodecError::Backend(
                "encoder returned no packet for the frame".into(),
            ));
        }
        out.seq = frame.seq;
        out.capture_us = frame.capture_us;
        out.capture_ready_us = frame.ready_us;
        out.encoded_us = now_us();
        Ok(())
    }

    fn request_keyframe(&mut self) {
        self.force_keyframe = true;
    }

    fn set_bitrate(&mut self, kbps: u32) -> Result<(), CodecError> {
        // FFmpeg sets VAAPI's rate control when the codec opens: a new codec
        // context on the same display, frame pool and filter graph. It
        // starts with a keyframe.
        // SAFETY: frames is initialised (new() succeeded); no frame is in
        // flight between encode() calls, so the old context can go.
        unsafe {
            let ctx = self.open_codec(kbps)?;
            ffi::avcodec_free_context(&mut self.ctx);
            self.ctx = ctx;
        }
        self.force_keyframe = true;
        Ok(())
    }
}

impl Drop for VaapiEncoder {
    fn drop(&mut self) {
        self.converter = None;
        // SAFETY: each pointer is either null or owned by us.
        unsafe {
            ffi::avcodec_free_context(&mut self.ctx);
            ffi::av_frame_free(&mut self.sw);
            ffi::av_frame_free(&mut self.hw);
            ffi::av_packet_free(&mut self.pkt);
            ffi::av_buffer_unref(&mut self.frames);
        }
    }
}

/// How a DRM format is imported into VAAPI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ImportFormat {
    /// The format without alpha: scanout ignores alpha, and so do we.
    drm: u32,
    va_fourcc: u32,
    rt_format: u32,
    /// A format of the same depth for FFmpeg's bookkeeping; the driver
    /// takes the real layout from the imported surface.
    sw_format: ffi::AVPixelFormat,
}

/// Formats KMS and PipeWire hand out for desktops: 8 bit, and the 10 bit
/// that KDE Plasma uses on AMD (`AB30`).
fn import_format(fourcc: u32) -> Result<ImportFormat, CodecError> {
    use ffi::AVPixelFormat::{AV_PIX_FMT_BGR0, AV_PIX_FMT_X2RGB10LE};
    let (drm, va_fourcc, rt_format, sw_format) = match fourcc {
        formats::XRGB8888 | formats::ARGB8888 => (
            formats::XRGB8888,
            VA_FOURCC_BGRX,
            VA_RT_FORMAT_RGB32,
            AV_PIX_FMT_BGR0,
        ),
        formats::XBGR8888 | formats::ABGR8888 => (
            formats::XBGR8888,
            VA_FOURCC_RGBX,
            VA_RT_FORMAT_RGB32,
            AV_PIX_FMT_BGR0,
        ),
        formats::XRGB2101010 | formats::ARGB2101010 => (
            formats::XRGB2101010,
            VA_FOURCC_X2R10G10B10,
            VA_RT_FORMAT_RGB32_10,
            AV_PIX_FMT_X2RGB10LE,
        ),
        formats::XBGR2101010 | formats::ABGR2101010 => (
            formats::XBGR2101010,
            VA_FOURCC_X2B10G10R10,
            VA_RT_FORMAT_RGB32_10,
            AV_PIX_FMT_X2RGB10LE,
        ),
        other => {
            return Err(CodecError::Backend(format!(
                "DMA-BUF format {} is not supported",
                fourcc_name(other)
            )));
        }
    };
    Ok(ImportFormat {
        drm,
        va_fourcc,
        rt_format,
        sw_format,
    })
}

/// An imported surface, destroyed when FFmpeg drops the last reference.
struct ImportedSurface {
    display: ffi::VADisplay,
    id: ffi::VASurfaceID,
}

unsafe extern "C" fn release_surface(_opaque: *mut std::ffi::c_void, data: *mut u8) {
    // SAFETY: data came from Box::into_raw in GpuConverter::import.
    let mut s = unsafe { Box::from_raw(data as *mut ImportedSurface) };
    // SAFETY: the surface was created by vaCreateSurfaces on this display
    // and nothing references it any more.
    unsafe { vaDestroySurfaces(s.display, &mut s.id, 1) };
}

/// `scale_vaapi`'s settings: the stream size, NV12 or P010, the matrix of
/// `colour`, limited range, chroma on the even columns; at HDR the
/// primaries and PQ, as they come in.
fn scale_args(w: u32, h: u32, colour: Colour) -> String {
    let format = match colour.depth {
        Depth::Eight => "nv12",
        Depth::Ten => "p010",
    };
    let colours = match (colour.primaries, colour.transfer) {
        (Primaries::Bt709, _) => "out_color_matrix=bt709".to_string(),
        (Primaries::Bt2020, transfer) => format!(
            "out_color_matrix=bt2020nc:out_color_primaries=bt2020:out_color_transfer={}",
            match transfer {
                Transfer::Sdr => "bt2020-10",
                Transfer::Pq => "smpte2084",
            }
        ),
    };
    format!("w={w}:h={h}:format={format}:{colours}:out_range=tv:out_chroma_location=left")
}

/// Imports RGB DMA-BUFs as VAAPI surfaces and converts them to NV12 (P010)
/// at the stream size with the video processor: `buffer → scale_vaapi →
/// sink`.
struct GpuConverter {
    /// (fourcc, width, height) of the input this was built for.
    key: (u32, u32, u32),
    /// Frames context the imported surfaces belong to (no own pool).
    import_frames: *mut ffi::AVBufferRef,
    graph: *mut ffi::AVFilterGraph,
    src: *mut ffi::AVFilterContext,
    sink: *mut ffi::AVFilterContext,
    display: ffi::VADisplay,
    format: ImportFormat,
    /// What the screen holds, and so the stream (its depth aside).
    colour: Colour,
    input: *mut ffi::AVFrame,
    next_pts: i64,
    /// Surfaces of recently seen buffers, the most recent last; each
    /// reference owns its surface.
    imports: Vec<(BufferIdentity, *mut ffi::AVBufferRef)>,
}

/// Imports kept; display servers use two or three buffers per output.
const MAX_IMPORTS: usize = 4;

impl GpuConverter {
    fn new(
        device: &VaapiDevice,
        key: (u32, u32, u32),
        (out_w, out_h): (u32, u32),
        fps: u32,
        colour: Colour,
    ) -> Result<Self, CodecError> {
        let (fourcc, w, h) = key;
        let format = import_format(fourcc)?;
        // SAFETY: as in VaapiEncoder::new, pointers are checked and Drop
        // handles a partly built value.
        unsafe {
            let mut conv = Self {
                key,
                import_frames: ffi::av_hwframe_ctx_alloc(device.ctx),
                graph: ffi::avfilter_graph_alloc(),
                src: ptr::null_mut(),
                sink: ptr::null_mut(),
                display: device.display(),
                format,
                colour,
                input: ffi::av_frame_alloc(),
                next_pts: 0,
                imports: Vec::new(),
            };
            if conv.import_frames.is_null() || conv.graph.is_null() || conv.input.is_null() {
                return Err(CodecError::Backend("out of memory".into()));
            }
            let fc = (*conv.import_frames).data as *mut ffi::AVHWFramesContext;
            (*fc).format = ffi::AVPixelFormat::AV_PIX_FMT_VAAPI;
            (*fc).sw_format = format.sw_format;
            (*fc).width = w as c_int;
            (*fc).height = h as c_int;
            check(
                "init VAAPI import context",
                ffi::av_hwframe_ctx_init(conv.import_frames),
            )?;

            let g = conv.graph;
            conv.src = ffi::avfilter_graph_alloc_filter(
                g,
                ffi::avfilter_get_by_name(c"buffer".as_ptr()),
                c"in".as_ptr(),
            );
            let scale = ffi::avfilter_graph_alloc_filter(
                g,
                ffi::avfilter_get_by_name(c"scale_vaapi".as_ptr()),
                c"convert".as_ptr(),
            );
            conv.sink = ffi::avfilter_graph_alloc_filter(
                g,
                ffi::avfilter_get_by_name(c"buffersink".as_ptr()),
                c"out".as_ptr(),
            );
            if conv.src.is_null() || scale.is_null() || conv.sink.is_null() {
                return Err(CodecError::Backend(
                    "FFmpeg lacks the buffer, scale_vaapi or buffersink filter".into(),
                ));
            }

            let par = ffi::av_buffersrc_parameters_alloc();
            if par.is_null() {
                return Err(CodecError::Backend("out of memory".into()));
            }
            (*par).format = ffi::AVPixelFormat::AV_PIX_FMT_VAAPI as c_int;
            (*par).width = w as c_int;
            (*par).height = h as c_int;
            (*par).time_base = ffi::AVRational {
                num: 1,
                den: fps as c_int,
            };
            (*par).sample_aspect_ratio = ffi::AVRational { num: 1, den: 1 };
            (*par).hw_frames_ctx = conv.import_frames;
            let r = ffi::av_buffersrc_parameters_set(conv.src, par);
            ffi::av_free(par as *mut _);
            check("configure buffer source", r)?;
            check(
                "init buffer source",
                ffi::avfilter_init_str(conv.src, ptr::null()),
            )?;

            let args = CString::new(scale_args(out_w, out_h, colour)).expect("no NUL");
            check(
                "init scale_vaapi",
                ffi::avfilter_init_str(scale, args.as_ptr()),
            )?;
            check(
                "init buffer sink",
                ffi::avfilter_init_str(conv.sink, ptr::null()),
            )?;
            check("link source", ffi::avfilter_link(conv.src, 0, scale, 0))?;
            check("link sink", ffi::avfilter_link(scale, 0, conv.sink, 0))?;
            check(
                "configure filter graph",
                ffi::avfilter_graph_config(g, ptr::null_mut()),
            )?;
            Ok(conv)
        }
    }

    /// Imports `image` as a VAAPI surface (no copy) into `self.input`.
    /// Puts `image` into `input`: the surface imported for this buffer
    /// before, or a new import (kept for the next time).
    unsafe fn import(&mut self, image: &DmaBuf) -> Result<(), CodecError> {
        let identity = image.identity();
        let cached = identity
            .as_ref()
            .and_then(|k| self.imports.iter().position(|(c, _)| c == k));
        // SAFETY: the references in the cache own live surfaces.
        let buf = unsafe {
            match cached {
                Some(i) => {
                    let entry = self.imports.remove(i);
                    let buf = ffi::av_buffer_ref(entry.1);
                    self.imports.push(entry);
                    buf
                }
                None => {
                    let buf = self.create_surface(image)?;
                    let keep = identity.map(|k| (k, ffi::av_buffer_ref(buf)));
                    if let Some(entry) = keep.filter(|(_, r)| !r.is_null()) {
                        self.imports.push(entry);
                        if self.imports.len() > MAX_IMPORTS {
                            // Still referenced while the graph uses it.
                            let (_, mut old) = self.imports.remove(0);
                            ffi::av_buffer_unref(&mut old);
                        }
                    }
                    buf
                }
            }
        };
        if buf.is_null() {
            return Err(CodecError::Backend("out of memory".into()));
        }
        // SAFETY: `input` is ours; the buffer's data is an ImportedSurface,
        // and the frame owns the reference from here on.
        unsafe {
            let id = (*((*buf).data as *const ImportedSurface)).id;
            ffi::av_frame_unref(self.input);
            let f = &mut *self.input;
            f.buf[0] = buf;
            f.data[3] = id as usize as *mut u8;
            f.format = ffi::AVPixelFormat::AV_PIX_FMT_VAAPI as c_int;
            f.width = image.width as c_int;
            f.height = image.height as c_int;
            f.hw_frames_ctx = ffi::av_buffer_ref(self.import_frames);
            // A desktop: full-range RGB, sRGB or (HDR) PQ BT.2020: the
            // same primaries and transfer out as in, so the video
            // processor applies the matrix only.
            f.color_range = ffi::AVColorRange::AVCOL_RANGE_JPEG;
            f.colorspace = ffi::AVColorSpace::AVCOL_SPC_RGB;
            let (_, primaries, trc) = ff::tags(self.colour);
            f.color_primaries = primaries;
            f.color_trc = match self.colour.transfer {
                Transfer::Sdr => ffi::AVColorTransferCharacteristic::AVCOL_TRC_IEC61966_2_1,
                Transfer::Pq => trc,
            };
            f.pts = self.next_pts;
        }
        self.next_pts += 1;
        Ok(())
    }

    /// Imports `image` as a VAAPI surface, owned by the returned buffer.
    unsafe fn create_surface(&self, image: &DmaBuf) -> Result<*mut ffi::AVBufferRef, CodecError> {
        let mut desc = VaDrmPrimeSurfaceDescriptor {
            fourcc: self.format.va_fourcc,
            width: image.width,
            height: image.height,
            num_objects: image.objects.len() as u32,
            num_layers: 1,
            ..Default::default()
        };
        for (o, fd) in desc.objects.iter_mut().zip(&image.objects) {
            *o = VaDrmObject {
                fd: fd.as_raw_fd(),
                size: u32::try_from(object_size(fd)?)
                    .map_err(|_| CodecError::Backend("DMA-BUF larger than 4 GiB".into()))?,
                drm_format_modifier: image.modifier,
            };
        }
        let layer = &mut desc.layers[0];
        layer.drm_format = self.format.drm;
        layer.num_planes = image.planes.len() as u32;
        for (i, p) in image.planes.iter().enumerate() {
            layer.object_index[i] = p.object as u32;
            layer.offset[i] = p.offset;
            layer.pitch[i] = p.pitch;
        }
        let mut attribs = [
            VaSurfaceAttrib {
                kind: VA_SURFACE_ATTRIB_MEMORY_TYPE,
                flags: VA_SURFACE_ATTRIB_SETTABLE,
                value: VaGenericValue {
                    kind: VA_GENERIC_VALUE_INTEGER,
                    value: VaGenericValueUnion {
                        i: VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2,
                    },
                },
            },
            VaSurfaceAttrib {
                kind: VA_SURFACE_ATTRIB_EXTERNAL_BUFFER_DESCRIPTOR,
                flags: VA_SURFACE_ATTRIB_SETTABLE,
                value: VaGenericValue {
                    kind: VA_GENERIC_VALUE_POINTER,
                    value: VaGenericValueUnion {
                        p: (&raw mut desc).cast(),
                    },
                },
            },
        ];
        let mut id: ffi::VASurfaceID = 0;
        // SAFETY: the descriptor borrows the file descriptors in `image`
        // only for this call; the driver takes its own reference to the
        // memory.
        let r = unsafe {
            vaCreateSurfaces(
                self.display,
                self.format.rt_format,
                image.width,
                image.height,
                &mut id,
                1,
                attribs.as_mut_ptr(),
                attribs.len() as u32,
            )
        };
        if r != 0 {
            return Err(CodecError::Backend(format!(
                "the driver cannot import this DMA-BUF ({} {}×{}, modifier {:#x}): VA error {r}",
                fourcc_name(image.fourcc),
                image.width,
                image.height,
                image.modifier
            )));
        }
        let surface = Box::into_raw(Box::new(ImportedSurface {
            display: self.display,
            id,
        }));
        // SAFETY: the buffer owns the surface from here on.
        unsafe {
            let buf = ffi::av_buffer_create(
                surface.cast(),
                std::mem::size_of::<ImportedSurface>(),
                Some(release_surface),
                ptr::null_mut(),
                0,
            );
            if buf.is_null() {
                release_surface(ptr::null_mut(), surface.cast());
                return Err(CodecError::Backend("out of memory".into()));
            }
            Ok(buf)
        }
    }

    /// Imports `image` and writes the converted NV12 surface into `out`.
    unsafe fn convert(&mut self, image: &DmaBuf, out: *mut ffi::AVFrame) -> Result<(), CodecError> {
        if image.planes.len() > 4 || image.objects.len() > 4 {
            return Err(CodecError::Backend("too many DMA-BUF planes".into()));
        }
        // SAFETY: input and out are valid frames; the graph takes our
        // reference to the imported surface (and resets `input`).
        unsafe {
            self.import(image)?;
            check(
                "feed video processor",
                ffi::av_buffersrc_add_frame_flags(self.src, self.input, 0),
            )?;
            check(
                "convert to NV12",
                ffi::av_buffersink_get_frame(self.sink, out),
            )?;
        }
        Ok(())
    }
}

/// Size of a DMA-BUF object; seeking to the end reports it.
fn object_size(fd: &OwnedFd) -> Result<usize, CodecError> {
    // SAFETY: lseek on a valid descriptor; DMA-BUFs support SEEK_END.
    let end = unsafe { libc::lseek(fd.as_raw_fd(), 0, libc::SEEK_END) };
    if end <= 0 {
        return Err(CodecError::Backend(
            "descriptor is not a DMA-BUF (cannot get its size)".into(),
        ));
    }
    // SAFETY: as above; rewinding keeps the descriptor as we found it.
    unsafe { libc::lseek(fd.as_raw_fd(), 0, libc::SEEK_SET) };
    Ok(end as usize)
}

impl Drop for GpuConverter {
    fn drop(&mut self) {
        // SAFETY: each pointer is either null or owned by us; the graph
        // frees its filters.
        unsafe {
            ffi::avfilter_graph_free(&mut self.graph);
            ffi::av_frame_free(&mut self.input);
            for (_, mut surface) in self.imports.drain(..) {
                ffi::av_buffer_unref(&mut surface);
            }
            ffi::av_buffer_unref(&mut self.import_frames);
        }
    }
}

/// Puts a CPU image on the GPU and hands it out as a DMA-BUF, the way KMS
/// capture delivers frames. `pixels` are 4 bytes per pixel, tightly packed,
/// in the memory layout of the DRM `fourcc` (8 or 10 bit RGB). For tests and
/// diagnostics: it exercises the zero-copy import without needing the
/// privileges of KMS capture.
pub fn upload_as_dmabuf(
    render_node: &str,
    width: u32,
    height: u32,
    fourcc: u32,
    pixels: &[u8],
) -> Result<DmaBuf, CodecError> {
    // The bytes are copied as they are, so any format of the same depth
    // works as storage; the returned image carries the real fourcc.
    let storage = import_format(fourcc)?.sw_format;
    let bgrx = pixels;
    if width == 0 || height == 0 || bgrx.len() < width as usize * height as usize * 4 {
        return Err(CodecError::Backend(
            "image smaller than width×height×4".into(),
        ));
    }
    let device = VaapiDevice::open(render_node)?;
    let (w, h) = (width as usize, height as usize);
    // SAFETY: every FFmpeg object below is checked and freed before return.
    unsafe {
        let mut frames = ffi::av_hwframe_ctx_alloc(device.ctx);
        let mut sw = ffi::av_frame_alloc();
        let mut hw = ffi::av_frame_alloc();
        let mut drm = ffi::av_frame_alloc();
        let result = (|| {
            if frames.is_null() || sw.is_null() || hw.is_null() || drm.is_null() {
                return Err(CodecError::Backend("out of memory".into()));
            }
            let fc = (*frames).data as *mut ffi::AVHWFramesContext;
            (*fc).format = ffi::AVPixelFormat::AV_PIX_FMT_VAAPI;
            (*fc).sw_format = storage;
            (*fc).width = width as c_int;
            (*fc).height = height as c_int;
            (*fc).initial_pool_size = 1;
            check("init RGB frame pool", ffi::av_hwframe_ctx_init(frames))?;

            (*sw).format = storage as c_int;
            (*sw).width = width as c_int;
            (*sw).height = height as c_int;
            check("allocate RGB frame", ffi::av_frame_get_buffer(sw, 0))?;
            for row in 0..h {
                let dst = (*sw).data[0].add(row * (*sw).linesize[0] as usize);
                ptr::copy_nonoverlapping(bgrx.as_ptr().add(row * w * 4), dst, w * 4);
            }
            check("get surface", ffi::av_hwframe_get_buffer(frames, hw, 0))?;
            check("upload RGB", ffi::av_hwframe_transfer_data(hw, sw, 0))?;

            export_surface(hw, drm, fourcc)
        })();
        ffi::av_frame_free(&mut drm);
        ffi::av_frame_free(&mut hw);
        ffi::av_frame_free(&mut sw);
        ffi::av_buffer_unref(&mut frames);
        result
    }
}

/// Exports the VAAPI surface in `hw` as a DMA-BUF labelled `fourcc`, using
/// `drm` as scratch. The descriptors are duplicated, so the result outlives
/// the mapping.
///
/// # Safety
/// `hw` holds a VAAPI surface, `drm` is an allocated (empty) frame.
unsafe fn export_surface(
    hw: *const ffi::AVFrame,
    drm: *mut ffi::AVFrame,
    fourcc: u32,
) -> Result<DmaBuf, CodecError> {
    // SAFETY: per the contract; the mapping is undone before returning.
    unsafe {
        ffi::av_frame_unref(drm);
        (*drm).format = ffi::AVPixelFormat::AV_PIX_FMT_DRM_PRIME as c_int;
        check(
            "export surface as DMA-BUF",
            ffi::av_hwframe_map(drm, hw, ffi::AV_HWFRAME_MAP_READ as c_int),
        )?;
        let desc = &*((*drm).data[0] as *const ffi::AVDRMFrameDescriptor);
        // The mapping closes its descriptors when undone; keep copies.
        let objects = desc.objects[..desc.nb_objects as usize]
            .iter()
            .map(|o| {
                BorrowedFd::borrow_raw(o.fd)
                    .try_clone_to_owned()
                    .map(Arc::new)
                    .map_err(|e| CodecError::Backend(format!("dup DMA-BUF: {e}")))
            })
            .collect::<Result<Vec<_>, _>>();
        let mut planes = Vec::new();
        for layer in &desc.layers[..desc.nb_layers as usize] {
            for p in &layer.planes[..layer.nb_planes as usize] {
                planes.push(DmaBufPlane {
                    object: p.object_index as usize,
                    offset: p.offset as u32,
                    pitch: p.pitch as u32,
                });
            }
        }
        let modifier = desc.objects[0].format_modifier;
        let (width, height) = ((*hw).width as u32, (*hw).height as u32);
        ffi::av_frame_unref(drm);
        Ok(DmaBuf {
            width,
            height,
            fourcc,
            modifier,
            objects: objects?,
            planes,
        })
    }
}

/// Picks VAAPI surfaces as decoder output.
unsafe extern "C" fn pick_vaapi(
    _ctx: *mut ffi::AVCodecContext,
    mut fmts: *const ffi::AVPixelFormat,
) -> ffi::AVPixelFormat {
    // SAFETY: FFmpeg passes a list terminated by AV_PIX_FMT_NONE.
    unsafe {
        while *fmts != ffi::AVPixelFormat::AV_PIX_FMT_NONE {
            if *fmts == ffi::AVPixelFormat::AV_PIX_FMT_VAAPI {
                return *fmts;
            }
            fmts = fmts.add(1);
        }
    }
    ffi::AVPixelFormat::AV_PIX_FMT_NONE
}

pub struct VaapiDecoder {
    _device: VaapiDevice,
    ctx: *mut ffi::AVCodecContext,
    /// The last decoded surface.
    frame: *mut ffi::AVFrame,
    /// Receives from the decoder; moved into `frame` on success, because
    /// avcodec_receive_frame clears its target even when it has nothing.
    recv: *mut ffi::AVFrame,
    sw: *mut ffi::AVFrame,
    pkt: *mut ffi::AVPacket,
    decoded: u64,
    /// Scratch frame for exports.
    drm: *mut ffi::AVFrame,
    /// Surfaces exported as DMA-BUF so far, by VA surface id. The decoder
    /// cycles through a fixed pool, so each is exported once.
    exported: std::collections::HashMap<ffi::VASurfaceID, DmaBuf>,
    /// The surface pool (`hw_frames_ctx`) the exports belong to. FFmpeg
    /// makes a new one when the stream's size changes, and the driver may
    /// hand out the same surface ids again. Held by a reference, so a new
    /// pool can never have the old one's address.
    pool: *mut ffi::AVBufferRef,
    /// Names the pool in [`Picture::DmaBuf`] keys (upper 32 bits), unique
    /// across decoders.
    id: u64,
    /// Exporting surfaces failed once: pictures come through the CPU from
    /// then on instead of not at all.
    no_export: bool,
    /// The last downloaded picture (CPU NV12).
    nv12: Vec<u8>,
}

// SAFETY: as for VaapiEncoder.
unsafe impl Send for VaapiDecoder {}

static NEXT_DECODER_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl VaapiDecoder {
    /// An H.264 decoder.
    pub fn new(render_node: &str) -> Result<Self, CodecError> {
        Self::for_codec(render_node, Codec::H264)
    }

    /// A decoder for `codec` (H.264, HEVC or AV1).
    pub fn for_codec(render_node: &str, codec: Codec) -> Result<Self, CodecError> {
        let names = ff::names(codec, ff::Backend::Vaapi, Depth::Eight)?;
        let device = VaapiDevice::open(render_node)?;
        // SAFETY: see VaapiEncoder::new.
        unsafe {
            let codec = ffi::avcodec_find_decoder_by_name(names.decoder.as_ptr());
            if codec.is_null() {
                return Err(CodecError::Backend(format!(
                    "FFmpeg has no {} decoder",
                    names.label
                )));
            }
            let dec = Self {
                ctx: ffi::avcodec_alloc_context3(codec),
                frame: ffi::av_frame_alloc(),
                recv: ffi::av_frame_alloc(),
                sw: ffi::av_frame_alloc(),
                pkt: ffi::av_packet_alloc(),
                decoded: 0,
                drm: ffi::av_frame_alloc(),
                exported: Default::default(),
                pool: ptr::null_mut(),
                no_export: false,
                id: NEXT_DECODER_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                nv12: Vec::new(),
                _device: device,
            };
            if dec.ctx.is_null()
                || dec.frame.is_null()
                || dec.recv.is_null()
                || dec.sw.is_null()
                || dec.pkt.is_null()
                || dec.drm.is_null()
            {
                return Err(CodecError::Backend("out of memory".into()));
            }
            (*dec.ctx).hw_device_ctx = dec._device.new_ref();
            (*dec.ctx).get_format = Some(pick_vaapi);
            (*dec.ctx).flags |= ffi::AV_CODEC_FLAG_LOW_DELAY as c_int;
            // Frame threading would delay output by a frame per thread.
            (*dec.ctx).thread_count = 1;
            check(
                "open the decoder",
                ffi::avcodec_open2(dec.ctx, codec, ptr::null_mut()),
            )?;
            Ok(dec)
        }
    }

    /// Downloads the last decoded frame as tightly packed NV12 (tests and
    /// diagnostics; the client presents the VAAPI surface directly).
    /// Whether the stream says its last frame is BT.709 limited range,
    /// what the encoder writes and the renderer assumes.
    pub fn last_frame_is_bt709_limited(&self) -> bool {
        // SAFETY: frame is a valid (possibly empty) AVFrame.
        unsafe { is_bt709_limited(self.frame) }
    }

    /// Whether the stream says its chroma is sited left.
    pub fn last_frame_has_left_chroma(&self) -> bool {
        // SAFETY: frame is a valid (possibly empty) AVFrame.
        unsafe { (*self.frame).chroma_location == ffi::AVChromaLocation::AVCHROMA_LOC_LEFT }
    }

    pub fn last_frame_nv12(&mut self) -> Result<Vec<u8>, CodecError> {
        let mut out = Vec::new();
        self.download_into(&mut out)?;
        Ok(out)
    }

    /// Downloads the last decoded frame as tightly packed NV12 into `out`.
    fn download_into(&mut self, out: &mut Vec<u8>) -> Result<(), CodecError> {
        // SAFETY: frame holds the last decoded VAAPI surface (or nothing,
        // in which case the transfer fails cleanly).
        unsafe {
            ffi::av_frame_unref(self.sw);
            (*self.sw).format = ff::sw_format(self.frame) as c_int;
            check(
                "download surface",
                ffi::av_hwframe_transfer_data(self.sw, self.frame, 0),
            )?;
            nv12_from_frame(self.sw, out);
            Ok(())
        }
    }
}

impl Decoder for VaapiDecoder {
    fn decode(&mut self, data: &[u8], out: &mut DecodedFrame) -> Result<(), CodecError> {
        if data.is_empty() || data.len() > i32::MAX as usize {
            return Err(CodecError::Corrupt("empty or oversized packet"));
        }
        // SAFETY: pkt is ours; av_new_packet allocates len bytes plus padding.
        unsafe {
            ffi::av_packet_unref(self.pkt);
            check(
                "allocate packet",
                ffi::av_new_packet(self.pkt, data.len() as c_int),
            )?;
            ptr::copy_nonoverlapping(data.as_ptr(), (*self.pkt).data, data.len());
            let r = ffi::avcodec_send_packet(self.ctx, self.pkt);
            if r < 0 {
                return Err(if r == ffi::AVERROR_INVALIDDATA {
                    CodecError::Corrupt("invalid video data")
                } else {
                    ff_err("send packet", r)
                });
            }
            let mut got = false;
            loop {
                let r = ffi::avcodec_receive_frame(self.ctx, self.recv);
                if eagain(r) {
                    break;
                }
                check("receive frame", r)?;
                ffi::av_frame_unref(self.frame);
                ffi::av_frame_move_ref(self.frame, self.recv);
                got = true;
                self.decoded += 1;
                let f = &*self.frame;
                *out = DecodedFrame {
                    width: f.width as u32,
                    height: f.height as u32,
                    seq: self.decoded - 1,
                    keyframe: f.flags & ffi::AV_FRAME_FLAG_KEY as c_int != 0,
                    colour: ff::colour_of(self.frame, ff::sw_format(self.frame)),
                };
            }
            if !got {
                return Err(CodecError::Corrupt("decoder produced no frame"));
            }
            // avcodec_receive_frame returns once decoding is *queued* on the
            // GPU. Wait for it to finish: the presenter needs the picture,
            // and the Decode stage in the latency overlay must be honest.
            let surface = (*self.frame).data[3] as usize as ffi::VASurfaceID;
            let r = vaSyncSurface(self._device.display(), surface);
            if r != 0 {
                return Err(CodecError::Backend(format!("vaSyncSurface failed: {r}")));
            }
        }
        Ok(())
    }

    fn picture(&mut self, prefer: PictureKind) -> Result<Option<Picture<'_>>, CodecError> {
        // SAFETY: frame is a valid AVFrame; data[3] is its surface id when
        // it holds a decoded VAAPI frame.
        let (surface, width, height, frames, colour) = unsafe {
            let f = &*self.frame;
            if f.format != ffi::AVPixelFormat::AV_PIX_FMT_VAAPI as c_int {
                return Ok(None);
            }
            (
                f.data[3] as usize as ffi::VASurfaceID,
                f.width as u32,
                f.height as u32,
                f.hw_frames_ctx,
                ff::colour_of(self.frame, ff::sw_format(self.frame)),
            )
        };
        let fourcc = match colour.depth {
            Depth::Eight => formats::NV12,
            Depth::Ten => formats::P010,
        };
        let prefer = if self.no_export {
            PictureKind::Nv12
        } else {
            prefer
        };
        match prefer {
            PictureKind::Gpu => {
                // SAFETY: frames is the frame's pool reference (or null);
                // pool is ours (or null).
                let same_pool = unsafe {
                    !frames.is_null() && !self.pool.is_null() && (*frames).data == (*self.pool).data
                };
                if !same_pool {
                    // A new pool: the old exports (and their ids) are stale.
                    self.exported.clear();
                    self.id = NEXT_DECODER_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    // SAFETY: unref takes null; ref of a valid reference.
                    unsafe {
                        ffi::av_buffer_unref(&mut self.pool);
                        if !frames.is_null() {
                            self.pool = ffi::av_buffer_ref(frames);
                        }
                    }
                }
                if !self.exported.contains_key(&surface) {
                    // SAFETY: frame holds a VAAPI surface, drm is ours.
                    match unsafe { export_surface(self.frame, self.drm, fourcc) } {
                        Ok(image) => {
                            self.exported.insert(surface, image);
                        }
                        Err(e) => {
                            log::warn!("exporting decoded pictures failed ({e}); using the CPU");
                            self.no_export = true;
                            return self.picture(PictureKind::Nv12);
                        }
                    }
                }
                let image = &self.exported[&surface];
                Ok(Some(Picture::DmaBuf {
                    image,
                    key: self.id << 32 | u64::from(surface),
                    colour,
                }))
            }
            PictureKind::Nv12 => {
                let mut buf = std::mem::take(&mut self.nv12);
                let r = self.download_into(&mut buf);
                self.nv12 = buf;
                r?;
                Ok(Some(Picture::Nv12 {
                    width,
                    height,
                    data: &self.nv12,
                    colour,
                }))
            }
        }
    }
}

impl Drop for VaapiDecoder {
    fn drop(&mut self) {
        // SAFETY: each pointer is either null or owned by us.
        unsafe {
            ffi::avcodec_free_context(&mut self.ctx);
            ffi::av_frame_free(&mut self.frame);
            ffi::av_frame_free(&mut self.recv);
            ffi::av_frame_free(&mut self.sw);
            ffi::av_frame_free(&mut self.drm);
            ffi::av_packet_free(&mut self.pkt);
            ffi::av_buffer_unref(&mut self.pool);
        }
    }
}
