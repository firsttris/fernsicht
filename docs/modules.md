---
description: >-
  Every Rust crate, app and web package of Fernsicht and how they fit together.
---

# Modules

Where each part of Fernsicht lives: a Cargo workspace for Rust, a Bun workspace for the web side.

```text
crates/   core · proto · net · capture · gpu · codec · render · shader
          input · clipboard · files · audio · secure
apps/     host-agent · client · desktop
web/      ui · client-ui · viewer · e2e
tests/    e2e (host and client through an impaired network)
fuzz/     cargo-fuzz targets
dev/      Distrobox containers for Bazzite, GPU runner setup
packaging/ AppImage, the host's archive and packages, install scripts, systemd unit
```

## How they depend on each other

Edges to `core` and `proto`, which nearly everything uses, are left out.

```mermaid
flowchart BT
    gpu["gpu"] --> capture["capture"]
    codec["codec"] --> capture & gpu
    render["render"] --> codec & gpu
    shader["shader<br/>(build scripts)"]
    gpu & render -.-> shader
    host["apps/host-agent"] --> net & capture & codec & input & clipboard & files & audio & secure
    client["apps/client"] --> net & render & gpu & input & clipboard & files & audio & secure
    desktop["apps/desktop"] --> client & host & secure
```

## Crates

| Crate | What it does |
|---|---|
| `core` | The capacity-1 slot (latest frame wins, buffer recycling), monotonic clock, latency statistics, hot threads and precise sleeps, system info for discovery |
| `proto` | The UDP packet format v1; the parser never panics or allocates ([protocol](protocol.md)) |
| `net` | UDP sockets, Reed-Solomon FEC sized from the measured loss, reassembly, pacer, resends, clock sync, bitrate adaptation, loss simulation |
| `capture` | The `FrameSource` trait, the test pattern, DMA-BUF description, KMS capture at vblank with cursor plane and monitor switching (feature `kms`, pure Rust) |
| `gpu` | Vulkan device and DMA-BUF import without a copy; RGB → NV12 by compute shader, for NVENC (through CUDA) and Vulkan Video |
| `codec` | The `Encoder`/`Decoder` traits, the synthetic codec, hardware H.264, HEVC and AV1 over VAAPI, NVENC/NVDEC and Vulkan Video through FFmpeg, capability queries ([video path](video.md)) |
| `render` | The `Presenter` trait, overlay formatting, the Vulkan renderer and, with feature `window`, the window presenter and the images of its toolbar, latency panel and notices |
| `shader` | WGSL to SPIR-V for the build scripts of `gpu` and `render` |
| `input` | Input events, duplicate filter, `uinput` devices on the host (mouse, keyboard, Xbox 360 pads with rumble), DualSense pads through `uhid`, the client's gamepads (SDL3, else evdev) |
| `clipboard` | Wayland (data control) and Windows clipboard: text and pictures, text sent in acknowledged chunks |
| `files` | Files between client and host: pacing by queue delay, resends, names and places, the worker threads |
| `audio` | Capture, virtual microphone and playback (PipeWire, PulseAudio, WASAPI), Opus (48 kHz stereo, 5 ms frames), jitter buffer, test tone; libopus and libpulse are loaded at runtime |
| `secure` | Device keys (X25519), paired devices, pairing with SPAKE2, Noise IK sessions, replay window, remembered browsers ([security](security.md)) |

## Apps

