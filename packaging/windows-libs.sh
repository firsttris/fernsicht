#!/usr/bin/env bash
# The libraries the Windows client needs beside Windows' own, for x86-64:
#
#   - FFmpeg (LGPL, shared; with Vulkan Video): BtbN's build. The last one of
#     a month stays available for two years, the daily ones for two weeks.
#   - SDL3 for gamepads, as its project builds it.
#   - Opus for sound, built here (there is no official DLL).
#
#   ./packaging/windows-libs.sh [prefix]    (default: target/windows-libs)
#
# Renovate raises SDL3 (and renovate-pins.yml its checksum); FFmpeg's build and
# Opus are raised by hand.
#
# Leaves <prefix>/ffmpeg (FFMPEG_DIR for the build), <prefix>/bin (the DLLs)
# and <prefix>/licenses. Runs in Git Bash on Windows, with Visual Studio's
# compiler; on Linux with mingw-w64 and
# OPUS_CMAKE_ARGS="-DCMAKE_SYSTEM_NAME=Windows -DCMAKE_C_COMPILER=x86_64-w64-mingw32-gcc
# -DOPUS_STACK_PROTECTOR=OFF -DOPUS_FORTIFY_SOURCE=OFF" (they would need libssp-0.dll).
# Needs curl and cmake. A prefix with these versions is kept.
set -euo pipefail

ffmpeg_build=autobuild-2026-11-30-12-45
ffmpeg_name=ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-shared-9.1
ffmpeg_sha256=6a8af335105d39a89a4314b03d913e5e2d37a54301ba3c88e9d4a02b04fdced7
sdl_version=3.4.22
sdl_sha256=274a51d063f1e66dc4a529af80e52e5f9de382be3f045b84f0560d76b277f417
opus_version=1.6.1
opus_sha256=bf0b97ec7a65890b8db90ef94c4d6c18de12584c3085031953a10986f5917745

cd "$(dirname "$0")/.."
prefix=${1:-target/windows-libs}
mkdir -p "$prefix"
prefix=$(cd "$prefix" && pwd)
stamp="$prefix/.built-$ffmpeg_name-$sdl_version-$opus_version"
if [ -e "$stamp" ]; then
    echo "the Windows libraries are in $prefix"
    exit 0
fi
work=target/windows-libs-build
rm -rf "$work" "${prefix:?}/ffmpeg" "${prefix:?}/bin" "${prefix:?}/licenses"
mkdir -p "$work" "$prefix/bin" "$prefix/licenses"
work=$(cd "$work" && pwd)

fetch() { # url sha256 file
    curl -fsSL --retry 3 -o "$work/$3" "$1"
    echo "$2  $work/$3" | sha256sum --check --quiet
}
github=https://github.com
fetch "$github/BtbN/FFmpeg-Builds/releases/download/$ffmpeg_build/$ffmpeg_name.zip" \
    "$ffmpeg_sha256" ffmpeg.zip
fetch "$github/libsdl-org/SDL/releases/download/release-$sdl_version/SDL3-$sdl_version-win32-x64.zip" \
    "$sdl_sha256" sdl3.zip
fetch "$github/xiph/opus/archive/refs/tags/v$opus_version.tar.gz" "$opus_sha256" opus.tar.gz

# With CMake: Git Bash has no unzip, and its tar takes no zip.
unpack() { # archive folder
    mkdir -p "$2"
    (cd "$2" && cmake -E tar xf "$1")
}

# FFmpeg's folder has the archive's name in some builds, in others none.
unpack ../ffmpeg.zip "$work/ffmpeg"
found=$(find "$work/ffmpeg" -maxdepth 2 -type d -name include | head -n 1)
mv "$(dirname "$found")" "$prefix/ffmpeg"
# Decoding needs no more than these (avformat for `--record`).
for lib in avcodec avformat avutil swresample; do
    cp "$prefix/ffmpeg/bin/$lib"-*.dll "$prefix/bin/"
done
cp "$prefix/ffmpeg/LICENSE.txt" "$prefix/licenses/FFmpeg.txt"

unpack ../sdl3.zip "$work/sdl3"
# Executable as the others: Wine loads no other DLLs.
install -m 755 "$work/sdl3/SDL3.dll" "$prefix/bin/"
cp "$work/sdl3/LICENSE.txt" "$prefix/licenses/SDL3.txt"

# The C runtime goes into the DLL: nothing to install beside it. The version
# is said here, as the archive carries no package_version file.
unpack ../opus.tar.gz "$work/opus-source"
echo "PACKAGE_VERSION=\"$opus_version\"" > "$work/opus-source/opus-$opus_version/package_version"
# shellcheck disable=SC2086 # several arguments
cmake -S "$work/opus-source/opus-$opus_version" -B "$work/opus" ${OPUS_CMAKE_ARGS:-} \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$work/opus-installed" \
    -DCMAKE_POLICY_DEFAULT_CMP0091=NEW -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded \
    -DOPUS_STATIC_RUNTIME=ON -DBUILD_SHARED_LIBS=ON -DBUILD_TESTING=OFF -DOPUS_BUILD_PROGRAMS=OFF
cmake --build "$work/opus" --config Release --parallel
cmake --install "$work/opus" --config Release
cp "$(find "$work/opus-installed/bin" -name '*opus*.dll' | head -n 1)" "$prefix/bin/opus.dll"
cp "$work/opus-source/opus-$opus_version/COPYING" "$prefix/licenses/Opus.txt"

rm -rf "$work"
touch "$stamp"
ls -l "$prefix/bin"
