---
description: >-
  Latency measurements of Fernsicht, what is already state of the art and what can still get faster.
---

# Performance

What Fernsicht's latency is today and where there is still room. Open tasks are in the
[handover notes](handover.md).

## Where we stand

| Route | Glass-to-glass | Largest contributor |
|---|---|---|
| Loopback (one machine) | ≈ 9.4 ms | – |
| zentrale → bazzite, 1080p, Wi-Fi | 11.5 ms | Network (Wi-Fi) |
| zentrale → bazzite, 1440p, Wi-Fi | 16.3 ms | Encode 10 ms (GPU clocks down) |
| GTX 1080, NVENC → NVDEC, without a screen | ≈ 5 ms | – |

This is already state of the art:

- **Zero-copy image path:** KMS → DMA-BUF → hardware encoder, decoder → Vulkan. No pixel goes through
  the CPU.
- **Encoder tuned for latency:** no B-frames, no lookahead, CBR, keyframes only on request.
- **Network:** own UDP protocol with Reed-Solomon FEC, in the LAN also retransmission of what FEC
  cannot repair, pacing, and bitrate adaptation before packets are lost.
- **Encryption** (Noise/ChaCha20) costs practically no time; Rust has no garbage collector pauses.

Whether we are faster than Sunshine/Moonlight is still open: the
[comparison measurement](latency-baseline.md) is missing.

## What is still possible

| # | Measure | What it gains | Effort | Status |
|---|---|---|---|---|
| 1 | **Comparison measurement with Sunshine/Moonlight** | We know what is worth doing | Small, needs the user at the machine | Open |
| 2 | **Clock the GPU up during sessions** | Encode at 1440p from 10 ms towards 3–4 ms (estimated) | Small | Built, measurement open |
| 3 | **AV1 or HEVC instead of H.264** | 30–50 % less bitrate for the same quality, same latency | Medium | **Done** |
| 4 | **Show immediately** instead of waiting for the refresh | On average ≈ 3 ms at 165 Hz, ≈ 8 ms at 60 Hz, at the cost of tearing | Small to medium | **Done** (gaming mode) |
| 5 | **Slices**: send parts of the image before it is finished (like Parsec) | Several ms per frame | Large | Open |
| 6 | **Intra refresh instead of keyframes** | No data bursts after a loss, less stutter over Wi-Fi | Medium | **Done** with NVENC, as a choice |
| 7 | **Delay-based congestion control** (like WebRTC) | Reacts before packets are lost | Medium | **Done** |
| 8 | **4:4:4 color for the desktop** | Crisp text (today color has half resolution) | Medium | Open, only with NVENC (H.264/HEVC); AMD and Intel do not encode 4:4:4 |
| 9 | **Bitrate adaptation in the web viewer** (TWCC) | The browser gets no more than the network carries | Medium | **Done** (`apps/host-agent/src/web/rate.rs`) |
| 10 | **Show at once in the web viewer** (playout delay 0 to 0, pacing up to 2.5×) | A picture appears a good 30 ms earlier in Chrome | Small | **Done**, see [below](#the-web-viewer-shows-at-once) |
| 11 | **Cable instead of Wi-Fi** | Less latency and variation; not a software matter | – | Recommendation |

## The individual items

### 3 · AV1 / HEVC

Each connection takes the best codec both sides do in hardware: AV1, then HEVC, then H.264
([codecs and which GPU does what](video.md#codecs)). To fix one, use “Videoformat” (video format) in
the app or `fernsicht-client --codec auto|h264|hevc|av1`.

Measured on the GTX 1080 (NVENC → NVDEC, 1080p60):

| | H.264 | HEVC |
|---|---|---|
| 4 Mbit/s: average bytes per frame | 8,273 | 2,681 |
| 4 Mbit/s: PSNR (Y), worst frame | 29.1 dB | 32.4 dB |
| 20 Mbit/s, loopback: glass-to-glass without a screen | 5.0 ms | 4.1 ms |

The numbers for VAAPI, including AV1 against HEVC and H.264, are in the job summary of the AMD runner.

### 4 · Show immediately

The stream window normally presents with "Mailbox": the newest image appears at the monitor's next
refresh. In gaming mode it takes "Immediate" where the driver offers it, which saves that wait but
tears (VRR/FreeSync largely hides it). On Wayland the compositor must allow tearing (KWin: full
screen). Not measured live yet.

### 5 · Slices

The encoder splits the image into stripes; each goes onto the wire when finished, and the client
decodes it while the host still works on the next. This is the largest rework here, but the last big
lever. It needs:

- slice output in the encoder (NVENC handles it well, VAAPI only in a limited way);
- a protocol change (packets per slice instead of per image);
- a decoder that accepts parts.

### 6 · Intra refresh

After a loss the host normally sends a keyframe, a large image that needs a burst of bandwidth. With
intra refresh the image is renewed stripe by stripe over several frames. Turn it on with
"Nach Verlusten: Flüssig" (After losses: Smooth) in the app or `--smooth`.

### 7 · Congestion control

The host lowers the bitrate when frames are lost despite FEC, when its sender cannot keep up, and
before anything is lost: when frames queue on the way or a router marks them CE (ECN). It paces at the
rate the client measures, so a keyframe does not fill the slowest link's queue
([`crates/net/src/rate.rs`](https://github.com/firsttris/fernsicht/blob/main/crates/net/src/rate.rs)).

### The web viewer shows at once

Time from capture to `requestVideoFrameCallback`'s `presentationTime`, counted from the quickest
frame's arrival:

| | Median | 95 % | 99 % | Shown per second |
|---|---|---|---|---|
| `jitterBufferTarget = 0` alone (before) | 36–40 ms | 36–40 ms | 37–40 ms | 60 |
| with the playout delay 0 to 0 | **5.4 ms** | 9.5 ms | 11.3 ms | 60 |

<details>
<summary>Setup, playout delay variants and pacing</summary>

Measured with a real Chromium (headless, software decoding) on the host's machine, 1280×720 at 60 fps,
an AV1 file in place of the encoder, 8 s each, with sound.

A maximum above 0 also switches Chrome to its low-latency renderer, but adds a wait in whole frames:
0 to 10 ms gave 18.6 ms, 0 to 50 ms 16.4 ms.

Pacing, with keyframes far too large on purpose (630 kB at a session bitrate of 9 Mbit/s):

| Time for a picture to arrive | at 1.1× the bitrate | at 2.5× |
|---|---|---|
| Slowest 5 % | 108–144 ms | 74–78 ms |
| Slowest 1 % | 181–231 ms | 100 ms |

The rate goes up only after str0m's probes: starting high kept the bitrate from coming down on a
3 Mbit/s path (`a_narrow_path_lowers_the_browsers_bitrate` in `tests/e2e/tests/web.rs`).

</details>

## What cannot be made faster

- **The monitor:** an image is visible only once the monitor draws it: up to 6 ms at 165 Hz, up to
  16.7 ms at 60 Hz (item 4 wins back part of this).
- **Radio:** Wi-Fi has latency and variation that no software can fully compensate.
- **Encoding:** an image must be at least partly encoded before sending starts (item 5 shortens this).

## Recommended order

1. **Comparison measurement** (1): know where we stand.
2. **Measure GPU up-clocking** (2): it is built, it only needs measuring.
3. **Slices** (5): the last milliseconds.

## How to measure

- **Overlay:** the app and the browser show glass-to-glass and the stages ("Capture", "Encode",
  "Network", "Decode", "Display") every second.
- **Compare** before and after at the same resolution, frame rate and network.
- **Without a screen:** `fernsicht-client <host> --headless --duration 10` prints the same values.
