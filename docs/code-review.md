---
description: >-
  Open and fixed findings of the review of the whole code base: bugs, security, performance and clean-up.
---

# Code review

The findings of the review of the whole code base (2026-10-11, commit `eace1a2`) and of a
[second one](#f-second-review-2026-12-25), each with a fixed ID and a status. All bugs (A), clean-up (E)
and second-review (F) findings are fixed; [B10](#b10--the-service-unit-is-barely-hardened-the-firewall-opens-in-the-default-zone)
and [C17](#c17--glass-to-glass-ends-at-vkqueuepresentkhr) are partly fixed, some
[strategic steps](#d-strategic-steps) are open, and a few fixed findings name what they left.

Work goes from top to bottom: bugs (A), security (B), performance (C), the strategic steps (D),
clean-up (E).

**Status:** `open` · `partly fixed` · `fixed` · `wontfix` (with the reason)

## Overall

The foundation is strong: a real zero-copy path from KMS to the encoder, parsers that never panic
(proptests, fuzzing), careful unsafe code with layout tests, sound cryptography and replay window,
encoder settings tuned for latency. The review's weak spots were error paths (threads dying
silently), the control loops (bitrate, keyframes), the logic around pairing and the web PIN, and
FFmpeg's limits on the next latency step.

## A. Bugs

### A1 · A pipeline thread dies and the session stays with a frozen picture

- **Status:** fixed. Capture errors are retried and send errors that are only loss
  ridden out; a capture, encode or send thread that stops ends the session with Bye
  (`apps/host-agent/src/health.rs`). There is no client watchdog for missing video, on purpose: a
  monitor in standby legitimately sends none for a long time.

### A2 · Bitrate adaptation ratchets down and never recovers

- **Status:** fixed (`crates/net/src/rate.rs`). Steady loss that FEC hides held the rate down for
  good. It now counts as clean, occasional lost frames lower the rate gently, and a failed encoder
  change is tried again.

### A3 · Web sessions are not ended cleanly

- **Status:** fixed. The viewer closes ended and abandoned sessions and ends an interruption
  (`disconnected`) only after 10 s. The host ends a session whose browser has not connected within
  10 s or never got the HTTP answer.

### A4 · The GPU stays clocked high after `systemctl stop` or `restart`

- **Status:** fixed. SIGINT and SIGTERM end the host cleanly (a second signal at once), and the
  record of the GPU's old clock setting lives in the state directory.

### A5 · Switching to a monitor of another size distorts the picture

- **Status:** fixed. The stream size is the source frame fitted into the session's size; when
  it changes, the encoder is rebuilt and its keyframe carries the new size. No letterboxing:
  `pad_vaapi` needs FFmpeg 7.

### A6 · Session frame rate is not limited to the monitor's refresh rate

- **Status:** fixed. The frame rate is clamped to the monitor's refresh rate and HelloAck reports
  it. Still open: rates that do not divide it (60 fps from 165 Hz) alternate between 2 and 3
  vblanks; whether to round to a divisor is left for measurements (D8).

### A7 · A render error after acquiring a swapchain image loses the image

- **Status:** fixed. All work that can fail happens before the image is acquired, and acquiring
  waits at most 100 ms. Left: a failed submit after acquire (device lost) still loses the image,
  but then the renderer is broken anyway.

### A8 · Use-after-free when the client exits on Wayland

- **Status:** fixed. The shortcut lock is dropped before the window.

### A9 · Keys and mouse buttons stay pressed on the host

- **Status:** fixed. The client sends the releases before its goodbye (Bye three times, also on
  Ctrl+C and SIGTERM), gaming mode forwards releases, the host releases a button on the device that
  pressed it, and the viewer captures the pointer on a press.

### A10 · "Zu viele falsche PINs" is never shown

- **Status:** fixed. The substring "wrong PIN" matched first; error codes came with E2.

### A11 · The web viewer's mute button does nothing

- **Status:** fixed. The page now mutes the `<video>`.

### A12 · One invalid input event blocks all input of the session

- **Status:** fixed. A mouse button sent as a key was refused by the host and resent forever. The
  rules now live once (`InputEvent::validate`) and the input queue drops what they refuse.

### A13 · Overlapping FEC groups make the client allocate gigabytes

- **Status:** fixed. Groups must be shard-aligned and must not overlap, so a frame's slot holds at
  most about four times the frame.

### A14 · A failed session start locks the client out; replaced sessions get no Bye

- **Status:** fixed. A replaced client gets Bye, the handshake time is noted only after a
  successful start, and a failed start is refused with `RejectReason::Unavailable`.

### A15 · Error paths in `start_session` leak running threads

- **Status:** fixed. A guard stops and joins the started threads on an early return.

### A16 · KMS edge cases

- **Status:** fixed. A failed vblank wait paces by timer for a second, then vblank is tried again;
  `--encoder auto` prefers GPUs that drive a monitor; outputs are rescanned every 2 s.

### A17 · The Vulkan device is not matched to the decoding or encoding GPU

- **Status:** fixed. Vulkan takes the VAAPI decoder's render node or CUDA's UUID
  (`fernsicht_gpu::Prefer`); without a match, the best GPU with a warning.

### A18 · The VAAPI decoder's export cache is keyed by surface ID only

- **Status:** fixed. A new surface pool clears the decoder's exports and the renderer's imports.

### A19 · A failed DMA-BUF export shows black frames forever

- **Status:** fixed. The decoder hands out NV12 from then on (with a warning); untested, as only the
  GPU can make an export fail.

### A20 · The converter's fence is not reset after a timeout

- **Status:** fixed. `fernsicht_gpu::submit_with` is the one place that submits and waits: at most
  1 s (30 s on a CPU device), then it idles the device and resets the fence.

### A21 · A partly failed swapchain creation leaks the swapchain

- **Status:** fixed. A failed creation destroys what was built.

### A22 · Audio drift compensation is coarse; latency up to twice the documented value

- **Status:** fixed (`fernsicht_audio::drift`). Frames are stretched by a sample to steer the
  jitter buffer instead of dropping whole frames. Native PipeWire is D10.

### A23 · Gamepad mapping misses common pads

- **Status:** fixed. Without RX/RY, Z/RZ are the right stick and BRAKE/GAS the triggers. The X/Y
  swap stays `xpad`-only: only that driver reports the north button as west.

### A24 · Gamepad axis coalescing reorders and drops events

- **Status:** fixed. Only analog movement is coalesced, and only when no button event of that pad
  follows; d-pad taps stay.

### A25 · Gamepad focus policy is inconsistent

- **Status:** fixed (focus). Pads follow the window's focus. Steam's virtual pad is still not
  skipped, so it can double input; it was left for D9, which did not add it.

### A26 · A panic in the client thread leaves the window open

- **Status:** fixed. A drop guard sends `Done`.

### A27 · IPv6 cannot work

- **Status:** fixed for sessions and pairing. Discovery stays IPv4 (broadcast; v6 would need
  multicast).

### A28 · The receive-buffer warning is off by a factor of two

- **Status:** fixed. Linux reports twice the usable size; with `CAP_NET_ADMIN` the buffers are set
  past `rmem_max`.

### A29 · Receiver statistics are skewed

- **Status:** fixed. The highest frame ID only moves forward, and frames that never arrived count
  their packets as lost.

### A30 · The app polls processes and can freeze the UI

- **Status:** fixed. Versions are cached, and the old client is stopped outside the lock, off the
  main thread.

### A31 · Overlay values are mislabelled or dropped

- **Status:** fixed. The web viewer times decode and display with `requestVideoFrameCallback` and
  labels loss and codec correctly; the app's overlay shows p95, max and RTT.

### A32 · The session toolbar cannot be used with the keyboard

- **Status:** fixed. Keys go to the host only from the picture, the page and the on-screen
  keyboard; Strg+Alt+T moves to the toolbar and Esc back; menus follow the WAI-ARIA patterns.

## B. Security

The cryptography is sound (SPAKE2, Noise IK with separate keys per direction, AEAD with explicit
counters, replay window checked before decryption). The gaps were in the logic around it.

### B1 · The web PIN is also a pairing PIN; a started pairing survives `close_pairing`

- **Status:** fixed for passive listeners; the active attacker remains for D7. A browser using the
  PIN closes the window and kills any pairing begun in it. An attacker who intercepts and holds back
  the browser's request could still use the PIN: only trusted HTTPS or a PAKE in the page closes
  that. HTTPS exists since [D7](#d-strategic-steps), but plain HTTP is still served.

### B2 · The control socket trusts a "desktop user" any local user can fake

- **Status:** fixed. The desktop user is the one of logind's active session on seat0 (uid ≥ 1000);
  without one, only root and the service may use the socket.

### B3 · Weak handshake replay protection; the host streams before key confirmation

- **Status:** fixed, in part differently: nothing is sent before the client's first sealed packet,
  and each device's last handshake time is kept in `handshakes.json`. No window against the host
  clock (it would lock out clients whose clock is off). Still possible: a handshake captured
  undelivered and replayed before the device's next connection replaces a live session.

### B4 · Unauthenticated discovery answers rewrite a paired host's address

- **Status:** fixed. An address is stored only after a session with it; discovery answers are
  limited per asking address (20/s) and in total (200/s).

### B5 · Unpairing does not end a running session

- **Status:** fixed. Unpairing ends that device's session; `fernsicht-host-agent disconnect` ends
  whatever session runs.

### B6 · The web server can exhaust memory and threads of the root service

- **Status:** fixed. tiny_http is replaced by a small bounded server
  (`apps/host-agent/src/http.rs`; F17 tightened it).

### B7 · The client acts on unauthenticated packets

- **Status:** fixed. A forged reply is ignored, Reject counts only before the session, and only
  authenticated packets reset the timeout.

### B8 · Handshakes are processed without a rate limit

- **Status:** fixed. At most 10 a second per address and 100 in total; no cookie exchange needed at
  these rates.

### B9 · Anyone can use up the pairing attempts; no CSRF protection

- **Status:** fixed. A malformed message 1 costs no attempt; attempts are limited per address (3)
  and in total (10); the API checks `Host`, origin and content type, and sends CSP and frame headers.

### B10 · The service unit is barely hardened; the firewall opens in the default zone

- **Where:** `packaging/fernsicht-host-agent.service`.
- **Status:** partly fixed; the rest needs a live test as root. The unit has a
  `CapabilityBoundingSet`, `ProtectSystem=strict` and further `Protect*`/`Restrict*` lines. Still to
  try on both machines ([live test 1](handover.md#what-nobody-has-seen-live-yet)): `ProtectHome` and a
  `SystemCallFilter`. Left out on purpose (the unit's comment says why): `DeviceAllow`,
  `ProtectClock`, `ProtectKernelTunables`. The firewall rule stays in the default zone: with
  NetworkManager's defaults that is every network's zone anyway.

### B11 · The privileged install from the app

- **Status:** fixed. `pkexec` is called by path, and root unpacks a root-owned copy of the AppImage
  without running it (the runtime only as a last resort). The unit text still comes from the app; an
  own polkit action would need a policy file installed first.
  [Live test 5](handover.md#what-nobody-has-seen-live-yet) is open.

### B12 · Names chosen by the other side are used as identifiers

- **Status:** fixed. Hosts are matched by key, then address, then a unique name; names with control
  characters are refused.

### B13 · Key file handling

- **Status:** fixed. Keys are written to a new 0600 file and renamed (never through a symlink), and
  loading one takes group and other access away.

### B14 · Any local user can block the control socket

- **Status:** fixed. A caller who may not ask is refused unread, a request has 2 s in total, and
  there is no `/tmp` fallback.

## C. Performance

### C1 · Input waits for the network loop

- **Status:** fixed. Input is sent as it is pushed; resends follow the round trip (4–15 ms).

### C2 · Keyframe requests wait for the 100 ms feedback tick

- **Status:** fixed. The client asks at once (`crates/net/src/keyframe.rs`) and the host ignores
  requests a keyframe already answers. In a LAN, packets FEC cannot repair are also sent again
  (NACK, `crates/net/src/resend.rs`).

### C3 · Fixed-rate pacing adds latency on cable and paces large frames least

- **Status:** fixed. A token bucket lets 64 KiB leave at once, data goes before parity, and the
  host paces at the delivery rate the client measures (at most `--pace-mbit`, at least four times
  the bitrate).

### C4 · The FEC group layout is weak against bursts

- **Status:** fixed. One group per frame up to 512 shards; larger frames use balanced groups whose
  shards take turns on the wire.

### C5 · Every bitrate change rebuilds the hardware encoder

- **Status:** fixed. `Encoder::set_bitrate` works on the running encoder: NVENC in place (or a new
  codec context where the GPU cannot), VAAPI with a new codec context on the same GPU objects.

### C6 · NVDEC pictures go through the CPU

- **Status:** fixed. NVDEC pictures reach Vulkan on the GPU through exported CUDA memory (1080p on
  a GTX 1080: 0.30 instead of 1.12 ms); the CPU path is the fallback.

### C7 · The NVENC input path waits on the CPU twice

- **Status:** fixed. NVENC reads the buffer Vulkan writes. The Vulkan fence wait stays: a semaphore
  would save only some 10 µs.

### C8 · The VAAPI encoder imports the screen buffer anew every frame

- **Status:** fixed. The imports of the last four buffers are cached.

### C9 · About 30 DRM ioctls per frame; pointer work before the frame is handed on

- **Status:** fixed. Property IDs are looked up once, and the pointer is read after the frame is
  handed on. Not measured on a live KMS session (that needs root).

### C10 · One syscall per packet, a spinning pacer, avoidable copies

- **Status:** fixed. UDP GSO on the host (single datagrams where it fails), GRO on the client, and
  the pacer spins only the last 20 µs. The host's socket stays unconnected: it also listens.

### C11 · No DSCP/WMM or ECN marking

- **Status:** fixed. Video is marked AF41, the rest EF; the native client's video is ECT(0) and CE
  marks reach the bitrate control (D3).

### C12 · The web viewer sends input on a reliable, ordered channel

- **Status:** fixed. Mouse moves use an unordered channel without retransmits; clicks and touch stay
  on the reliable one.

### C13 · The web viewer's pointer re-renders React every frame

- **Status:** fixed. The pointer is placed through its style, outside React state.

### C14 · Pointer lock is not tuned for games

- **Status:** fixed. Raw movement and `pointerrawupdate` where the browser has them; the latter
  only over HTTPS (D7).

### C15 · Unchanged screens are encoded every refresh

- **Status:** fixed. A still screen is encoded for 0.5 s after the last change, then once a second.

### C16 · Thread priorities are weak and miss the input path

- **Status:** fixed. Hot threads get `SCHED_FIFO` 5 (else nice −10), the input path included.
  The client gets real time only with an `RLIMIT_RTPRIO`; asking rtkit is still open.

### C17 · "Glass-to-glass" ends at `vkQueuePresentKHR`

- **Where:** `apps/client`, `crates/core/src/latency.rs`, `crates/render`.
- **Problem:** the compositor and the wait for the refresh are not measured, so "show immediately"
  cannot be checked and the comparison with Sunshine is skewed.
- **Fix:** `VK_KHR_present_id` + `VK_KHR_present_wait`.
- **Status:** partly fixed: the window presents right after the submit, without waiting for the
  fence. Open: the measurement with `VK_KHR_present_wait` (the GTX 1080 has it, llvmpipe does
  not). Testing it needs a window on a real display, which is not opened without the user's OK.

### C18 · Allocations on hot paths

- **Status:** fixed. The sound and input paths use fixed and reused buffers.

### C19 · Packet size on VPN tunnels

- **Status:** fixed. Shards are sized for the route's MTU. Not tried on a live VPN.

### C20 · Clock sync without skew

- **Status:** fixed. Offset and skew are fitted over half a minute. No kernel timestamps: they are
  wall-clock only, and converting them adds its own error.

## D. Strategic steps

| ID | Step | Why | Status |
|---|---|---|---|
| D1 | **Vulkan Video** encode and decode besides FFmpeg's VAAPI and NVENC paths | One path for AMD and NVIDIA, no CUDA hop; own reference management later | done |
| D2 | NVENC `intra-refresh` and `ldkfs` | No keyframe bursts after loss on NVIDIA hosts | done |
| D3 | Delay- or ECN-based congestion control | Reacts before packets are lost | done |
| D4 | HDR and 10 bit (P010, HEVC Main10, AV1 10 bit) | HDR desktops looked washed out | 10 bit and HDR tone-mapped done; HDR displays open |
| D5 | Signal chroma siting | Colour fringes on text in browsers | done |
| D6 | Local hardware pointer in desktop mode | The pointer feels free of latency | done |
| D7 | HTTPS for the web viewer | Keyboard Lock, `pointerrawupdate`, clipboard and wake lock need a secure context | HTTPS done; a trusted certificate without the user's doing is open |
| D8 | Capture on commit; align capture to the client's refresh | 1–3 ms (plausible) | measured and set aside |
| D9 | SDL3 for gamepads | Mapping database, rumble, gyro, touchpad | done |
| D10 | Native PipeWire audio with adaptive resampling | Smaller buffers, no drift clicks | done |

What the steps left, and their limits:

- **D1:** the client's "Auto" tries Vulkan Video first; the host takes it only with
  `--encoder vulkan`, because its keyframes are larger than NVENC's (about 1.6 frames' worth on a
  GTX 1080) and intra refresh is NVENC's. No Vulkan AV1 encoding: FFmpeg 8.1's encoder adds rows
  to the picture. Needs FFmpeg 7.1. An own encoder with reference frame invalidation comes later.
- **D2:** a choice (`--smooth`, “Nach Verlusten: Flüssig”), NVENC only; keyframes stay the default
  because they repair sharp in one round trip. A bitrate change still costs an IDR frame; avoiding it
  needs `NvEncReconfigureEncoder` without FFmpeg, or D1.
- **D3:** not seen live: a router that marks (fq_codel with `ecn`, CAKE) between two of our
  machines. It is not L4S, which needs a reaction every round trip.
- **D4:** open: an HDR10 swapchain (`VK_EXT_swapchain_colorspace`, the compositor's colour
  management), HLG, mastering metadata. The web viewer stays 8 bit (HDR untested in browsers). No
  HDR desktop has been captured live ([live test 12](handover.md#what-nobody-has-seen-live-yet)).
- **D7:** the web viewer's port also speaks TLS, with the host's own certificate or
  `--web-cert`/`--web-key` ([web viewer](web-viewer.md#https)).
- **D8:** on an AMD host (KWin, 165 Hz) capturing on commit would win a median 1.1 ms, but costs
  frequent polling and a wait for the render fence. It cannot work with nvidia-drm, which has no
  vblank wait. Measure again with `crates/capture/examples/commit_lead.rs` (Measure workflow).
- **D9:** open: the DualSense's adaptive triggers, lightbar and player LEDs.

## F. Second review (2026-12-25)

A second reading of version 0.1.9: latency path, host, client, web viewer and interface; read, not
measured. Security findings were added with their fix.

| ID | Finding | Status |
|---|---|---|
| F1 | Web viewer: a second mouse button pressed while one is held was not sent | fixed: the whole `buttons` mask is compared |
| F2 | Input made while the host was away was typed into it after the reconnect | fixed: without a session nothing is queued |
| F3 | The focus filter dropped a pad's model, so PlayStation pads arrived as Xbox pads | fixed: the model passes the filter |
| F4 | VAAPI's CBR filler could make small changes cost a full frame | fixed: the filler is taken off (`crates/codec/src/filler.rs`) |
| F5 | Without vblank (NVIDIA) capture sampled by a free timer | fixed: it waits for the flip (`kms/flips.rs`); to be checked on an NVIDIA host |
| F6 | A frame waiting for retransmission was dropped when the next completed | fixed: later frames wait, up to two frame intervals |
| F7 | The first change on a still screen waited for the frame grid; sessions defaulted to 60 fps | fixed: taken at once; the default follows the client's monitor, limited by the host's |
| F8 | The delivery rate counted only frames up to 64 KiB | fixed: the first 64 KiB of every frame are measured |
| F9 | File transfers backed off later than the video | fixed: from 3 ms of queue, and only into what the picture leaves |
| F10 | FEC came on top of the bitrate on a full link | fixed: the picture gives up what FEC takes above its usual share |
| F11 | Without a usable decoder the window stayed black | fixed: the session ends with `no-decoder` |
| F12 | Sound was gone for the session after one output error | fixed: the output is reopened |
| F13 | One failed `/api/info` replaced the connect form with the demo | fixed: the page keeps the last host and says it does not answer |
| F14 | Interface: one long settings page, dark only, no version, poor on phones | fixed: tabs, light theme, version, toolbar and latency panel can be put away |
| F15 | A browser's rights were those of the moment it asked | fixed: looked up when the session starts; one's own session is never in the way |
| F16 | `Host: <name>.attacker.example` passed the DNS rebinding check | fixed: only the bare name, home and search domains, and the Tailscale name |
| F17 | One address could hold all web connections; answers had no deadline | fixed: 8 per address, 90 s per connection |
| F18 | The WebRTC thread could wait forever at a session's end | fixed |
| F19 | A PIN was used up by a request that then failed | fixed: used up when its session starts |
| F20 | `send` silently failed for files the service cannot see | fixed: the caller opens and hands over the file |
| F21 | "Stop sharing" could leave the host running (systemd 253–256) | fixed: one call per unit, and an error if one still runs |
| F22 | A goodbye had no reason, so a host update ended sessions for good | fixed: the reason is sent; a stopped host is tried again |
| F23 | A lost "cancel" left a file half received | fixed: given up after 20 s of silence |

## E. Clean code and consistency

| ID | Finding | Status |
|---|---|---|
| E1 | Files and functions too large, a leaky `Link`, duplicated statistics | fixed: split by topic, shared counting |
| E2 | Untyped contracts: hand-built JSON, errors matched by substring | fixed: serde types, `FailureCode`, TypeScript generated by ts-rs, checks at runtime in the browser |
| E3 | Duplicated Rust code; shaders compiled at runtime | fixed: shared helpers, shaders compile in build scripts (`fernsicht-shader`) |
| E4 | Duplicated frontend code | fixed: shared parts in `@fernsicht/ui` |
| E5 | Stale comments and descriptions | fixed |
| E6 | Docs disagreed with the code | fixed |
| E7 | Dead UI and code | fixed: removed; paired devices can be removed in the settings |
| E8 | German terminal output, missing `--help` texts | fixed: terminal output is English, the interface stays German |
| E9 | Unknown flag bits handled unevenly; FEC settings unvalidated | fixed: every packet kind refuses unknown bits; `Packetizer::new` validates |
| E10 | CI: unpinned actions, redundant runs, unchecked `appimagetool` | fixed: pinned (the owner's reusable workflows stay on `@v1`), `contents: read`, only the affected jobs; `scripts/check.sh` runs them locally |
| E11 | Old dependencies, MSRV unchecked, no JS linter | fixed: updated, MSRV checked in CI, Biome |
| E12 | Inconsistent names | fixed: `fernsicht-host-agent.service`, the app's UI in `web/client-ui`, Super key |
| E13 | Classes in the web viewer | fixed: pure steps and closures |
