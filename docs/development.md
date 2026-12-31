---
description: >-
  Build Fernsicht: dev container, feature flags, checks, screenshots, documentation and releases.
---

# Development

Build Fernsicht from source, run it without installing, check changes and make a release.
Testing has its own page: [testing](testing.md).

## Requirements

- Rust, in the release `rust-toolchain.toml` names (rustup installs it; Renovate raises it).
- [Bun](https://bun.com), in the version of `packageManager` in `package.json`, for the web parts
  and the app. The dev container brings it.
- For hardware video: FFmpeg and libva development headers (`vaapi`), the NVIDIA driver at runtime
  (`nvidia`, CUDA is loaded dynamically).
- For the app: WebKitGTK (Tauri).

On **Bazzite** (or any immutable Fedora) everything lives in a Distrobox:

```sh
dev/setup.sh            # builds the dev container and creates the box
dev/setup.sh --nvidia   # the variant with NVIDIA's libraries
dev/gpu-check.sh        # what the GPU can do; tests hardware encode and decode
```

## Build and run from source

```sh
cargo build --release

# Host, the first time with --pair: shows a PIN for pairing
./target/release/fernsicht-host-agent --pair

# Client (second terminal or second computer): find hosts in the network …
./target/release/fernsicht-client discover
# … pair once (name from discover, or an address) …
./target/release/fernsicht-client pair <host> <PIN>
# … then connect by name or address
./target/release/fernsicht-client <host-name> --fps 60
# with 1 % artificial packet loss
./target/release/fernsicht-client <host-name> --loss 0.01 --duration 10
```

Without features this runs a test pattern and a synthetic codec, so it works on any machine.
With the real screen and hardware video:

```sh
# AMD/Intel: real video from the monitor (as root, see KMS capture)
cargo build --release -p fernsicht-host-agent --features vaapi,kms
sudo ./target/release/fernsicht-host-agent --capture kms --encoder vaapi
cargo build --release -p fernsicht-client --features vaapi,window
./target/release/fernsicht-client <host-name>   # window, Ctrl+Alt+Shift+Q quits
# no window, video into a file (ffplay -framerate 60 ~/test.h264)
./target/release/fernsicht-client <host-name> --headless --codec h264 --record ~/test.h264

# NVIDIA: client with NVDEC, host with NVENC
cargo build --release -p fernsicht-client --features nvidia,window
cargo build --release -p fernsicht-host-agent --features nvidia,kms
sudo ./target/release/fernsicht-host-agent --capture kms --encoder nvenc
```

See [KMS capture](kms-capture.md), [build features](modules.md#build-features) and the
[command line](command-line.md).

### The app

```sh
bun install && bun run --filter @fernsicht/client-ui build
cargo build --release -p fernsicht-client --features vaapi,window   # the stream window
cargo build --release --manifest-path apps/desktop/Cargo.toml        # the app
FERNSICHT_CLIENT=target/release/fernsicht-client apps/desktop/target/release/fernsicht
```

The app looks for the client next to itself, then in the `PATH`. Until it is installed,
`FERNSICHT_CLIENT` shows it the way.

### The app and its client on Windows

In Git Bash, with Rust (MSVC), Visual Studio's C++ tools, CMake, LLVM (for bindgen) and Bun:

```sh
./packaging/windows-installer.sh        # target/windows-installer/Fernsicht-<version>-x64-setup.exe
./packaging/test-windows-installer.sh   # installs it, starts the app, removes it
```

CI does both (**Windows · app and installer**) and keeps the artifact `windows-installer`, with a
picture of the app; releases carry the installer.

The client alone:

```sh
./packaging/windows-libs.sh      # FFmpeg, SDL3 and Opus into target/windows-libs
FFMPEG_DIR=$(cygpath -m "$PWD/target/windows-libs/ffmpeg") RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --release -p fernsicht-client --features window,vulkan
```

It needs the libraries in `target/windows-libs/bin` next to it or in the `PATH`.

On Linux the crates also compile for Windows with mingw-w64 (`--target x86_64-pc-windows-gnu`), and
most tests run in Wine ([testing](testing.md#rust)); that finds most mistakes before CI does. The app
compiles but does not run there: Wine has no WebView2.

### The interfaces in a browser

With demo data, no host needed:

```sh
bun install
bun run dev:client   # the app's interface on http://localhost:1420
bun run dev:viewer   # the web viewer on http://localhost:5174 (demo; the real one is served by the host)
```

### Installing a local build

```sh
./packaging/build.sh
./packaging/install-app.sh            # Fernsicht in the start menu
sudo ./packaging/install-host.sh      # only on computers you want to control
fernsicht-host-agent pair             # a PIN for a new device
fernsicht-host-agent status           # connection, paired devices
```

More in [installation](installation.md).

## Checks

Before pushing, run everything CI checks without a GPU:

```sh
scripts/check.sh           # --quick leaves out the end-to-end and browser tests
```

CI runs on pushes to `main` and `ccr-*` and on pull requests; changes to documentation alone skip it.
Nightly it adds 15 minutes of fuzzing per target and the soak test. The GPU tests run on a
self-hosted runner ([GPU runner](gpu-runner.md)).

<details>
<summary>The main checks one by one</summary>

```sh
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
bun install && bun run check && bun run typecheck && bun run test
bun run test:coverage && bun run test:e2e
bun run --filter @fernsicht/client-ui build     # the app needs the built UI
cd apps/desktop && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
shellcheck packaging/*.sh scripts/*.sh dev/*.sh dev/runner/*.sh
```

</details>

## Screenshots

Playwright makes the pictures in the README and these docs from the app's interface and the web
viewer with demo data:

```sh
bun run screenshots
```

This writes `docs/screenshot-*.png`, the README banner and the social preview image
(`scripts/screenshots.sh`, ports 4311 and 4312). The **Screenshots** workflow (“Update screenshots”)
does the same in GitHub Actions and commits changed images.

## Documentation

These pages are built from `docs/` by `website/` (Astro Starlight with
[`@speicherstadt/docs`](https://github.com/Speicherstadt/bausteine/tree/main/packages/docs)). The
**Docs** workflow publishes them on GitHub Pages on every push to `main`; in pull requests it only
builds and checks.

- A new page needs a `description:` in its front matter and an entry in `website/src/nav.ts`.
- The start page (`index.md`) and the overview (`overview.md`) also exist in German (`docs/de/`);
  change both together.

```sh
cd website
bun install
bun run dev                              # preview, http://localhost:4321/fernsicht/
bun run build && bun run check:dist      # what CI checks: links, anchors, descriptions
```

## Releases

In GitHub Actions, run **Bump version**: it raises the version and sets the tag. **Release** then
builds and publishes:

- the AppImage, built on Ubuntu 24.04, so it starts on systems with that glibc or newer;
- the Windows installer;
- the host alone, for computers without the app: `fernsicht-host-<version>-x86_64.tar.gz`, a `.deb`,
  an `.rpm`, `install.sh` and `SHA256SUMS` (`curl … | sudo sh` uses the last two).

Before publishing it installs the host packages on Arch, Fedora, Debian and Ubuntu. If `main`'s CI
already passed for the commit before the release commit, it skips its own CI run.

To build the AppImage locally, run `./packaging/appimage.sh` in the dev container; it uses the
container's FFmpeg, and building SDL3 needs cmake and the libudev headers.

<details>
<summary>What the packages carry</summary>

- An FFmpeg of their own (`packaging/ffmpeg.sh`: 9.1, shared libraries with only what Fernsicht
  uses, LGPL, about 5 MB; pinned sources, cached).
- In the AppImage, an SDL3 for gamepads (`packaging/sdl3.sh`: joystick, gamepad and sensor parts
  only, about 3 MB).
- The AppImage catalog ([appimage.github.io](https://appimage.github.io/)) takes description,
  screenshots and links from `packaging/appimage/Fernsicht.appdata.xml`: update it along with the
  README's intro.
- The host archive: see `packaging/host-bundle.sh`.

</details>

New releases of FFmpeg, its Vulkan and NVENC headers, SDL3 and the dev image's Fedora arrive as
Renovate pull requests (`.github/renovate.json5`, each says what to check). For the tarballs,
`renovate-pins.yml` sets the sha256 and, for FFmpeg, starts **Release** on the branch to build it.

## Tips

Drops on keyframes (`RcvbufErrors` in `/proc/net/snmp`) mean the UDP buffers are too small. The host
service sets 4 MiB itself (as root it may exceed the system's limit). For the client, and a host run
without root, raise the limit:

```sh
sudo sysctl -w net.core.rmem_max=8388608 net.core.wmem_max=8388608
```

## Code style and rules

The rules for working on the project are in
[`CLAUDE.md`](https://github.com/firsttris/fernsicht/blob/main/CLAUDE.md). Open live tests are in the
[handover notes](handover.md), open review findings in the [code review](code-review.md).
