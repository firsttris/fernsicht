---
description: >-
  Fernsicht's test layers, from unit and property tests to fuzzing, end-to-end and real GPUs.
---

# Testing

Find the test for what you changed, and the command that runs it. The fast levels run on every push,
the long ones at night. Everything without a GPU at once: `scripts/check.sh`
([development](development.md#checks)).

```text
                ┌──────────────────────────────┐
                │ Soak (nightly, 60 s release) │  does it survive a minute of bad network?
              ┌─┴──────────────────────────────┴─┐
              │ E2E: Rust scenarios + binaries,  │  does the product work as a whole?
              │      Playwright + axe            │
            ┌─┴──────────────────────────────────┴─┐
            │ Integration: real sockets, protocol  │  do host and client follow the protocol?
            │ conformance, fake host, components   │
          ┌─┴──────────────────────────────────────┴─┐
          │ Property tests (proptest) + fuzzing      │  does it hold for *all* inputs?
        ┌─┴──────────────────────────────────────────┴─┐
        │ Unit tests in every module                   │  does the function compute correctly?
        └──────────────────────────────────────────────┘
```

## Rust

### By level

| Level | Where | Command |
|---|---|---|
| Unit | `#[cfg(test)]` in every module | `cargo test --workspace --lib` |
| Property | `crates/*/tests/properties.rs`: protocol round trips, FEC for every loss pattern in the budget, hostile input | `cargo test --workspace --test properties` |
| Integration | `crates/net/tests/udp_transport.rs`: packetizer → real UDP socket → reassembler | `cargo test -p fernsicht-net` |
| Protocol conformance | `apps/host-agent/tests/protocol.rs`: a raw UDP peer against the real host | `cargo test -p fernsicht-host-agent` |
| Client against a fake host | `apps/client/tests/fake_host.rs`: a scriptable host | `cargo test -p fernsicht-client` |
| E2E scenarios | `tests/e2e/tests/scenarios.rs`, `sessions.rs`, `congestion.rs`: host and client through a UDP proxy with loss, delay, reordering and a bottleneck | `cargo test -p fernsicht-e2e` |
| E2E binaries | `tests/e2e/tests/binaries.rs`: the shipped programs, CLI and exit codes | `cargo test -p fernsicht-e2e --test binaries` |
| Soak | `tests/e2e/tests/soak.rs`: 60 s of 1080p60 with mixed impairments | `cargo test -p fernsicht-e2e --release --test soak -- --ignored` |
| Fuzzing | `fuzz/`: parser, reassembler, FEC and decoder with libFuzzer | [`fuzz/README.md`](https://github.com/firsttris/fernsicht/blob/main/fuzz/README.md) |
| Benchmarks | `crates/net/benches/`: packetize, FEC, reassembly (criterion) | `cargo bench -p fernsicht-net` |
| Host packages | `packaging/test-host-package.sh`, in **Release**: install, start and remove on Arch, Fedora, Debian and Ubuntu | after `packaging/host-bundle.sh`: `docker run --rm -v "$PWD:/src" -w /src ubuntu:24.04 packaging/test-host-package.sh target/host-bundle` |
| Coverage | CI job `rust-test`, at least 90 % of lines | `cargo llvm-cov --workspace --ignore-filename-regex 'main\.rs$\|crates/gpu/'` |

The streaming scenarios measure time, so they run one after another within the test process
(`fernsicht_e2e::exclusive()`). Network loss and host overload (`HostStats`) are counted separately,
so a busy CI runner does not look like a network error.

### By feature

| Feature | Tests | Command |
|---|---|---|
| Security | `crates/secure`, `apps/host-agent/tests/protocol.rs`, `apps/host-agent/src/control.rs`, `tests/e2e/tests/security.rs`, `binaries.rs` (pairing, sealed traffic, replays, watch-only) | `cargo test -p fernsicht-secure` |
| Device discovery | `crates/proto`, `apps/client/src/discover.rs`, `apps/host-agent/src/tests.rs`, `crates/core/src/sysinfo.rs`, `security.rs`, `binaries.rs` | `cargo test -p fernsicht-e2e --test security` |
| Over Tailscale | `apps/host-agent/src/tailscale.rs` and `tls.rs`, `apps/client/src/reach.rs`, `security.rs`, `web/client-ui/src/routes/reach.test.tsx`; a real tailnet by hand | `cargo test -p fernsicht-e2e --test security` |
| Desktop app | `apps/desktop/tests/backend.rs` (against a real host and client), `bindings.rs` (generated TypeScript), `web/client-ui/src/app-mode.test.tsx`, `binaries.rs` (`--app`) | `cargo test --manifest-path apps/desktop/Cargo.toml` |
| Web viewer | `tests/e2e/tests/web.rs` (str0m plays the browser), `remembered_browser.rs`, `apps/host-agent/src/web/`, `http.rs`, `tls.rs`, `web/viewer/src/lib/*.test.ts`, `web/viewer/src/routes/live.test.tsx` | `cargo test -p fernsicht-e2e --test web` |
| Vulkan renderer | `crates/render/tests/vulkan.rs` (the window itself is tested by hand) | `cargo test -p fernsicht-render --features vulkan` |
| Screen to NV12 for NVENC | `crates/gpu/tests/convert.rs` (BT.709, scaling, DMA-BUF) | `cargo test -p fernsicht-gpu` |
| KMS capture | `crates/capture/src/kms.rs`; real capture [by hand](kms-capture.md) | `cargo test -p fernsicht-capture --features kms` |
| Encoder that hangs | `apps/host-agent/src/health.rs`, `tests.rs` | `cargo test -p fernsicht-host-agent --lib hung` |
| Mouse cursor | `crates/proto`, `apps/client/src/cursor.rs`, `protocol.rs`, `sessions.rs` | `cargo test -p fernsicht-e2e --test sessions` |
| Input | `crates/proto`, `crates/input`, `apps/host-agent/src/layout.rs`, `protocol.rs`, `sessions.rs` | `cargo test -p fernsicht-input --all-features` |
| Gamepad | `crates/input` (`src/gamepad.rs`, `sdl.rs`, `dualsense.rs`, `uhid.rs`, `ff.rs`, `tests/sdl.rs`, `tests/uinput.rs`), `apps/client/tests/fake_host.rs` (rumble), `web/viewer/src/lib/gamepad.test.ts` | `cargo test -p fernsicht-input --all-features` |
| Bitrate | `crates/net/src/rate.rs`, `delay.rs`, `delivery.rs`, `socket.rs` (ECN), `protocol.rs` | `cargo test -p fernsicht-net rate` |
| Audio | `crates/audio` (jitter buffer, Opus), `tests/pulse.rs`, `tests/pipewire.rs`, `sessions.rs` | `FERNSICHT_REQUIRE_OPUS=1 cargo test -p fernsicht-audio` |
| Microphone | `sessions.rs`, `crates/audio/tests/pipewire.rs` | `cargo test -p fernsicht-e2e --test sessions microphone` |
| Browser's microphone | `tests/e2e/tests/web_transfers.rs`, `crates/audio/src/voice.rs`, `web/viewer/src/routes/microphone.test.tsx` | `cargo test -p fernsicht-e2e --test web_transfers microphone` |
| Clipboard | `crates/clipboard` (with `tests/compositor.rs`), `crates/proto`, `tests/e2e/tests/clipboard.rs` | `cargo test -p fernsicht-clipboard` |
| Clipboard and files in the browser | `apps/host-agent/src/web/transfers.rs`, `web_transfers.rs`, `web/viewer/src/lib/transfer.test.ts`, `clipboard.test.ts`, `routes/shared.test.tsx`, `web/e2e/tests/viewer.spec.ts` | `cargo test -p fernsicht-e2e --test web_transfers` |
| Files | `crates/files` (with `tests/across.rs`), `tests/e2e/tests/files.rs`, `apps/client/src/drops/tests.rs` | `cargo test -p fernsicht-files`, `cargo test -p fernsicht-e2e --test files` |

### Tests that need a device or a desktop

Some tests make sound, type or need a desktop, so they run only when asked to:

| Test | Set |
|---|---|
| `crates/audio/tests/pulse.rs` | `FERNSICHT_PULSE_TEST=1` |
| `crates/audio/tests/pipewire.rs`, `wasapi.rs` (they play on the machine, `wasapi` also listens to the microphone) | `FERNSICHT_SOUND=1` |
| `crates/input/tests/uinput.rs` | `FERNSICHT_UINPUT_TEST=1` |
| Clipboard on a real compositor (headless Sway in CI, `kwin_wayland --virtual` by hand) | `FERNSICHT_WAYLAND_SOCKET`, `FERNSICHT_WAYLAND_SOCKET_2` |

`FERNSICHT_REQUIRE_VULKAN=1`, `FERNSICHT_REQUIRE_OPUS=1` and the other `FERNSICHT_REQUIRE_*`
variables turn a silent skip into a failure, as CI does.

### Windows

CI runs the client's tests on Windows (job `windows`), and job `windows-installer` installs the app,
starts it and removes it. On Linux the same tests run in Wine:

```sh
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine64 cargo test --target x86_64-pc-windows-gnu
```

Two tests of `net` fail there: Wine does not know a path's MTU and reports no refused datagram.

### GPUs

`.github/workflows/gpu.yml` runs the tests on real hardware (`gpu-amd`, `gpu-nvidia`, see
[GPU runner](gpu-runner.md)):

- **Codecs:** `crates/codec/tests/vaapi.rs`, `nvidia.rs` and `vulkan.rs`: quality, bitrate, keyframes,
  latency, H.264, HEVC and AV1, 10 bit, screen input.
- **Renderer and conversion:** `crates/render/tests/vulkan.rs` and `crates/gpu`.
- **End to end:** `tests/e2e/tests/gpu.rs` and `web_gpu.rs` send real video to a client and to a
  browser; stage latencies are in the job summary.

## Web

| Level | Where | What | Command |
|---|---|---|---|
| Unit | `web/*/src/**/*.test.ts` | Logic and formatting | `bun run test` |
| Component | `*.test.tsx` (Vitest, jsdom, Testing Library) | Views and dialogs | `bun run test` |
| Coverage | Vitest v8 | 90 % lines, functions and statements, 85 % branches | `bun run test:coverage` |
| Browser E2E | `web/e2e` (Playwright: desktop, Pixel 7 upright and sideways) | Real builds of both apps | `bun run test:e2e` |
| Accessibility | `web/e2e` (axe) | WCAG 2.1 AA, nothing "serious" or "critical", no horizontal scrolling on the phone | `bun run test:e2e` |

## What the tests have found so far

Each of these was found while building the suite and has a regression test.

<details>
<summary>The eight bugs</summary>

1. **Out-of-bounds in the reassembler** (proptest): a tampered FEC group could crash the client.
2. **Memory DoS** (cargo-fuzz): a forged `frame_len` of ~4 GB was allocated up front. Frame size,
   group size, group count and recovery share now have hard limits.
3. **Black screen after overload** (E2E): "latest frame wins" dropped compressed frames that later
   ones depend on.
4. **1 % loss was visible** (E2E): a fixed 10 % FEC was too little for small groups.
5. **Counting errors** in the loss and decode statistics.
6. **Phone layout** (Playwright): the latency overlay covered "Trennen" (disconnect).
7. **Contrast** (axe): the video placeholder had only 3.9:1.
8. **Counter overflow** (cargo-fuzz): a forged first frame ID overflowed `frames_dropped`.

</details>
