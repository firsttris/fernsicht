---
description: >-
  The Fernsicht pipeline from screen to screen: capture, encoding, network, decoding, threads and latency measurement.
---

# Architecture

Fernsicht is a host and a client with a protocol between them. The picture stays on the GPU from
capture to display, time-critical work runs on dedicated threads, and every stage is measured.

## The picture's way

```mermaid
flowchart LR
    subgraph Host["Host (fernsicht-host-agent)"]
        KMS["KMS capture<br/>framebuffer at vblank"] -->|DMA-BUF| ENC["Hardware encoder<br/>VAAPI · NVENC · Vulkan Video"]
        ENC -->|AV1/HEVC/H.264| PKT["Packetize · FEC<br/>pacing · seal"]
    end
    PKT -->|UDP| NET{{"LAN / VPN"}}
    NET -->|UDP| RX
    subgraph Client["Client (fernsicht-client)"]
        RX["Receive · open<br/>reassemble · FEC"] --> DEC["Hardware decoder<br/>Vulkan Video · VAAPI · NVDEC"]
        DEC -->|DMA-BUF / NV12| VK["Vulkan window<br/>NV12 → RGB, pointer"]
    end
    Client -. "input · feedback · clock pings" .-> Host
```

- **Capture:** at each vblank the host exports the framebuffer the monitor shows as a DMA-BUF
  ([KMS capture](kms-capture.md)).
- **Encode:** the DMA-BUF goes to the hardware encoder without passing through CPU memory
  ([video path](video.md)).
- **Transport:** each frame is split into datagrams, protected by Reed-Solomon FEC, paced and sealed
  with the session key ([protocol](protocol.md)).
- **Decode and show:** the client repairs, decodes in hardware and draws with Vulkan, the host's
  pointer on top.

## Threads

```text
Host:   [capture] --slot(1)--> [encode] --fifo(2)--> [packetize + FEC + pacing + send]
        [control]  Hello/Ack, Clock-Pong, Feedback → FEC sizing, keyframe, bitrate; input → uinput
        [audio]    PipeWire capture → Opus → send
        [webrtc]   one per browser session (str0m)
Client: [network] --fifo(4)--> [present: decode and show]
        [audio]    jitter buffer → Opus → speakers
        [window]   winit event loop: input, monitor and mode switches
```

- The pipeline threads, those that take input too, are real-time (`SCHED_FIFO`, low) where allowed,
  as for the system service, else at a raised nice value
  ([`core/src/thread.rs`](https://github.com/firsttris/fernsicht/blob/main/crates/core/src/thread.rs)).
- After warm-up our protocol's path allocates nothing per frame, sound packet or input event: buffers
  circle through free lists. The web viewer's path copies each frame once, for str0m.
- **Latest frame wins** only for raw and decoded frames: a newer capture replaces one the encoder has
  not taken, and the client decodes every frame but skips showing one that is already outdated.
- Compressed frames depend on each other, so they go through a short FIFO. If it overflows, a gap in
  the frame ID shows it and the client asks for a keyframe.

## Latency measurement

Every packet header carries the host's capture time and the offsets to "capture ready" and "encode
done". The client measures arrival, decode and display, and puts everything on one time axis with an
NTP-style clock offset ([protocol](protocol.md)). The stages are those of the UI: Capture, Encode,
Network (“Netz”), Decode, Display (“Anzeige”).

The overlay ends at the hand-off to the window, without the monitor's scan-out. Glass-to-glass is
checked with a phone's slow-motion camera filming both screens
([latency baseline](latency-baseline.md)).

## Control and feedback

- **Feedback** every 100 ms (frames and packets received, lost, recovered): the host sizes FEC from
  the loss and adapts the bitrate ([performance](performance.md)).
- A **keyframe request** goes out as soon as the client sees a gap; the host answers each loss with
  one keyframe ([protocol](protocol.md#video-shards-fec-and-pacing)).
- **Input** is retransmitted until acknowledged, and each event applied once
  ([protocol](protocol.md#input)).
- **Monitor and codec** are negotiated at the start (Hello); the monitor can be switched during the
  session.

## The pieces around it

```mermaid
flowchart TB
    App["Desktop app<br/>(Tauri + React UI)"] -->|"starts, stdin commands,<br/>overlay JSON on stdout"| Client["fernsicht-client"]
    App -->|"control socket<br/>pair · status · settings"| Host["fernsicht-host-agent<br/>(system service)"]
    Client <-->|"UDP 47800<br/>Noise-sealed"| Host
    Browser["Browser"] -->|"HTTP(S) 47800: page, PIN, SDP"| Host
    Browser <-->|"WebRTC: video, Opus,<br/>data channel"| Host
```

- **The app** (`apps/desktop`, Tauri around `web/client-ui`) lists devices, pairs and runs
  `fernsicht-client --app`: overlay as JSON lines on stdout (a failed session ends with a failure
  code and message), commands (mute, mode, keys, monitor, send files) on stdin.
- **The host service** listens on a local control socket (`/run/fernsicht/control.sock`), which the
  app and `fernsicht-host-agent pair|status|unpair` use.
- **The web viewer** is a static page the host serves; the browser posts its WebRTC offer with the
  PIN and gets the stream from the same encoder (str0m).
- The TypeScript types of the app's and the web viewer's messages are generated from the Rust types
  (ts-rs).

Every crate and package is described in [modules](modules.md).