| App | What it does |
|---|---|
| `apps/host-agent` | `fernsicht-host-agent`: control loop (`lib.rs`, `dispatch.rs`, `requests.rs`), a session and its threads (`start.rs`, `capture.rs`, `encode.rs`, `send.rs`, `audio.rs`; `link.rs`: our UDP or WebRTC), keys and pairing (`security.rs`), control socket (`control.rs`), web viewer (`web/`, `http.rs`, `tls.rs`), Tailscale (`tailscale.rs`), monitor arrangement for input (`layout.rs`, `layout/`), GPU clocks (`power.rs`), no sleep while watched (`awake.rs`) |
| `apps/client` | `fernsicht-client`: network thread (`network.rs`), decode and present (`present.rs`), sound (`audio.rs`), hosts and pairing (`hosts.rs`), discovery (`discover.rs`), which address answers (`reach.rs`), reconnecting (`reconnect.rs`), Wake-on-LAN (`wake.rs`), pointer (`cursor.rs`), window, keys and system shortcuts (`window.rs`, `shortcuts.rs`), screen kept on (`awake.rs`) |
| `apps/desktop` | The Tauri app around `client-ui`: devices, pairing, sessions through the client (`backend.rs`), sharing this computer from the AppImage (`share.rs`). Its own Cargo workspace (it needs WebKitGTK) |

## On Windows

The app and the client also build for Windows (x86-64, Windows 10 and later); the host stays Linux.
What differs is chosen at compile time, behind the same functions:

| | Linux | Windows |
|---|---|---|
| UDP (`net/src/socket/`) | GSO, GRO, ECN, DSCP | `WSARecvMsg` with receive offload (URO) and ECN; no DSCP, which Windows leaves to its policies |
| Threads (`core/src/thread.rs`) | `SCHED_FIFO` or nice, timer slack | thread priorities, a timer of 1 ms |
| Sound (`audio/src/`) | PipeWire, PulseAudio | WASAPI, shared mode (`wasapi.rs`) |
| Clipboard (`clipboard/src/`) | Wayland's data control | the clipboard's messages, text and pictures (`windows.rs`, `dib.rs`) |
| Files (`files/src/system/`) | the desktop user's downloads | the known folder, names Windows takes |
| Gamepads (`input/src/`) | SDL3, else evdev | SDL3 |
| Window (`apps/client/src/`) | Wayland, X11: shortcuts, no sleep, drag and drop | a keyboard hook (`shortcuts/windows.rs`), `windows/`; keys by place (`keycode.rs`) |
| The app's host (`apps/desktop/src/own_host/`) | the control socket, the service (`share.rs`) | none: the app only connects |
| Wake-on-LAN (`apps/client/src/wake.rs`) | the address from `/proc/net/arp` | `SendARP` |
| Decoding (`codec`) | Vulkan Video, VAAPI, NVDEC | Vulkan Video |

GPU memory has a handle instead of a file descriptor on Windows (`capture/src/handle.rs`); the Vulkan
decoder and the window share one device.

## Web

| Package | What it does |
|---|---|
| `web/ui` | Shared components: session view with toolbar and menus, latency overlay, primitives, demo data |
| `web/client-ui` | The app's interface (React 19, TanStack Router and Query, Tailwind, shadcn-style components); demo data in a browser, the real backend in the app |
| `web/viewer` | The web viewer: connect page, WebRTC session, pointer, mouse, keyboard, gamepads, touch gestures (`lib/touch.ts`), on-screen keyboard (`lib/textkeys.ts`), fullscreen with Keyboard Lock |
| `web/e2e` | Playwright tests (desktop, phone, phone in landscape, accessibility with axe) and the screenshot script |

## Build features

| Feature | Crates | |
|---|---|---|
| `vaapi` | codec, host-agent, client, render (GPU tests), e2e | hardware video on AMD/Intel; needs FFmpeg and libva headers |
| `nvidia` | codec, host-agent, client, render (GPU tests), e2e | NVENC/NVDEC; CUDA is loaded at runtime, builds without the driver |
| `vulkan` | codec, host-agent, client, e2e | Vulkan Video; FFmpeg 7.1 or newer at runtime |
| `vulkan` | render | the renderer without a window |
| `vulkan-video` | render | GPU tests fed by the Vulkan decoder |
| `kms` | capture, host-agent | screen capture over KMS |
| `window` | render, client | the Vulkan window (winit) |
| `uinput`, `gamepad` | input | virtual devices on the host, the client's gamepads |
| `ts` | render, host-agent, client | TypeScript types (ts-rs) |

Without features the whole pipeline runs with the test pattern and the synthetic codec, so CI and
machines without a GPU test transport, FEC, pacing and latency for real.
