---
description: >-
  Fernsicht's UDP protocol: packets, forward error correction, pacing, clock sync, reliable input and sound.
---

# Protocol

Host and client talk over one UDP port (47800 by default). The protocol is built for low latency: FEC
repairs lost video without a round trip, headers are small and fixed, integers little-endian. The
browser uses WebRTC instead ([web viewer](web-viewer.md)).

## Packets

Every datagram starts with a 4-byte prefix: magic `0xF5`, version `1`, kind, flags. A packet with a
flag bit its kind does not know is refused (a new meaning needs a new version), except HelloAck, which
ignores it. The parser never panics or allocates.

Datagrams are at most 1,400 bytes. The host sizes video shards for the route's MTU towards the client
(WireGuard 1420, Tailscale 1280), so nothing is split into IP fragments. In a secure session every
packet travels inside a **Sealed** packet ([security](security.md)).

| Kind | Direction | |
|---|---|---|
| Video (1) | host → client | one shard of an encoded frame: session, frame ID, frame length, capture time and stage offsets, FEC group position, keyframe and retransmission flags |
| Feedback (2) | client → host | every 100 ms: frames completed and dropped, packets received, lost and recovered, queue delay, packets marked CE, delivery rate; asks for a keyframe or the pointer image |
| ClockPing (3) / ClockPong (4) | both | clock sync: the client's send time, the host's receive and send times |
| Hello (5) / HelloAck (6) | client → host / back | the request (size, fps, bitrate, decodable codecs and which in 10 bit, intra refresh wanted, take over) and the answer (session ID, size, fps, codec, whether the stream refreshes, view only) |
| Bye (7) | both | the session ends; from the host with a reason, one more byte |
| Cursor (8) / CursorShape (9) | host → client | pointer position and visibility per frame, and its hotspot once learnt (KMS does not tell it); the image in 1 KiB pieces when it changes |
| Input (10) / InputAck (11) | client → host / back | mouse, keyboard and gamepad events with sequence numbers (buttons, axes, pad model, motion sensors in 1/16 °/s and 1/8192 g, touchpad); the acknowledgement |
| Audio (12) | both | an Opus frame and the one before it: the host's sound, or the client's microphone |
| Handshake (13) | both | a Noise IK handshake message |
| Sealed (14) | both | any other packet, encrypted and authenticated, with an explicit counter |
| Pair (15) / Reject (16) | both | the four steps of pairing with a PIN; why a client is turned away |
| Discover (17) / Announce (18) | client → broadcast / host → client | discovery in the LAN |
| Monitors (19) / SelectMonitor (20) | host → client / back | the host's monitors and which is shown; the client's choice |
| KeyframeRequest (21) | client → host | the client cannot show the stream: last completed frame and round-trip time |
| Nack (22) | client → host | shards of one frame FEC cannot repair (FEC group and index, up to 64) |
| Rumble (23) | host → client | a pad's motors: pad, low- and high-frequency strength, duration |
| Clipboard (24) / ClipboardAck (25) | both | a piece of clipboard text (serial, length, offset; up to 1 KiB, 256 KiB a text); how much arrived without gaps. Unacknowledged pieces go again after 300 ms; a newer text replaces one on its way |
| HostAddress (26) | host → client | the host's Tailscale address, to try when it does not answer in the LAN |
| FileOffer (27) / FileChunk (28) / FileCancel (30) | both | a file's number, size, name and whether it is a clipboard picture; a 1 KiB piece with its send time; the sender gives up |
| FileAck (29) | both | whether the file is wanted, there or failed; which pieces arrived (up to 32 gaps) and how long the newest took |

Limits enforced while parsing: frames at most 8 MiB, 1,024 shards per FEC group, pointer images
256×256, 64 input events per packet, 8 monitors. Property tests and a fuzz target cover the format
([testing](testing.md)).

## Video: shards, FEC and pacing

### FEC

- A frame is cut into shards of equal size. Up to 512 shards (about 600 kB: every P-frame and most
  keyframes) form **one FEC group**, so its recovery shards repair any losses, a burst too. Larger
  frames are split into groups whose sizes differ by one at most.
