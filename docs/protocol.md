---
description: >-
  Fernsicht's UDP protocol: packets, forward error correction, pacing, clock sync, reliable input and sound.
---

# Protocol

Host and client talk over one UDP port (47800 by default) with their own compact protocol. It is
built for low latency: FEC repairs lost video without a round trip (where the round trip is short
against a frame, a LAN, the client also asks for what FEC cannot repair), small fixed headers,
little-endian integers, and a parser that never panics and never allocates. The browser uses WebRTC
instead (see [web viewer](web-viewer.md)).

## Packets

Every datagram starts with a 4-byte prefix: magic `0xF5`, version `1`, kind, flags. Each kind knows
its flag bits; a packet with any other bit set is refused, whatever its kind (a new meaning needs a
new version). Datagrams are at
most 1,400 bytes, and video datagrams fit the path: the host asks the route's MTU towards the client
(a WireGuard interface's 1420, Tailscale's 1280) and sizes the shards for it, so nothing is split
into IP fragments. Once a session is secure, every packet travels inside a **Sealed** packet
([security](security.md)).

| Kind | Direction | |
|---|---|---|
| Video (1) | host → client | one shard of an encoded frame: session, frame ID, frame length, capture time and stage offsets, FEC group position, keyframe flag, retransmission flag |
| Feedback (2) | client → host | every 100 ms: frames completed and dropped, packets received, lost and recovered, the queue delay, packets marked CE, the delivery rate; asks for a keyframe or the pointer image |
| ClockPing (3) / ClockPong (4) | both | clock sync: the client's send time, the host's receive and send times |
| Hello (5) / HelloAck (6) | client → host / back | the session request (size, fps, bitrate, the codecs the client decodes and which of them in 10 bit, whether it wants intra refresh) and the answer (session ID, size, fps, codec, whether the stream refreshes, whether this device may only watch) |
| Bye (7) | both | the session ends; from the host with why, in one more byte |
| Cursor (8) / CursorShape (9) | host → client | pointer position and visibility per frame, and the image's hotspot once the host learnt it (where input put the pointer against where its image appears: KMS does not tell); the pointer image in 1 KiB pieces when it changes |
| Input (10) / InputAck (11) | client → host / back | mouse, keyboard and gamepad events with sequence numbers (a pad's buttons and axes; its model, so a PlayStation pad becomes a DualSense; its motion sensors in 1/16 °/s and 1/8192 g, and its touchpad); the host's acknowledgement |
| Audio (12) | both | an Opus frame and, again, the frame before it: the host's sound, the other way the client's microphone |
| Handshake (13) | both | a Noise IK handshake message |
| Sealed (14) | both | any packet above, encrypted and authenticated, with an explicit counter |
| Pair (15) / Reject (16) | both | the four steps of pairing with a PIN; why a client is turned away |
| Discover (17) / Announce (18) | client → broadcast / host → client | device discovery in the LAN |
| Monitors (19) / SelectMonitor (20) | host → client / back | the host's monitors and which is shown; the client's choice |
| KeyframeRequest (21) | client → host | the client cannot show the stream: the last frame it completed and its round-trip time; sent at once, again while no keyframe comes |
| Nack (22) | client → host | the shards of one frame FEC cannot repair (FEC group and index, up to 64) |
| Rumble (23) | host → client | a pad's motors, as a game on the host plays them: pad, low- and high-frequency strength, duration |
| Clipboard (24) / ClipboardAck (25) | both | a piece of a clipboard text (its serial, length and offset; up to 1 KiB, 256 KiB a text); how much of a text arrived without gaps. Pieces not acknowledged within 300 ms go again from there; a newer text replaces one on its way |
| HostAddress (26) | host → client | the host's address in the user's Tailscale network, for the client to try when the host does not answer in the LAN |
| FileOffer (27) / FileChunk (28) / FileCancel (30) | both | a file's number, size and name, and whether it is a picture for the clipboard; a piece of it (1 KiB) with the time it left; the sender gives it up |
| FileAck (29) | both | whether the file is wanted, there or failed; which pieces arrived (up to 32 gaps) and how long the newest took |

Limits are enforced while parsing: frames at most 8 MiB, at most 1,024 shards per FEC group, pointer
images at most 256×256, at most 64 input events per packet, at most 8 monitors. The format is covered
by property tests and a fuzz target ([testing](testing.md)).

## Video: shards, FEC and pacing

- An encoded frame is cut into shards of equal size. Up to 512 shards (about 600 kB: every P-frame
  and most keyframes) form **one FEC group**, so its recovery shards repair any losses in the
  frame, a burst too. Larger frames are split into balanced groups (sizes differ by one at most).
  At least 10 % recovery shards per group.
- Each group gets **Reed-Solomon recovery shards** (`reed-solomon-simd`), as many as needed for the
  loss rate the client reports, so that a group fails with a probability of at most 10⁻⁵ (sized
  binomially). The estimate never drops below 1 % loss; recovery is capped at 50 % of a group, with
  at least 3 recovery shards allowed for tiny frames.
- A frame's **data shards go first**, then the recovery shards: without loss a frame is complete with
  its last data shard. With several groups, their shards take turns, so that a burst of losses
  spreads over the groups instead of breaking one.
- The **pacer** is a token bucket: up to 64 KiB leave back-to-back (a P-frame usually fits whole and
  goes at line rate), the rest at the pacing rate, so that switch and Wi-Fi buffers do not overflow
  on keyframes. The bucket refills between frames. A frame too large to leave within one frame
  interval at that rate goes faster, so the sender never falls behind.
- The **pacing rate** is what the path delivers, as the client measures it: the first 64 KiB of a
  frame leave back-to-back and arrive spread out by the slowest link, so their bytes after the
  first packet over the time to the last of them are that link's rate (fewer than 16 packets, a burst
  that arrives within 250 µs, a GRO run, and frames with retransmissions are left out; each feedback
  reports the median). The
  host paces at that rate, at most `--pace-mbit` (400 Mbit/s) and at least four times the bitrate,
  so that a wrong measurement never holds a frame back much; at `--pace-mbit` until a measurement
  comes.
