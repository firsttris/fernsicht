---
description: >-
  What Fernsicht can do today, what has been seen working live on which machines, and what is not built yet.
---

# Status

Fernsicht streams picture, sound and input between your computers and to browsers. In the LAN it
takes about 10 ms from screen to screen at 1080p60, without the monitor's own delay
([performance](performance.md)).

✅ means built and covered by automatic tests, not necessarily [tried by a person](#seen-working-live).
⏳ means open.

## Phases

| Phase | Part | State |
|---|---|---|
| 0 – Foundation | Latency per stage, overlay | ✅ The [comparison with Sunshine](latency-baseline.md) is still to do |
| 1 – Picture | Own UDP transport with error correction | ✅ 1 % loss without a lost frame |
| | AMD and Intel (VAAPI) | ✅ |
| | NVIDIA (NVENC/NVDEC) | ✅ CI's GPU job currently leaves the NVIDIA card out ([why](handover.md#the-machines)) |
| | Screen capture (KMS) without a copy | ✅ Also 10-bit desktops; KMS itself tested by hand ([guide](kms-capture.md)) |
| | Client window | ✅ |
| | AV1, HEVC, H.264 | ✅ The best both sides do ([codecs](video.md#codecs)) |
| | Mouse pointer, several monitors | ✅ Switch monitors during a session |
| | PipeWire capture | ⏳ |
| 2 – Control | Mouse and keyboard | ✅ Nothing gets lost |
| | System keys | ✅ Meta, Alt+Tab and more, in fullscreen or with a captured pointer; in browsers over [HTTPS](web-viewer.md#https) |
| | Sound and microphone | ✅ The microphone is off until switched on |
| | Clipboard | ✅ Text (up to 256 KiB) and PNG pictures (up to 32 MiB), on KDE, Sway, Hyprland, COSMIC |
| | Files and folders | ✅ Both ways, into the download folder: drop them on the window or run `fernsicht-host-agent send` ([how](protocol.md#files)) |
| | Gaming mode, gamepads | ✅ Up to 4, with rumble; PlayStation pads with gyro and touchpad |
| 3 – Security | Pairing and encryption | ✅ PIN once, only paired devices, everything encrypted ([security](security.md)) |
| | Bitrate adaptation | ✅ Follows what the network carries |
| | Internet (NAT) | ⏳ Today through a VPN ([remote access](remote-access.md)) |
| 4–5 – Product | Host as a service, one AppImage, releases | ✅ ([installation](installation.md)) |
| | Desktop app | ✅ ([the app](app.md)) |
| | Device discovery in the LAN | ✅ |
| | No sleep during sessions | ✅ Still to be seen on KDE |
| | GPU clocks up during sessions (AMD, Intel) | ✅ Effect still to be measured |
| | Web viewer, also on phones | ✅ ([web viewer](web-viewer.md)) |
| | App on Windows (to connect to a Linux host) | ⏳ Tested in CI and Wine, not on a real Windows PC with a GPU ([installation](installation.md#on-windows)) |
| UI | Client UI and web viewer | ✅ |

Without a GPU, a test pattern and a synthetic codec run the whole pipeline, so CI can still test
transport and latency.

## Seen working live

By hand, on zentrale (AMD RX 7800 XT) and bazzite (NVIDIA GTX 1080):

- The app on bazzite connected to zentrale: picture, mouse, keyboard.
- The web viewer, also in Firefox and on a phone: picture, mouse, keyboard.
- zentrale's 10-bit KDE desktop streamed to bazzite at 1080p and 1440p over Wi-Fi.

Not yet tried by a person: sound, the host service with pairing from the app, AppImage sharing,
gaming mode with controllers, bitrate adaptation and discovery over Wi-Fi, system keys, monitor
switching, phone gestures, NVIDIA as host, AV1/HEVC between the two machines. How to check each:
[handover notes](handover.md).