- Each group gets **Reed-Solomon recovery shards** (`reed-solomon-simd`), enough for the reported loss
  that a group fails with probability at most 10⁻⁵ (binomial).
- At least 10 %, at most 50 % of a group (but up to 3 for tiny frames); the loss estimate never drops
  below 1 %.
- Data shards go first, so without loss a frame is complete with its last data shard. Several groups
  take turns, which spreads a burst.
- When more loss needs more recovery shards and the path has no room (85 % of its measured rate), the
  picture's bitrate gives up the extra, in steps of 10 %, at most every 3 s.

The video header also has a slice index and count, reserved for sending a frame before it is fully
encoded ([next steps](next-steps.md)).

### Pacing

- A token bucket: up to 64 KiB leave back-to-back (a P-frame usually fits), the rest at the pacing
  rate, so switch and Wi-Fi buffers do not overflow on keyframes. A frame that would not leave within
  one frame interval goes faster.
- The **pacing rate** is what the path delivers: the client measures how the first 64 KiB of a frame
  arrive spread out and reports the median. The host paces at that, at most `--pace-mbit`
  (400 Mbit/s, also used until a measurement comes) and at least four times the bitrate.
- Datagrams due within 200 µs leave in one call (UDP GSO where the route can); the client receives
  runs in one call too (UDP GRO).

### Marking and congestion signals

- **DSCP:** video is AF41; the pointer, sound, the host's answers and the client's input, feedback and
  pings are EF (the WMM video and voice queues on Wi-Fi). Some routers ignore or clear marks. The
  browser's WebRTC socket carries AF41.
- **ECN:** the native client's video is ECN-capable (ECT(0)). A router with AQM (fq_codel, CAKE, L4S)
  marks it CE instead of dropping it; the host takes that for congestion.
- **Queue delay:** how much longer a frame's first packet takes than the fastest of the last 10 s,
  averaged per feedback interval.

### Lost frames

- **NACK:** when a frame FEC cannot complete has been quiet for 2 ms, the client names its missing
  data shards and the host sends them again from the last four frames it keeps.
- It is used only if round trip plus 2 ms fit in two frame intervals (about 31 ms at 60 fps; one
  interval with intra refresh); further away a keyframe heals sooner. Later frames wait for the
  answer, a keyframe does not.
- A gap in the frame IDs (lost despite FEC, or a full queue) breaks the decoder's reference chain: the
  client waits for a keyframe and sends **KeyframeRequest** at once. With intra refresh (NVENC, said
  in HelloAck) it decodes on after the first keyframe and the picture mends itself.
- The request repeats after a round trip, two frames and 10 ms without a keyframe. The host answers
  each loss with one keyframe. Feedback carries the keyframe flag too (for older hosts); browsers use
  RTCP PLI.

### Bitrate adaptation

The host never goes above what the client asked for. Random Wi-Fi loss that FEC repairs is not
congestion.

| Signal | Bitrate |
|---|---|
| Host's sender falls behind, loss over 20 %, or 50 ms queue | ×0.7, at most once a second |
| Frames lost despite FEC, loss over 15 %, 15 ms queue, or CE marks | ×0.85, at most every 2 s |
| Queue of 5–15 ms | held |
| None of these, below 85 % of where congestion began and of the path's measured rate | ×1.5 after 2 s |
| None of these, above that | ×1.15 after 5 s |

NVENC reconfigures in place, VAAPI opens a new codec context; either way the next frame is a keyframe,
without a gap in the picture.

## Clock sync

NTP-style: ClockPing carries the client's `t0`, the answer the host's receive and send times `t1`,
`t2`, and the client notes arrival `t3`. The offset comes from the probe with the smallest round trip
among the last 64 (half a minute), carried forward by the clocks' measured skew. Pings go fast while
the offset settles, then every 500 ms. With it, the timestamps in each video packet give every stage's
latency.

## Input

Input must arrive exactly once and in order, without waiting behind lost packets:

- Every Input packet carries all unacknowledged events, oldest first, each with a sequence number.
- The host applies each number once and acknowledges the highest.
- An event leaves the moment it happens; unacknowledged ones go again after three round trips
  (4–15 ms).