- Datagrams leave in **chunks**: those due within 200 µs of each other, sealed one after the other
  into one buffer and handed to the kernel in one call that it cuts into datagrams (UDP GSO; one by
  one where a route cannot). The send thread sleeps between chunks with a timer slack of 1 µs
  instead of spinning. The client receives a run of datagrams in one call too (UDP GRO), and a
  completed frame goes to the decoder by swapping buffers, not by copying.
- **Marking (DSCP):** video is AF41, everything small and urgent EF: the host's pointer, sound and
  answers, the client's input, feedback and pings. Wi-Fi access points put them into the WMM video
  and voice queues, which get the air first; routers may prioritise them, some ignore or clear the
  marks. The browser's WebRTC socket carries AF41.
- **ECN:** the native client's video is ECN-capable (ECT(0)): a router with an AQM (fq_codel, CAKE,
  L4S) marks it CE instead of dropping it when its queue fills. The client reads the marks
  (`IP_RECVTOS`, `IPV6_RECVTCLASS`) and reports how many packets carried one; the host takes them for
  congestion, before anything is lost.
- **Queue delay:** each frame's first packet arrives some time after the frame was encoded, on two
  clocks whose offset is unknown but constant. The lowest of the last 10 s stands for the path without
  queues; what a frame takes beyond it, it waited in a queue (a router's, an access point's, the
  host's own sender). Feedback carries the interval's average.
- **NACK:** a frame FEC cannot complete is asked for once its packets have been quiet for 2 ms (its
  sending is over): the client names the missing data shards of each FEC group it has seen, and the
  host sends them again from the last four frames it keeps, marked as retransmissions and sealed
  afresh. The frames after it cannot be decoded without it, so they wait for the answer (a quarter
  more than the round trip and half a frame interval at most) and then follow at once; a keyframe
  waits for nothing. Only where the round trip and the 2 ms fit in two frame intervals (at 60 fps
  about 31 ms); further away a keyframe heals the loss sooner. A stream with intra refresh does not
  wait, so there they have to fit in one. The
  shards asked for count as lost when they are asked for, so that FEC goes on sizing for the loss on
  the wire; one that arrives after all (the sender was only held up) takes its loss back.
- The client reassembles frames in a few slots, repairs them with FEC and hands complete frames to the
  decoder. A gap in the frame IDs (a frame lost despite FEC, or a full queue) means the decoder's
  reference chain is broken: it waits for a keyframe and asks for one. A stream with intra refresh
  (the client asked for it, the host encodes with NVENC; HelloAck says so) is the exception: after
  its first keyframe the client decodes on across a gap, and the picture mends itself within the
  refresh period.
- **Keyframe requests** go out the moment the client sees the gap (KeyframeRequest), not with the
  next feedback, and again each time a keyframe should have come and did not: after the round trip,
  two frames and 10 ms. The host answers each loss once: a request from a client that has not
  completed a frame since the last keyframe, within that time after it, is answered by that
  keyframe. A client that completed a later frame lost the keyframe, and gets another at once.
  Feedback still carries the keyframe flag (for hosts before KeyframeRequest); the host weighs it the
  same way. Browsers ask with RTCP PLI; the round trip comes from their receiver reports.
- **Room for FEC:** recovery shards come on top of the bitrate. When they grow with the loss and the
  measured path has no room for them (85 % of its rate), the picture gives up what they are above the
  usual share, in steps of 10 % and at most every 3 s, so that more FEC does not feed the queue that
  loses the packets.
- **Bitrate adaptation:** the host lowers the bitrate quickly (×0.7, at most once a second) when its
  own sender falls behind, loss is heavy (over 20 %) or frames wait 50 ms in a queue; gently (×0.85, at
  most every 2 s) when frames are lost despite FEC, loss is over 15 %, a queue holds them 15 ms or
  packets arrive marked CE; holds it while a queue of 5–15 ms builds; and raises it again
  without any of it: in big steps (×1.5 after 2 s) up to 85 % of the bitrate where the congestion
  began and of the path's measured rate, then carefully (×1.15 after 5 s); never above what the client
  asked for. After a short disturbance the picture is sharp again within seconds. The queue thresholds stand
  clear of Wi-Fi's own jitter of a few milliseconds. Random Wi-Fi loss that FEC repairs is not congestion: it
  neither costs sharpness nor keeps the bitrate from coming back. The running encoder takes the new
  rate: NVENC reconfigures its session in place, VAAPI opens a new codec context on the same device,
  frame pool and converter. Either way the next frame is a keyframe; there is no gap in the picture.

The video header also carries a slice index and count, reserved for sending parts of a frame before it
is encoded completely ([next steps](next-steps.md)).

## Clock sync

NTP-style: the client sends ClockPing with its time `t0`, the host answers with its receive time `t1`
and send time `t2`, the client notes arrival `t3`. The offset is estimated from the probe with the
smallest round-trip time among the last 64 (half a minute). Two clocks drift apart by tens of ppm,
a millisecond a minute: the best probes of the older and of the newer half give the skew, and the
offset is carried forward to the moment it is used. Pings go fast while the offset settles, then
every 500 ms. With the offset, the host's timestamps in every video packet give the latency of each
stage on the client.

## Input

Input must arrive exactly once and in order, but must not wait behind lost packets. Every Input packet
carries all events the host has not acknowledged yet, oldest first, each with its sequence number; the
host applies each sequence number once and acknowledges the highest. A lost packet is covered by the
next one. An event leaves the moment it happens, from the window's own thread (not on the network
loop's next turn); what is not acknowledged goes again after three round trips (4–15 ms). Tested
with 30 % loss. The host injects the events through `uinput` (a virtual mouse,
keyboard and up to four Xbox 360 pads; a PlayStation pad becomes a DualSense through `uhid`) and maps absolute positions onto the monitor shown.

## Sound

Opus, 48 kHz stereo, 5 ms frames in low-delay mode. Every audio packet also carries the previous frame,
so a single loss leaves no gap. The client's jitter buffer holds about 15 ms and conceals longer
gaps. The two sound cards' clocks drift apart (up to about 100 ppm): instead of dropping a frame or
running dry, the client plays a frame one sample shorter or longer now and then (0.4 % for 5 ms,
inaudible), steered by the smoothed buffer depth.

The client plays through a native PipeWire stream (`libpipewire-0.3`, loaded at runtime) that asks
for a 5 ms quantum and is kept one frame ahead: the sound server then holds about 8 ms after the
client. Through PulseAudio's API, served by pipewire-pulse, it held about 21 ms whatever the client
asked for (four quanta per stream); that path stays the fallback without PipeWire. The host records
the output's monitor through PulseAudio's API, which holds about 3 ms there.

## Monitors

The host announces its active monitors (connector name and size) and the one shown when the session
starts, after each switch and every 2 s (a lost list heals). The client answers with SelectMonitor; the
host's capture thread opens the other monitor on the same card and maps input onto it. A monitor of
another shape gets its own stream size: the stream is the monitor fitted into the size the client
asked for (or the host's limits), aspect ratio kept, never scaled up. The host rebuilds the encoder
for it, and the new stream starts with a keyframe that carries the size; decoders and the client's
mouse mapping follow the decoded size. A browser gets the list as JSON on its data channel.

## Discovery

The client broadcasts Discover (padded to 256 bytes, longer than any answer, so the host can never be
used to amplify traffic) on the stream port; hosts answer with Announce: a nonce, their public key,
name, OS, GPU and codecs, and whether pairing is open or a session is running. Paired hosts are also
asked directly at their last known address. Anyone can answer in a host's name (its key is public),
so an answer only shows where the host may be and is tried first when connecting; a client stores a
host's new address only after a session with it went through. A host in a Tailscale network tells its
address there with HostAddress, at the start of a session and with the monitor list. Before a session,
and before each try to get a lost one back, the client sends Discover to every address it knows and
connects where the paired key answers: the LAN's at once, Tailscale's if the LAN stays silent for
150 ms. A host answers each asking address at
most 20 times a second and all of them 200 times, so a flood from one machine cannot silence it for
the others.

## Files

Pictures for the clipboard go this way, too, only into memory. Browsers have a data channel for it
instead (`apps/host-agent/src/web/transfers.rs`).

A file goes over the session's own packets, sealed like everything else, and must not be felt in the
picture or the input (`crates/files`):

- The sender offers it every 250 ms until the other side answers; after 3 s without an answer the
  other side is taken for a version without files. Pieces may arrive in any order: each is written to
  its place, and the answers (every 32 pieces or 10 ms) name the gaps. A piece that is missing while
  one sent 3 ms later arrived goes again; with no answer for 300 ms all on its way does.
- **The pace follows the queue** (as LEDBAT, RFC 6817): the time each piece took, less the shortest of
  the last 10 to 20 seconds, is the time it waited; the shortest wait of the last 12.5 ms counts, as
  Wi-Fi's jitter delays some pieces and a queue all of them. Every 25 ms: under 1 ms 15 % faster, over 3 ms (or
  with more than 5 % lost) 30 % slower, between 64 kB/s and 60 MB/s. So a file takes what the path has left
  and gives way before the video's own bitrate control sees a queue. From the host, whose picture goes
  the same way, it is also never faster than what the measured path leaves beside the picture (a
  fifth of the path at least).
- A folder goes as its files, one after the other; each name has its way there (`Photos/2024/a.jpg`, up
  to 1000 bytes). The receiver makes each part harmless and goes only down from the download folder,
  through no link. A version that knows no folders keeps the last part.
- Its packets are marked CS1, which Wi-Fi sends after everything else (WMM background).
- Reading, sending and writing have threads of their own; the thread that reads the socket only hands
  pieces over, and drops them (they come again) when the disk cannot follow.

## Sessions

1. The client sends a Handshake (Noise IK) whose payload is its Hello plus its wall clock time (a
   replayed recording is older than the last accepted one).
2. The host checks the client's key against its paired list, picks the codec and answers with the
   second handshake message carrying the HelloAck.
3. From then on everything is sealed. The host sends nothing until the client's first sealed packet
   (a clock ping, right away) proves it holds the keys; the stream then starts with a keyframe.
   Without security (tests, `--state-dir` with no keys) Hello and HelloAck are sent plain.

A paired device's new handshake replaces its own running session. If another device's session runs,
the host answers Reject (busy) unless the Hello says to take over (bit 3 of its options, set only once
the user agreed, so that hosts that don't know the bit still take a usual Hello). A session ends with Bye or after 5 s of silence.
The host's Bye says why: ended there, taken over, unpaired, other rights, or stopped. After the last
two the client connects again, after the others it ends and says so. Clients up to 0.1.9 do not read a
Bye with a reason, so one without follows it.
What a later version adds to the options of Hello or the flags of HelloAck is ignored by a peer that
does not know it (up to 0.1.9: refused, and with it the session).
Errors that only cost packets (the network gone for a moment, a full buffer, a monitor in standby)
don't end a session: the host keeps trying and FEC or a keyframe repairs the picture. If one of the
host's pipeline threads stops anyway, the host ends the session and sends Bye, so the client never
shows a frozen picture.
