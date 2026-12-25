---
title: Low-latency remote desktop and game streaming for Linux
description: >-
  Fernsicht streams a Linux desktop or game to another computer or any browser in about 10 ms:
  KMS capture, hardware encoding with VAAPI and NVENC (AV1, HEVC, H.264), pair once with a PIN.
  Self-hosted, end-to-end encrypted, written in Rust.
hide:
  - navigation
  - toc
---

<!-- The page to pass on: what Fernsicht does, in pictures. Installing and the details are on the
     linked pages; the pictures come from the demo data with bun run screenshots (development.md).
     The app has one dark look, so each picture serves both color schemes of this page. -->

<div class="showcase-hero" markdown>

<p class="showcase-kicker">Remote desktop and game streaming, self-hosted</p>

# Your Linux desktop, anywhere in the house, in about 10 ms.

<p class="showcase-claim">The latency of Sunshine/Moonlight or Parsec, the comfort of TeamViewer: pair
once with a PIN, then click and play. AMD, Intel and NVIDIA, Wayland and X11, AV1, HEVC and H.264 in
hardware.</p>

[Get started](installation.md){ .md-button .md-button--primary } [Source on GitHub](https://github.com/firsttris/fernsicht){ .md-button }

<p class="showcase-hinweis" markdown>No account, no cloud, open source. [All pages at a glance](overview.md)</p>

</div>

<div class="showcase-shot showcase-shot--hero" markdown>
![A Fernsicht session: the remote desktop with the toolbar on top and the latency overlay showing glass-to-glass 14 ms, split into capture, encode, network, decode and display](screenshot-session.png){ width="2160" height="1350" }
</div>

<div class="showcase-feature" markdown>
<div markdown>
<span class="showcase-kicker">Devices</span>

## Find it, pair it, click

The app lists the computers in your network with their system, GPU and best codec. Pair once with
a 6-digit PIN, then **Desktop** or **Gaming** starts the session. On the computer you want to
control, one click shares it as a system service.

[The app](app.md)
</div>
<div class="showcase-shot" markdown>
![Fernsicht app: devices in the network with their OS, GPU and codec, online status, and Desktop and Gaming buttons](screenshot-devices.png){ width="2160" height="1350" loading="lazy" }
</div>
</div>

<div class="showcase-feature showcase-feature--flip" markdown>
<div markdown>
<span class="showcase-kicker">Settings</span>

## The best codec both sides can do

Each session takes AV1, then HEVC, then H.264, whatever both computers do in hardware. Resolution,
30 to 144 fps and a bitrate ceiling the host lowers by itself when the network cannot keep up.

[Settings](app.md#settings)
</div>
<div class="showcase-shot" markdown>
![Fernsicht settings: resolution, frame rate, bitrate and video format (automatic, AV1, HEVC, H.264)](screenshot-settings.png){ width="2160" height="1350" loading="lazy" }
</div>
</div>

<div class="showcase-feature" markdown>
<div markdown>
<span class="showcase-kicker">Web viewer</span>

## Any browser, nothing to install

The host serves the viewer itself: open its address in Chrome, Edge, Firefox or Safari in the LAN,
enter the pairing PIN once, and the picture comes over WebRTC with AV1 or H.264.

[Web viewer](web-viewer.md)
</div>
<div class="showcase-shot" markdown>
![The web viewer in a browser: connecting with the pairing PIN](screenshot-viewer-connect.png){ width="2160" height="1350" loading="lazy" }
</div>
</div>

<div class="showcase-feature showcase-feature--flip" markdown>
<div markdown>
<span class="showcase-kicker">Phones and tablets</span>

## The desktop on the sofa

On a phone the viewer brings gestures, a touchpad mode, pinch zoom and the on-screen keyboard. The
toolbar and the latency overlay come along.

[Phones and tablets](web-viewer.md#phones-and-tablets)
</div>
<div class="showcase-shot showcase-shot--ganz" markdown>
![The web viewer on a phone in landscape: the remote desktop with the toolbar and the latency overlay](screenshot-viewer-phone-landscape.png){ width="2265" height="945" loading="lazy" }
</div>
</div>

<div class="showcase-center" markdown>

<span class="showcase-kicker">Desktop and gaming</span>

## One app for both

</div>

<div class="showcase-cards showcase-cards--sechs" markdown>
<div markdown>
**Remote desktop**

Mouse and keyboard reliably over UDP, several monitors, system keys, a shared clipboard and files by drag and drop.
[The app](app.md)
</div>
<div markdown>
**Game streaming**

Captured pointer, up to four controllers as Xbox 360 or DualSense pads, 60 to 144 fps.
[Gamepads](app.md#gamepads)
</div>
<div markdown>
**Sound**

What the host plays, as Opus with 5 ms frames and a 15 ms jitter buffer.
[Video path](video.md)
</div>
<div markdown>
**Bad networks**

Forward error correction sized from the measured loss; 1 % loss costs no frame.
[Protocol](protocol.md)
</div>
<div markdown>
**Latency overlay**

Capture, encode, network, decode and display live, each in milliseconds.
[Latency overlay](app.md#latency-overlay)
</div>
<div markdown>
**Host as a service**

A systemd service with the encoder picked for the GPU, GPU clocks raised during sessions.
[Installation](installation.md)
</div>
</div>

<div class="showcase-center" markdown>

## And why Fernsicht?

<p class="showcase-claim">Fast like a game streamer, easy like a remote desktop tool, made for Linux.</p>

</div>

<div class="showcase-cards showcase-cards--sechs" markdown>
<div markdown>
**Made for Linux**

KMS capture on KDE, GNOME, Hyprland, gamescope and the login screen, without a portal dialog.
[KMS capture](kms-capture.md)
</div>
<div markdown>
**AMD, Intel, NVIDIA**

VAAPI on AMD and Intel, NVENC and NVDEC on NVIDIA, Vulkan Video where it helps.
</div>
<div markdown>
**End-to-end encrypted**

Pairing with SPAKE2, Noise IK per session, every packet sealed. [Security](security.md)
</div>
<div markdown>
**No account, no cloud**

Devices pair directly; over the internet through a VPN. [Remote access](remote-access.md)
</div>
<div markdown>
**Tested on real GPUs**

Every night on self-hosted GPU runners, besides CI on every push. [Status](status.md)
</div>
<div markdown>
**Open source**

AGPL-3.0; issues and pull requests welcome. [Development](development.md)
</div>
</div>

<div class="showcase-hero" markdown>

## Your desktop. <span class="showcase-akzent">Wherever you sit.</span>

<p class="showcase-claim">Download the AppImage from the <a href="https://github.com/firsttris/fernsicht/releases/latest">latest release</a> and start it on both computers, or put the host alone on a server over SSH:</p>

```sh
curl -fsSL https://github.com/firsttris/fernsicht/releases/latest/download/install.sh | sudo sh
```

[Install](installation.md){ .md-button .md-button--primary } [Source on GitHub](https://github.com/firsttris/fernsicht){ .md-button }

</div>
