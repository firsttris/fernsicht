---
description: >-
  Find your way through the Fernsicht documentation: install, connect, understand how it works and how to develop it.
---

# Overview

Fernsicht is a self-hosted remote desktop and game streaming tool for Linux, written in Rust: the
latency of Sunshine/Moonlight or Parsec with the comfort of TeamViewer. Find the other computer,
pair once with a PIN, click and you are there.

![A Fernsicht session with the latency overlay](screenshot-session.png)

The [start page](index.md) shows it in pictures; the website with search is at
**https://firsttris.github.io/fernsicht/**.

## Getting started

| | |
|---|---|
| [Status](status.md) | what works today and what is untried |
| [Installation](installation.md) | AppImage, Windows, servers, from source, uninstalling |
| [Remote access](remote-access.md) | reach your computer from outside: Tailscale and others |

## Using it

| | |
|---|---|
| [The app](app.md) | devices, pairing, sessions, keys, settings |
| [Web viewer](web-viewer.md) | connect from any browser, phone or tablet |
| [Command line](command-line.md) | every option of the host and the client |
| [KMS capture](kms-capture.md) | how the host reads the screen, troubleshooting, limits |

## Under the hood

| | |
|---|---|
| [Architecture](architecture.md) | the pipeline from screen to screen |
| [Modules](modules.md) | crates, apps and web packages |
| [Video path](video.md) | capture, encoders, codecs, decoders, renderer |
| [Protocol](protocol.md) | UDP packets, error correction, clock sync, input, sound |
| [Security](security.md) | pairing, encryption and access |

## Performance and plans

| | |
|---|---|
| [Performance](performance.md) | measurements and what can get faster |
| [Latency baseline](latency-baseline.md) | how to compare with Sunshine/Moonlight |
| [Next steps](next-steps.md) | what to build next |
| [Code review](code-review.md) | findings in the code and their status |

## Development

| | |
|---|---|
| [Development](development.md) | dev container, building, checks, releases |
| [Testing](testing.md) | from unit tests to fuzzing and real GPUs |
| [GPU runner](gpu-runner.md) | set up a machine for the GPU tests |
| [Handover notes](handover.md) | where the work stands |

## How Fernsicht works, in one minute

- **Two programs.** `fernsicht-host-agent` runs on the computer you control, usually as a system
  service. `fernsicht-client` shows its screen. The app is the friendly face of the client.
- **The picture stays on the GPU.** The host takes what the monitor shows (KMS) straight into the
  hardware encoder (VAAPI on AMD and Intel, NVENC on NVIDIA). The client decodes in hardware too.
- **Its own protocol over UDP.** Forward error correction repairs losses, input is resent until it
  arrives. A browser gets the stream over WebRTC.
- **Paired devices only.** Pair once with a 6-digit PIN; every session is encrypted.
- **Measured all the way.** An overlay shows the latency of each stage, from capture to display.
