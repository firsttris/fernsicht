#!/usr/bin/env bash
# Builds the installer for Windows 10 and 11 (x86-64): the app, the stream
# window (fernsicht-client.exe), the libraries it loads (windows-libs.sh) and
# their licences. It installs for the user, without administrator rights.
# There is no host for Windows, so it carries neither the host nor the web
# viewer (apps/desktop/tauri.windows.conf.json).
#
#   ./packaging/windows-installer.sh    → target/windows-installer/
#
# Runs in Git Bash on Windows with Rust (MSVC), Visual Studio's C++ tools,
# CMake, LLVM (for bindgen) and Bun. packaging/test-windows-installer.sh
# tries the result.
set -euo pipefail

cd "$(dirname "$0")/.."
./packaging/windows-libs.sh
FFMPEG_DIR=$(cygpath -m "$PWD/target/windows-libs/ffmpeg")
export FFMPEG_DIR
# crt-static leaves no Visual C++ runtime to install.
export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+crt-static"

bun install --frozen-lockfile
cargo build --release --locked -p fernsicht-client --features window,vulkan
# Tauri takes extra programs as "sidecars", named with the target triple.
triple=$(rustc -vV | sed -n 's/^host: //p')
mkdir -p apps/desktop/binaries
cp target/release/fernsicht-client.exe "apps/desktop/binaries/fernsicht-client-$triple.exe"

bundles=apps/desktop/target/release/bundle/nsis
rm -rf "$bundles"
(cd apps/desktop && bunx tauri build --bundles nsis)

version=$(sed -n 's/^version = "\(.*\)"/\1/p' apps/desktop/Cargo.toml | head -1)
out=target/windows-installer
rm -rf "$out"
mkdir -p "$out"
mv "$bundles"/*-setup.exe "$out/Fernsicht-$version-x64-setup.exe"
ls -l "$out"
