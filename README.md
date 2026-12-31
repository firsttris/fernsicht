<div align="center">

<h1>Your Linux desktop, anywhere in the house, in about 10 ms.</h1>

<img src="docs/screenshot-session.png" alt="A Fernsicht session: the remote desktop with the toolbar on top and the latency overlay showing glass-to-glass 14 ms, split into capture, encode, network, decode and display" width="900">

**Low-latency remote desktop and game streaming for Linux, self-hosted and written in Rust: for anyone who wants their desktop or games on another computer, a phone or in a browser.**

The latency of Sunshine/Moonlight or Parsec, the comfort of TeamViewer: pair once with a PIN, then click and play.
AMD, Intel and NVIDIA, Wayland and X11, AV1, HEVC and H.264 in hardware, end-to-end encrypted, no account, no cloud.

[![CI](https://github.com/firsttris/fernsicht/actions/workflows/ci.yml/badge.svg)](https://github.com/firsttris/fernsicht/actions/workflows/ci.yml)
[![GPU](https://github.com/firsttris/fernsicht/actions/workflows/gpu.yml/badge.svg)](https://github.com/firsttris/fernsicht/actions/workflows/gpu.yml)
[![Release](https://img.shields.io/github/v/release/firsttris/fernsicht?logo=github&label=release)](https://github.com/firsttris/fernsicht/releases/latest)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue)](LICENSE)
[![Docs](https://img.shields.io/badge/docs-firsttris.github.io%2Ffernsicht-4f46e5?logo=astro&logoColor=white)](https://firsttris.github.io/fernsicht/)
[![Platform](https://img.shields.io/badge/platform-Linux%20x86__64-lightgrey?logo=linux&logoColor=white)](https://github.com/firsttris/fernsicht/releases/latest)

[Why?](#why-fernsicht) •
[Features](#features) •
[Quick start](#quick-start) •
[FAQ](#faq) •
[Documentation](https://firsttris.github.io/fernsicht/) •
[Development](#development)

🖼️ **[Tour in pictures](https://firsttris.github.io/fernsicht/)**: devices, settings, the web viewer and a phone session, without installing anything

🤖 **Let an agent set it up**: give Claude Code or another coding agent this repository and SSH access to your computer, see [Quick start](#quick-start)

<sub>Deutsch: Fernsicht streamt den Linux-Desktop oder Spiele mit rund 10 ms Latenz im LAN auf einen anderen Rechner, ein Handy oder in den Browser, selbst gehostet und Ende-zu-Ende-verschlüsselt. Die Oberfläche gibt es auf Deutsch und Englisch, die [Dokumentation](https://firsttris.github.io/fernsicht/) auf Englisch.</sub>

</div>

> [!WARNING]
> **Young and made for the LAN.** The core works and is tested on real hardware every night, but some parts have
> not been used by many people yet, see the [status](https://firsttris.github.io/fernsicht/status.html). Don't open
> port 47800 to the internet: over `http://` the web viewer's page and PIN travel in clear. Over the internet use a VPN,
> see [Remote access](https://firsttris.github.io/fernsicht/remote-access.html).

## Why Fernsicht?

**Fast like a game streamer, easy like a remote desktop tool, made for Linux.**

Game streamers are fast but made for games, remote desktop tools are comfortable but slower, and many of them
need an account or a cloud service. Fernsicht takes the screen straight from the GPU on Linux, keeps it on the
GPU up to the window on the other side, and asks for nothing but a PIN once.

**For whom?** Anyone with a Linux desktop or gaming PC (AMD, Intel or NVIDIA with a hardware video encoder) who wants
to use it from another Linux computer, a laptop on the sofa, a tablet or a phone in the same network, or through a
VPN from outside. Developed on Bazzite; KDE, GNOME, Hyprland, Sway, gamescope and X11 work the same way.

- **Fast like a game streamer**: about 10 ms glass-to-glass in the LAN at 1080p60 (without the monitor); the screen
  goes from the GPU to the encoder and from the decoder to the window without a copy through the CPU
- **Easy like a remote desktop tool**: one app on both computers finds the other one in the network, you pair once
  with a 6-digit PIN, then a click starts the session; or open the host's address in any browser, phones included
- **Made for Linux**: the host captures the screen over KMS, so it works on any compositor, gamescope (Steam's
  gaming mode) and even the login screen, without a portal dialog, see [Does it work on Wayland?](#faq)
- **Self-hosted and private**: no account, no cloud service; devices pair directly and every session is end-to-end
  encrypted (Noise IK, as in WireGuard)

## Features

Briefly per area; the details are on the linked page of the [documentation](https://firsttris.github.io/fernsicht/).

| Area | What Fernsicht does |
|---|---|
| 🖥️ [Remote desktop](https://firsttris.github.io/fernsicht/app.html#a-session) | Mouse and keyboard reliably over UDP, every event exactly once; the pointer drawn by the client so it never lags; several monitors with switching in the session; system keys (Meta, Alt+Tab, Ctrl+Alt+Del) in fullscreen or from a menu; a shared clipboard (text and pictures, on KDE, Sway, Hyprland, COSMIC); files and folders by drag and drop, both ways; your microphone for calls on the host; all three also in the browser; a lost connection comes back by itself |
| 🎮 [Game streaming](https://firsttris.github.io/fernsicht/app.html#gamepads) | Gaming mode with a captured pointer (relative mouse), up to four controllers that appear on the host as Xbox 360 pads Steam knows (any layout through SDL3, rumble back to the controller), PlayStation pads as DualSense pads with gyro and touchpad, 60 to 144 fps |
| ⚡ [Low latency](https://firsttris.github.io/fernsicht/video.html) | KMS capture at vblank, zero-copy into VAAPI, NVENC or Vulkan Video, low-latency encoder settings, Reed-Solomon FEC (retransmits only in the LAN, for what FEC cannot repair), UDP paced at the rate the path delivers, a per-stage [latency overlay](https://firsttris.github.io/fernsicht/app.html#latency-overlay) |
| 🎞️ [AV1, HEVC, H.264](https://firsttris.github.io/fernsicht/video.html#codecs) | Each session takes the best codec both sides do in hardware, switchable in the settings; 10-bit desktops stream in 10 bit (HEVC Main 10, AV1) without banding; HDR desktops are recognised and tone-mapped for the client's display |
| 🔊 [Sound](https://firsttris.github.io/fernsicht/protocol.html) | What the host plays, Opus with 5 ms frames, a 15 ms jitter buffer that hides loss |
| 🔐 [Pairing and encryption](https://firsttris.github.io/fernsicht/security.html) | Pair once with a PIN (SPAKE2, no offline guessing), Noise IK per session, ChaCha20-Poly1305 for every packet, only paired devices get in; each can be limited to watching |
| 🌐 [Web viewer](https://firsttris.github.io/fernsicht/web-viewer.html) | The host serves it itself: any browser in the LAN, opened with a QR code, PIN once (it can be remembered), over HTTP or HTTPS (with Tailscale without a warning), WebRTC with AV1, HEVC or H.264; on phones as a home screen app, with gestures, touchpad mode, pinch zoom and the on-screen keyboard |
| 📶 [Bad networks](https://firsttris.github.io/fernsicht/protocol.html) | Forward error correction sized from the measured loss, bitrate adaptation before packets are lost (queue delay, ECN marks); 1 % loss costs no frame |
| 🧰 [Host as a service](https://firsttris.github.io/fernsicht/installation.html) | systemd unit, encoder picked for the GPU, GPU clocks raised during sessions, pairing and status from the app or the command line |

Also: device discovery in the LAN without a firewall change, Wake-on-LAN for paired hosts, paired hosts found again through a VPN,
[settings](https://firsttris.github.io/fernsicht/app.html#settings) for resolution, frame rate, bitrate, codec and
what happens after losses, a [command line](https://firsttris.github.io/fernsicht/command-line.html) for host and
client, a headless client that records the stream to a file, [packages](https://firsttris.github.io/fernsicht/installation.html#as-a-deb-or-rpm)
for Debian, Ubuntu and Fedora, and a one-line [install on a server](https://firsttris.github.io/fernsicht/installation.html#on-a-server-over-ssh).

### Measured end to end

On the two test machines, without the monitor's own delay
(details and what can still get faster: [performance](https://firsttris.github.io/fernsicht/performance.html)):

| Path | Glass-to-glass |
|---|---|
| Loopback, AMD RX 7800 XT, H.264 1080p60 | ≈ 9.4 ms |
| GTX 1080, NVENC → NVDEC, HEVC 1080p60 | ≈ 4.1 ms |
| AMD host → NVIDIA client over Wi-Fi, 1080p | 11.5 ms |
| AMD host → NVIDIA client over Wi-Fi, 1440p | 16.3 ms |

At the same bitrate HEVC gives a clearly sharper picture than H.264 (GTX 1080, 4 Mbit/s 1080p: 32.4 dB instead of
29.1 dB PSNR with a third of the bytes). Every step of the path is shown live in the overlay.

## Screenshots

<table>
  <tr>
    <td width="50%"><a href="docs/screenshot-devices.png?raw=true"><img src="docs/screenshot-devices.png" alt="Fernsicht app: devices in the network with their OS, GPU and codec, online status, and Desktop and Gaming buttons"></a><br><sub><b>Devices</b>: found in the LAN, paired with a PIN</sub></td>
    <td width="50%"><a href="docs/screenshot-settings.png?raw=true"><img src="docs/screenshot-settings.png" alt="Settings: resolution, frame rate, bitrate and video format (automatic, AV1, HEVC, H.264)"></a><br><sub><b>Settings</b>: resolution, fps, bitrate, codec</sub></td>
  </tr>
  <tr>
    <td><a href="docs/screenshot-connect.png?raw=true"><img src="docs/screenshot-connect.png" alt="Connect dialog: a device ID typed in"></a><br><sub><b>Connect</b>: by name, address or ID</sub></td>
    <td><a href="docs/screenshot-viewer-connect.png?raw=true"><img src="docs/screenshot-viewer-connect.png" alt="Web viewer in a browser: connecting with the pairing PIN"></a><br><sub><b>Web viewer</b>: no install, PIN once</sub></td>
  </tr>
  <tr>
    <td><a href="docs/screenshot-viewer-phone-landscape.png?raw=true"><img src="docs/screenshot-viewer-phone-landscape.png" alt="Web viewer on a phone in landscape: the remote desktop with the toolbar and the latency overlay"></a><br><sub><b>On a phone</b>: gestures, zoom, on-screen keyboard</sub></td>
    <td><a href="docs/screenshot-viewer-phone.png?raw=true"><img src="docs/screenshot-viewer-phone.png" alt="Web viewer on a phone in portrait with the latency overlay: codec AV1, 121 fps, 40 Mbit/s"></a><br><sub><b>Portrait</b>: the toolbar wraps, the picture fits</sub></td>
  </tr>
</table>

## Fernsicht and the alternatives

Fernsicht is made for Linux hosts in your own network; it keeps the speed of a game streamer and adds finding,
pairing and a browser client.

| | Fernsicht | Sunshine + Moonlight | Parsec | RustDesk |
|---|---|---|---|---|
| Linux host | ✅ KMS, also login screen and gamescope | ✅ | ❌ | ✅ |
| Latency focus | ✅ zero-copy, FEC, per-stage overlay | ✅ | ✅ | ➖ |
| Remote desktop comfort (find, pair, click) | ✅ | ➖ pairing per client, made for games | ✅ | ✅ |
| Browser client | ✅ built into the host | ❌ | ❌ | ➖ web client |
| Account or cloud | none | none | required | optional relay server |
| Over the internet | via VPN for now ([how](https://firsttris.github.io/fernsicht/remote-access.html)) | port forwarding | ✅ | ✅ |
| Windows/macOS | ➖ connect from Windows with the app, from macOS in a browser | ✅ | ✅ | ✅ |

A latency comparison with Sunshine/Moonlight on the same machines is planned
([method](https://firsttris.github.io/fernsicht/latency-baseline.html)).

## Quick start

Fernsicht has two parts: the **host** on the computer you want to control, a system service on port 47800, and the
**app** or any browser on the computer you connect from. Both come in one AppImage for x86_64 Linux; the host alone
runs on any distribution with systemd and glibc 2.39 or newer.

| | | Notes |
|---|---|---|
| ✅ | AMD (RADV, VAAPI) | host and client, AV1/HEVC/H.264 with an RX 6000/7000 and newer |
| ✅ | NVIDIA (proprietary driver) | host (NVENC, screen via Vulkan → CUDA) and client (NVDEC); GTX 10xx and newer |
| ✅ | Intel (iHD, VAAPI) | the same path as AMD; not tested on real hardware yet |
| ✅ | Bazzite, Fedora, other distributions with systemd | developed and tested on Bazzite 44 (KDE Wayland) |
| 🌐 | Any browser | the web viewer: Chrome, Edge, Firefox, Safari, phones and tablets |
| ⏳ | Windows 10/11 | to connect from, with an installer; new and not yet tested on real hardware. The host is Linux |
| 🌐 | macOS | to connect from, in a browser |

Pick the way that suits your computers:

- **AppImage:** download `Fernsicht-<version>-x86_64.AppImage` from the
  [latest release](https://github.com/firsttris/fernsicht/releases/latest), `chmod +x` it and start it on **both**
  computers. On the one to control, click “Diesen Rechner freigeben” (share this computer) under “Dieser Rechner”;
  on the other, pair with the PIN and click **Desktop** or **Gaming**. The interface speaks German and English.
  Details: [With the AppImage](https://firsttris.github.io/fernsicht/installation.html#with-the-appimage-recommended).
- **From Windows:** `Fernsicht-<version>-x64-setup.exe` from the release after v0.1.10, on the computer you connect
  from ([On Windows](https://firsttris.github.io/fernsicht/installation.html#on-windows)).
- **On a server, over SSH:** the host alone, in one command, then `sudo fernsicht-host-agent pair` and
  `http://<server>:47800` in a browser:
  `curl -fsSL https://github.com/firsttris/fernsicht/releases/latest/download/install.sh | sudo sh`
  ([On a server](https://firsttris.github.io/fernsicht/installation.html#on-a-server-over-ssh)).
- **As a .deb or .rpm:** the host as a package for `apt` or `dnf`, see
  [As a .deb or .rpm](https://firsttris.github.io/fernsicht/installation.html#as-a-deb-or-rpm).
- **From source:** `packaging/build.sh` in the dev container, then the app and the host service, see
  [From source](https://firsttris.github.io/fernsicht/installation.html#from-source).
- **From an agent:** Give Claude Code or another coding agent this repository and SSH access to the computer you
  want to control and say: "Set up the Fernsicht host on this computer, following the
  [installation guide](https://firsttris.github.io/fernsicht/installation.html)."

Then connect from the app, or open **http://&lt;host&gt;:47800** in a browser and enter the PIN. Over the internet,
put both devices in Tailscale, and they find each other by themselves ([Remote access](https://firsttris.github.io/fernsicht/remote-access.html));
logs, stopping and uninstalling are under [Log, stop, uninstall](https://firsttris.github.io/fernsicht/installation.html#log-stop-uninstall).

> [!IMPORTANT]
> The host streams what the graphics card shows: a monitor (or an HDMI or DisplayPort dummy plug) must be on, and
> the card needs a hardware video encoder (`vainfo | grep EncSlice`; the AMD RX 6500 XT and 6400, for example,
> have none). See [On a server](https://firsttris.github.io/fernsicht/installation.html#on-a-server-over-ssh).

## FAQ

<details>
<summary><b>What does Fernsicht cost?</b></summary>

The software is free (AGPL-3.0), with no account and no subscription. A commercial license without the AGPL's
obligations is available via [teufel-it.de](https://teufel-it.de).
</details>

<details>
<summary><b>Does it work on Wayland?</b></summary>

Yes. The host does not depend on the compositor: it reads the screen over KMS (kernel mode setting), the same way
on KDE Plasma, GNOME, Hyprland, Sway, gamescope and X11. That needs root (`CAP_SYS_ADMIN`), which the system service
has. The client window runs on Wayland and X11.
</details>

<details>
<summary><b>Does it work with NVIDIA?</b></summary>

Yes, with the proprietary driver: NVENC on the host (the screen goes from KMS through Vulkan into CUDA, without a
CPU copy) and NVDEC in the client (its pictures go from CUDA to Vulkan on the GPU). Tested on a GTX 1080.
</details>

<details>
<summary><b>Can I use it over the internet?</b></summary>

Today through a VPN. With Tailscale on both computers there is nothing to set up: paired devices learn the host's
address there by themselves and use it when you are away. WireGuard and Cloudflare WARP work, too. Built-in NAT
traversal is on the [roadmap](https://firsttris.github.io/fernsicht/next-steps.html). See
[remote access](https://firsttris.github.io/fernsicht/remote-access.html).
</details>

<details>
<summary><b>Is it a Sunshine or Moonlight replacement for gaming?</b></summary>

For Linux to Linux and browsers, yes in intent: gaming mode, controllers, 120 Hz and more, AV1/HEVC. It does not
speak the Moonlight protocol, so Moonlight clients cannot connect.
</details>

<details>
<summary><b>Is it secure?</b></summary>

Only paired devices can connect. Pairing uses a 6-digit PIN with SPAKE2 (a recorded pairing cannot be used to guess
the PIN), each session starts with a Noise IK handshake, and every packet is encrypted and authenticated. The web
viewer is meant for the LAN: over `http://` its page and PIN travel in clear (`https://` works on the same port). See
[security](https://firsttris.github.io/fernsicht/security.html).
</details>

<details>
<summary><b>Which codec does it use?</b></summary>

The best both sides support in hardware: AV1, then HEVC, then H.264. A GTX 1080 decodes no AV1, so it gets HEVC; a
browser offering AV1 gets AV1 from an AMD RX 6000/7000. You can also pick one in the settings.
</details>

## Documentation

Everything in detail, with search: **https://firsttris.github.io/fernsicht/**. To get going
[Installation](https://firsttris.github.io/fernsicht/installation.html) and [The app](https://firsttris.github.io/fernsicht/app.html),
for browsers and phones the [Web viewer](https://firsttris.github.io/fernsicht/web-viewer.html), for the inside
[Architecture](https://firsttris.github.io/fernsicht/architecture.html), [Video path](https://firsttris.github.io/fernsicht/video.html),
[Protocol](https://firsttris.github.io/fernsicht/protocol.html) and [Security](https://firsttris.github.io/fernsicht/security.html),
for the state [Status](https://firsttris.github.io/fernsicht/status.html) and [Next steps](https://firsttris.github.io/fernsicht/next-steps.html).

## Development

[![Rust](https://img.shields.io/badge/Rust-dea584?logo=rust&logoColor=black)](https://www.rust-lang.org/)
[![Vulkan](https://img.shields.io/badge/Vulkan-zero--copy-a41e22?logo=vulkan&logoColor=white)](https://firsttris.github.io/fernsicht/video.html)
[![FFmpeg](https://img.shields.io/badge/FFmpeg-VAAPI%20%7C%20NVENC-007808?logo=ffmpeg&logoColor=white)](https://ffmpeg.org)
[![Tauri](https://img.shields.io/badge/Tauri-24c8db?logo=tauri&logoColor=white)](https://tauri.app)
[![TypeScript](https://img.shields.io/badge/TypeScript-3178c6?logo=typescript&logoColor=white)](https://www.typescriptlang.org)
[![React](https://img.shields.io/badge/React-149eca?logo=react&logoColor=white)](https://react.dev)
[![Bun](https://img.shields.io/badge/Bun-000000?logo=bun&logoColor=white)](https://bun.sh)

Requires stable Rust and Bun in the version of `packageManager` in `package.json`; for hardware video FFmpeg and
libva headers, for the app WebKitGTK. On Bazzite, `dev/setup.sh` builds the development container with all of it.

```sh
cargo build --release                       # host and client (test pattern, synthetic codec)
cargo test --workspace                      # unit, property, integration, end-to-end
bun install && bun run test && bun run test:e2e  # app UI and web viewer
```

Build features, the test layers, the GPU runners and the release flow are in
[Development](https://firsttris.github.io/fernsicht/development.html), every part in
[Modules](https://firsttris.github.io/fernsicht/modules.html).

| Folder | Content |
|---|---|
| `crates/` | The pipeline: `core`, `proto` (packet format), `net` (FEC, pacing, clock sync), `capture` (KMS), `gpu`, `codec` (VAAPI, NVENC/NVDEC), `render` (Vulkan), `input`, `clipboard`, `files`, `audio`, `secure` (pairing, Noise) |
| `apps/host-agent` | `fernsicht-host-agent`: the host service, sessions, the web viewer and WebRTC |
| `apps/client` | `fernsicht-client`: network, decoding, the Vulkan window, discovery and pairing |
| `apps/desktop` | The Tauri app around `web/client-ui`: devices, pairing, sessions, sharing this computer |
| `web/` | `client-ui` (the app's interface), `viewer` (the web viewer), `ui` (shared components), `e2e` (Playwright) |
| `tests/`, `fuzz/` | Host and client through an impaired network, cargo-fuzz targets |
| `packaging/` | AppImage, the host's archive, .deb and .rpm, install scripts, systemd unit |
| `docs/`, `website/` | The documentation and its website (Astro Starlight) |

## Contributing

Issues and pull requests are welcome. A good bug report names the distribution, desktop, GPU and driver, and the
codec from the latency overlay. Please run `scripts/check.sh` (`--quick` leaves out the end-to-end and browser
tests) before opening a pull request; what it runs and the rules for code are under
[Development](https://firsttris.github.io/fernsicht/development.html#checks).

---

<div align="center">

⭐ **Like Fernsicht?** A [star on GitHub](https://github.com/firsttris/fernsicht) helps others find it.

[Report a bug](https://github.com/firsttris/fernsicht/issues/new) &nbsp;·&nbsp; [Request a feature](https://github.com/firsttris/fernsicht/issues/new) &nbsp;·&nbsp; [Documentation](https://firsttris.github.io/fernsicht/) &nbsp;·&nbsp; [Latest release](https://github.com/firsttris/fernsicht/releases/latest)

<sub>License: <a href="LICENSE">AGPL-3.0</a> · © Tristan Teufel and contributors<br>
Changed versions you pass on or run for others must offer their source code under the AGPL; a commercial license without these obligations is available via <a href="https://teufel-it.de">teufel-it.de</a>.<br>
Fernsicht is not affiliated with Valve, NVIDIA, AMD, Intel, Parsec, Moonlight, Sunshine, RustDesk or TeamViewer.</sub>

</div>
