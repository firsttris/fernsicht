---
description: >-
  How the latency comparison of Fernsicht with Sunshine and Moonlight is measured.
---

# Latency baseline: Sunshine/Moonlight (phase 0)

Measure Sunshine (preinstalled on Bazzite) with Moonlight, then Fernsicht on the same scene. The
target for phase 1 is glass-to-glass < 20 ms at 1080p60 on the LAN.

## Setup

| | |
|---|---|
| Host | Bazzite, KDE Plasma (Wayland), Radeon RX 7800 XT |
| Client | [device, OS, GPU] |
| Network | [cable/Wi-Fi, switch, link rate] |
| Client monitor | [model, refresh rate] |
| Sunshine | [version], capture: KMS, encoder: VAAPI H.264 |
| Moonlight | [version], 1920×1080, 60 fps, [bitrate] Mbit/s, V-Sync off, frame pacing off |

## Method

1. On the host, show a millisecond stopwatch in full screen (for example a web page with
   `performance.now()`), next to it the client monitor with the stream.
2. Film both screens with a phone in slow motion (240 fps, 4.2 ms per frame).
3. Evaluate 20 single frames per run: host display minus client display. Note median and p95.
4. Photograph Moonlight's statistics overlay (Ctrl+Alt+Shift+S): network latency, decode time, queue
   time.
5. Repeat with 1 % artificial packet loss, set on the host and removed afterwards:

   ```sh
   sudo tc qdisc add dev <iface> root netem loss 1%
   sudo tc qdisc del dev <iface> root
   ```

## Results

| Run | Date | Median | p95 | Moonlight overlay (network / decode) | Artifacts at 1 % loss |
|---|---|---|---|---|---|
| Sunshine 1080p60 | [YYYY-MM-DD] | [ms] | [ms] | [ms / ms] | [yes/no] |
| Sunshine 1080p120 | | | | | |
| Fernsicht 1080p60 | | | | | |

## Fernsicht's own measurement

The client times every frame's stages (capture, encode, network, decode, display), with the clocks
synchronized like NTP. Pair it with the host [once](command-line.md) first.

```sh
# Host: the real screen and hardware encoder (without them: a test pattern)
sudo fernsicht-host-agent --bind 0.0.0.0:47800 --capture kms --encoder vaapi
# Client, optionally with artificial packet loss
fernsicht-client <host-ip>:47800 --fps 60 --bitrate 20000 --loss 0.01 --duration 30
```

It ends at the hand-off to the presenter, without the monitor's scan-out: the phone measurement
remains the acceptance test.