The host injects them through `uinput` (virtual mouse, keyboard, up to four Xbox 360 pads; a
PlayStation pad becomes a DualSense through `uhid`) and maps absolute positions onto the monitor shown.

## Sound

Opus, 48 kHz stereo, 5 ms frames, low-delay mode. Each packet repeats the previous frame, so a single
loss leaves no gap. The client's jitter buffer holds about 15 ms and conceals longer gaps; against
drift between the sound cards' clocks it now and then plays a frame one sample shorter or longer.

The client plays through a native PipeWire stream (`libpipewire-0.3`, loaded at runtime; about 8 ms in
the sound server), else through PulseAudio's API (about 21 ms). The host records the output's monitor
through PulseAudio's API (about 3 ms).

## Monitors

The host announces its active monitors (connector name, size) and the one shown: at the start, after
each switch and every 2 s. To switch, the client sends SelectMonitor.

The stream is the monitor fitted into the size the client asked for (or the host's limits), aspect
ratio kept, never scaled up. A switch can therefore change the size: the new stream starts with a
keyframe carrying it. A browser gets the list as JSON on its data channel.

## Discovery

- The client broadcasts Discover on the stream port, padded to 256 bytes (longer than any answer, so
  no amplification). Paired hosts are also asked at their last known address.
- Hosts answer with Announce: nonce, public key, name, OS, GPU, pairing open, session running.
- Anyone can answer in a host's name (its key is public), so an answer only says where to try; a new
  address is stored only after a session with it went through.
- A Tailscale host tells its address there (HostAddress). Before a session, and before each
  reconnect, the client asks every known address: the LAN's answer wins at once, Tailscale's if the
  LAN stays silent for 150 ms.
- A host answers each address at most 20 times a second and all together 200 times.

## Files

Files go over the session's own packets, sealed like everything else, without being felt in picture or
input. Clipboard pictures go the same way, only into memory. Browsers use a data channel instead.

- The sender offers a file every 250 ms; after 3 s without an answer the other side is taken for a
  version without files.
- Pieces may arrive in any order. Answers (every 32 pieces or 10 ms) name the gaps. A piece missing
  while one sent 3 ms later arrived goes again; after 300 ms of silence all in flight do.
- A folder goes as its files, one after another, with paths like `Photos/2024/a.jpg` (up to 1000
  bytes). The receiver makes each part harmless and goes only down from the download folder, through
  no link. Versions without folders keep the last part.
- Packets are marked CS1 (WMM background), and reading, sending and writing have their own threads.

<details>
<summary>How the pace follows the queue</summary>

As in LEDBAT (RFC 6817): a piece's time on the way, less the shortest of the last 10 to 20 s, is its
wait; the shortest wait of the last 12.5 ms counts. Every 25 ms the rate goes 15 % up if that is under
1 ms, 30 % down if over 3 ms (or with more than 5 % lost), between 64 kB/s and 60 MB/s. From the host
it also stays within what the path has left beside the picture, but at least a fifth of the path.

</details>

## Sessions

1. The client sends a Handshake (Noise IK) with its Hello and wall-clock time (an older one is a
   replay).
2. The host checks the client's key against its paired list, picks the codec and answers with the
   HelloAck.
3. From then on everything is sealed. The host sends nothing until the client's first sealed packet (a
   clock ping) proves it has the keys; the stream starts with a keyframe.

Only the library's insecure mode (tests) sends Hello and HelloAck in the clear.

- **Take over:** a paired device's new handshake replaces its own session. While another device's
  session runs, the host answers Reject (busy), unless the Hello has bit 3 of its options set, which
  the client sets only once the user agreed.
- **End:** Bye, or 5 s of silence. The host's Bye says why: ended there, taken over, unpaired, other
  rights, or stopped. After the last two the client connects again, after the others it ends and says
  so.
- **Older versions:** clients up to 0.1.9 do not read a Bye with a reason, so one without follows.
  Unknown Hello options and HelloAck flags are ignored (up to 0.1.9: refused, with the session).
- **Errors:** those that only cost packets (network briefly gone, full buffer, monitor in standby) do
  not end a session. If a host pipeline thread stops, the host ends the session with Bye, so no frozen
  picture stays.
