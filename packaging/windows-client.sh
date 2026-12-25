#!/usr/bin/env bash
# Puts the Windows client into a folder that runs on any Windows 10 or 11
# (x86-64): fernsicht-client.exe, the libraries it loads (windows-libs.sh)
# and their licences.
#
#   ./packaging/windows-libs.sh
#   FFMPEG_DIR=$PWD/target/windows-libs/ffmpeg RUSTFLAGS="-C target-feature=+crt-static" \
#     cargo build --release --locked -p fernsicht-client --features window,vulkan
#   ./packaging/windows-client.sh [program] [out-dir]
#
# Defaults: target/release/fernsicht-client.exe, target/fernsicht-windows.
# crt-static leaves no Visual C++ runtime to install.
set -euo pipefail

cd "$(dirname "$0")/.."
program=${1:-target/release/fernsicht-client.exe}
out=${2:-target/fernsicht-windows}
libs=target/windows-libs

[ -f "$program" ] || { echo "$program: build it first (see this script)" >&2; exit 1; }
[ -d "$libs/bin" ] || { echo "$libs: run packaging/windows-libs.sh first" >&2; exit 1; }
rm -rf "$out"
mkdir -p "$out/licenses"
cp "$program" "$out/fernsicht-client.exe"
cp "$libs"/bin/*.dll "$out/"
cp "$libs"/licenses/* "$out/licenses/"
cp LICENSE "$out/licenses/Fernsicht.txt"
cp NOTICE "$out/licenses/Fernsicht-notice.txt"
ls -l "$out"
