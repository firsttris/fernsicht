---
description: >-
  The video path in Fernsicht: capture, conversion, encoders, codec negotiation, decoders and the Vulkan renderer.
---

# Video path

From the host's framebuffer to the client's window the picture stays in GPU memory. This page follows
it step by step, for each GPU vendor.

## Capture

The host reads the screen over **KMS**: at each vblank it exports the framebuffer the primary plane
shows as a **DMA-BUF**. The compositor is not involved, so this works on any desktop and on the login
screen, without a portal dialog. It needs `CAP_SYS_ADMIN` (the system service runs as root). The
cursor plane goes as its own packets. Details, options and limits: [KMS capture](kms-capture.md).

All eight RGB scanout formats (8 or 10 bit, RGB or BGR, with or without alpha) work on every path.

- **Frame rate:** what the client asks for (by default its own monitor's), at most the host monitor's
  refresh rate.
- **Still screen:** frames keep coming for half a second after the last change, so the picture
  settles, then one a second. The next change is taken at once. The pointer keeps moving.
- **No vblank** (NVIDIA's driver): the host polls every 0.5 ms for the buffer flip, then waits up to
  8 ms for the buffer's write fence.
- **X11 desktops that never flip:** paced by a timer, every frame counts.
- **Test pattern:** a moving bar and pointer replace the screen where there is no display or root
  (CI).

### 10 bit and HDR

A 10-bit desktop is streamed in 10 bit (P010) if the client decodes the codec in 10 bit: HEVC Main 10
or AV1. H.264 and the web viewer always get 8 bit. The overlay names what arrives, e.g.
“HEVC 10 Bit HDR · Vulkan Video”.

An HDR desktop (KWin, gamescope, GNOME with HDR on) is detected from the connector's KMS properties,
checked once a second, and streamed as BT.2020 PQ. The client shows it tone-mapped on an SDR display
(SDR white 203 nits, highlights compressed up to a 1,000-nit peak).

A change of depth or HDR gets a new encoder and a keyframe.

Not supported yet:

- showing HDR on an HDR display, HLG, mastering metadata;
- compositors that move part of the colour pipeline into the display hardware: the captured values
  are then not the final signal.

### Several monitors

The host lists the monitors of every GPU. Switching gives the stream the new monitor's shape (new
encoder, keyframe; [protocol](protocol.md#monitors)). With `--encoder auto` a monitor on another GPU
is encoded on that GPU; if it cannot encode the session's codec, the capture goes back.

## Conversion and encoding

`--encoder auto` takes VAAPI on AMD/Intel and NVENC on NVIDIA. All encoders run for low latency: no
B-frames, keyframes only on request (stream start, loss), CBR with a one-frame buffer, no queueing of
frames.

### AMD / Intel (VAAPI)

```text
DMA-BUF (RGB) ──import──► VA surface ──scale_vaapi──► NV12 (BT.709) ──► h264/hevc/av1_vaapi
```

The video processor converts and scales without a copy. About 2 ms per 1080p frame for import,
conversion and encode (RX 7800 XT). The driver pads small frames with filler data to hold the bitrate;
the host strips it.

### NVIDIA (NVENC)

```text
DMA-BUF (RGB) ──import──► Vulkan image ──compute shader──► NV12 buffer ══CUDA import══► NVENC
```

NVENC takes neither foreign DMA-BUFs nor the RGB formats KMS hands out, so a Vulkan compute shader
converts into memory CUDA imports, without a copy. 2.26 ms per 1080p frame (GTX 1080).

### Any GPU (Vulkan Video)

```text
DMA-BUF (RGB) ──import──► Vulkan image ──compute shader──► NV12 buffer ──copy──► encoder image ──► h264/hevc_vulkan
```

Choose it with `--encoder vulkan`; `auto` does not yet. It needs FFmpeg 7.1 or newer at runtime.

- **H.264 and HEVC only.** A client asking for AV1 gets HEVC (FFmpeg 8.1's Vulkan AV1 encoder writes
  a wrong frame size).
- No intra refresh.
- Per 1080p frame: 1.7 ms H.264, 2.1 ms HEVC on a GTX 1080; 1.7 ms for both on an RX 7800 XT.
- NVIDIA's rate control is looser here: a keyframe at 20 Mbit/s is about 1.6 frames' worth (NVENC: 1).

### No GPU (synthetic)

Frames of realistic size for the bitrate, with a checksum instead of a picture, so transport, FEC and
latency can be measured on any machine.

### Intra refresh

On NVENC the client can ask for intra refresh (`--smooth`, in the app “Nach Verlusten: Flüssig”):
each frame refreshes a band of the picture, all of it every 0.5 s. A lost frame then shows as a smear
for at most half a second, without a keyframe burst.

The default stays keyframes: they restore a sharp picture in one round trip. A bitrate change still
sends a keyframe.

<details>
<summary>GPU clocks and chroma siting</summary>

On AMD/Intel the host keeps the GPU clocked up during sessions, else it encodes slower between
frames.

The conversions put the colour samples "left" (on even columns, between two rows), H.264's and HEVC's
default. The client's renderer reads them the same way, so text keeps its colours at the edges.

</details>

## Codecs

Fernsicht encodes **AV1**, **HEVC** (Main) and **H.264** (High), in hardware only.

| GPU | Encodes (host) | Decodes (client) |
|---|---|---|
| AMD RX 7800 XT (VCN 4) | H.264, HEVC, **AV1** | H.264, HEVC, AV1 |
| NVIDIA GTX 1080 (Pascal) | H.264, HEVC | H.264, HEVC (**no AV1**) |
| NVIDIA from RTX 30, AMD from RX 6000, Intel Arc | – | AV1 |
| NVIDIA from RTX 40, AMD from RX 7000, Intel Arc | AV1 | – |

How a session picks one:

1. The client lists what it decodes in hardware (AV1, HEVC; H.264 always).
2. The host takes the first of AV1, HEVC, H.264 on that list that its encoder opens.
3. A browser lists what it decodes in its WebRTC offer. The viewer leaves AV1 out if it would not be
   decoded in hardware and HEVC is there, and HEVC once it has arrived but shown nothing.

Older clients and hosts without this negotiation use H.264. To fix the choice, use “Videoformat” in
the app's settings or `fernsicht-client --codec`.

At the same bitrate HEVC is clearly sharper than H.264 (GTX 1080, 4 Mbit/s 1080p: 32.4 dB instead of
29.1 dB PSNR, with a third of the bytes) and AV1 another 10–20 % better. Smaller frames also shorten
the network stage (glass-to-glass 4.1 ms HEVC, 5.0 ms H.264).

## Decoding and display

The client decodes in hardware and takes the first that works; `--decoder` picks one:

1. **Vulkan Video**, on any GPU whose driver has it (NVIDIA from Pascal, AMD and Intel with Mesa),
   with FFmpeg 7.1 or newer. It decodes on the window's own Vulkan device.
2. VAAPI on AMD/Intel.
3. NVDEC on NVIDIA.

With several GPUs, Vulkan runs on the one that holds the pictures; `FERNSICHT_VULKAN_DEVICE` (part of
a device name) overrides that.

The Vulkan renderer draws NV12 or P010 as RGB, letterboxed, with the host's pointer and the window's
panels on top. The picture gets there without a CPU copy (where the import or export fails, it goes
through the CPU):

| Decoder | Way into Vulkan | Cost at 1080p |
|---|---|---|
| VAAPI | DMA-BUF import | 0.15 ms to convert and draw |
| NVDEC | GPU copy into memory CUDA exports | 0.3 ms with the copy (GTX 1080) |
| Vulkan Video | drawn where it was decoded | 0.07 ms (GTX 1080) |

The window presents in mailbox mode: no tearing, the newest frame wins. In gaming mode it presents
immediately where the driver can, up to one refresh sooner, and may tear; on Wayland the compositor
must allow it (KWin does for full-screen windows). The log names the mode (“swapchain … Immediate”).

## When the GPU stops responding

A hung or lost GPU (on NVIDIA the kernel log shows an Xid) ends the session with a reason instead of
leaving it without a picture:

| Stuck | Time limit | What happens |
|---|---|---|
| A Vulkan wait | 1 s (decoded frame: 5 s; software rasterizer: 30 s) | Fernsicht gives the GPU up. The client fails with `gpu-lost` (“Die Grafikkarte dieses Computers reagiert nicht mehr”); on the host the session ends |
| A call into the encoder (NVENC and CUDA wait inside the driver) | 5 s | The session ends (the client gets a Bye) and the host exits with code 1; as a service, systemd restarts it after 3 s |

Ending a session waits at most 3 s for its threads.

## Recording

`fernsicht-client --record <file>` writes the received bitstream as it arrives: `ffplay file.h264`,
`file.h265` for HEVC, raw AV1 OBUs with `ffplay -f obu file.obu`.
