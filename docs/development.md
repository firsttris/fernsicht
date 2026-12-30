---
description: >-
  Build Fernsicht: dev container, feature flags, checks, screenshots, documentation and releases.
---

# Development

How to build Fernsicht from source, run it without installing, check changes and make a release.
Testing is described in detail on its own page: [testing](testing.md).

## Requirements

- Rust in the release `rust-toolchain.toml` names (rustup installs it by itself; Renovate raises it)
  and, for the web parts and the app, [Bun](https://bun.com) in the version of
  `packageManager` in `package.json` (package manager, script runner, Vite, Playwright's runner).
  The dev container brings it.
- For hardware video: FFmpeg and libva development headers (`vaapi`), the NVIDIA driver at runtime
  (`nvidia`, CUDA is loaded dynamically).
- For the app: WebKitGTK (Tauri).

On **Bazzite** (or any immutable Fedora) everything lives in a Distrobox container:
`dev/setup.sh` builds the dev container and creates the box, `dev/setup.sh --nvidia` the variant with
NVIDIA's libraries. `dev/gpu-check.sh` shows what the GPU can do and tests hardware encode and decode.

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

Without features this runs the test pattern and the synthetic codec, so it works on any machine.
With real screen and hardware video:

```sh
# AMD/Intel: real video from the monitor (as root, see KMS capture)
cargo build --release -p fernsicht-host-agent --features vaapi,kms
sudo ./target/release/fernsicht-host-agent --capture kms --encoder vaapi
cargo build --release -p fernsicht-client --features vaapi,window
./target/release/fernsicht-client <host-name>   # window, Ctrl+Alt+Shift+Q quits
# no window, video into a file (ffplay -framerate 60 ~/test.h264)
./target/release/fernsicht-client <host-name> --headless --record ~/test.h264

# NVIDIA: client with NVDEC, host with NVENC
cargo build --release -p fernsicht-client --features nvidia,window
cargo build --release -p fernsicht-host-agent --features nvidia,kms
sudo ./target/release/fernsicht-host-agent --capture kms --encoder nvenc
```

Each feature is listed in [modules](modules.md#build-features); all options are on the
[command line](command-line.md) page.

### The app

```sh
bun install && bun run --filter @fernsicht/client-ui build
cargo build --release -p fernsicht-client --features vaapi,window   # the stream window
cargo build --release --manifest-path apps/desktop/Cargo.toml        # the app
FERNSICHT_CLIENT=target/release/fernsicht-client apps/desktop/target/release/fernsicht
```

The app looks for the client next to itself, then in the `PATH`. `FERNSICHT_CLIENT` shows it the way
as long as nothing is installed.

### The app and its client on Windows

In Git Bash, with Rust (MSVC), Visual Studio's C++ tools, CMake, LLVM (for bindgen) and Bun:

```sh
./packaging/windows-installer.sh        # target/windows-installer/Fernsicht-<version>-x64-setup.exe
./packaging/test-windows-installer.sh   # installs it, starts the app, removes it
```

CI does both (**Windows · app and installer**) and keeps the installer, with a picture of the app,
as the artifact `windows-installer`; releases carry it. The client alone:

```sh
./packaging/windows-libs.sh      # FFmpeg, SDL3 and Opus into target/windows-libs
FFMPEG_DIR=$(cygpath -m "$PWD/target/windows-libs/ffmpeg") RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --release -p fernsicht-client --features window,vulkan
```

It needs the libraries in `target/windows-libs/bin` next to it or in the `PATH`.

On Linux the crates compile for Windows with mingw-w64 (`--target x86_64-pc-windows-gnu`), and most
of their tests run in Wine ([testing](testing.md#rust)). The app compiles there, too, but does not run: Wine has no WebView2. That finds most mistakes before CI does.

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

See [installation](installation.md) for the details.

## Checks

What CI runs without a GPU, to run before pushing; `scripts/check.sh` runs all of it (`--quick`
leaves out the end-to-end and browser tests):

```sh
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
bun install && bun run check && bun run typecheck && bun run test
bun run test:coverage && bun run test:e2e
bun run --filter @fernsicht/client-ui build     # the app needs the built UI
cd apps/desktop && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
shellcheck packaging/*.sh scripts/*.sh
```

CI runs on every push; nightly it adds 15 minutes of fuzzing per target and the soak test. The GPU
tests run on a self-hosted runner ([GPU runner](gpu-runner.md)).

## Screenshots

The screenshots in the README and these docs are made by Playwright from the app's interface and the
web viewer with demo data:

```sh
bun run screenshots
```

`scripts/screenshots.sh` builds both, serves them on ports 4311 and 4312 and runs
`web/e2e/screenshots.mjs`, which writes `docs/screenshot-*.png`, the README banner and the social
preview image. The **Screenshots** workflow does the same in GitHub Actions and commits changed
images.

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

The **Bump version** workflow in GitHub Actions raises the version and sets the tag; **Release** then
builds the AppImage and publishes it. It builds on Ubuntu 24.04, so the AppImage starts on systems with
that glibc or newer, and carries an FFmpeg of its own (`packaging/ffmpeg.sh`: 9.1, shared libraries
with only the decoders, encoders, hardware paths and the filter Fernsicht uses, LGPL, about 5 MB;
pinned sources, built once per version and cached), and an SDL3 for gamepads (`packaging/sdl3.sh`:
only the joystick, gamepad and sensor parts, about 3 MB, cached the same way). Locally
`./packaging/appimage.sh` builds the AppImage in the dev container, against its FFmpeg; building SDL3
there needs cmake and the libudev headers. New releases of FFmpeg, its Vulkan and NVENC headers,
SDL3 and the dev image's Fedora come as Renovate pull requests (`.github/renovate.json5`, each with
what to check); `renovate-pins.yml` sets the tarballs' sha256 and starts **Release** on the branch
to build FFmpeg.

The AppImage carries `packaging/appimage/Fernsicht.appdata.xml` as
`usr/share/metainfo/Fernsicht.appdata.xml`. `appimage.sh` puts it into the AppDir after Tauri's
bundler and packs it with `--no-appstream`: the bundler's appimagetool would check it with
`appstreamcli` and fail the build on a warning (the file is named after the desktop entry, as the
catalog wants, not after the component's id). The AppImage catalog
([appimage.github.io](https://appimage.github.io/)) takes its description, screenshots and links from
there, so update it along with the README's intro.

The same build of the host goes into the release a second time, alone, for servers and other
computers without the app (`packaging/host-bundle.sh`): `fernsicht-host-<version>-x86_64.tar.gz`
with its FFmpeg beside it (found through its RPATH, `$ORIGIN/../lib`), the web viewer, the unit and
`packaging/install.sh`; from the same files a `.deb` and an `.rpm` (nfpm, `packaging/nfpm.yaml`, its
scripts `packaging/package-*.sh`); and `install.sh` and `SHA256SUMS` on their own, which
`curl … | sudo sh` uses. **Release** then installs them on Arch, Fedora, Debian and Ubuntu in
containers (`packaging/test-host-package.sh`) before it publishes anything.

The release commit changes only version numbers, so when `main`'s CI already passed for the commit
before it, **Release** skips its own run of the CI and goes straight to the build.

## Tips

Drops on keyframes (`RcvbufErrors` in `/proc/net/snmp`) mean the UDP buffers are too small. The host
service sets 4 MiB itself (as root it may exceed the system's limit); for the client, and a host run
without root, raise the limit:

```sh
sudo sysctl -w net.core.rmem_max=8388608 net.core.wmem_max=8388608
```

## Code style and rules

The rules for working on the project are in
[`CLAUDE.md`](https://github.com/firsttris/fernsicht/blob/main/CLAUDE.md): functional rather than
object-oriented code (pure functions, data in and data out, no classes in TypeScript, traits only for
swappable backends), files split by domain, no allocations or syscalls on per-frame paths without a
reason, and tests, docs and README updated with every change. The state of the open live tests is in
the [handover notes](handover.md); the open review findings are in the [code review](code-review.md).
