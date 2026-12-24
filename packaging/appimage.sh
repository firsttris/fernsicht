#!/bin/sh
# Builds Fernsicht.AppImage: the app, the stream window (fernsicht-client),
# the host (fernsicht-host-agent) and the web viewer in one file. The app
# installs the host from it as a system service ("Diesen Rechner freigeben").
# Runs in the distrobox; started on the host, it enters the box by itself.
#
#   ./packaging/appimage.sh    → apps/desktop/target/release/bundle/appimage/
set -eu

cd "$(dirname "$0")/.."
if [ ! -e /run/.containerenv ] && command -v distrobox >/dev/null 2>&1; then
    exec distrobox enter fernsicht -- sh -c "cd '$PWD' && ./packaging/appimage.sh"
fi

bun install --frozen-lockfile
# SDL3 for the client's gamepads, loaded at runtime, so the bundler does not
# see it (packaging/sdl3.sh; a prefix already built is kept).
./packaging/sdl3.sh target/sdl3
cargo build --release --locked -p fernsicht-host-agent --features vaapi,kms,nvidia,vulkan
cargo build --release --locked -p fernsicht-client --features vaapi,nvidia,vulkan,window

# Tauri takes extra programs as "sidecars", named with the target triple.
triple=$(rustc -vV | sed -n 's/^host: //p')
mkdir -p apps/desktop/binaries
for bin in fernsicht-client fernsicht-host-agent; do
    cp "target/release/$bin" "apps/desktop/binaries/$bin-$triple"
done

cd apps/desktop
bunx tauri build --bundles appimage

# The GPU stack stays the system's: a bundled libva looks for drivers where
# the build machine has them and may be older than the installed Mesa or
# NVIDIA driver, and hardware video would fail; the Vulkan loader must find
# the system's drivers too. The bundler takes them along, so they are taken
# out of its AppDir and the image is packed again.
appdir=target/release/bundle/appimage/Fernsicht.AppDir
for lib in libva.so libva-drm.so libva-x11.so libva-wayland.so libdrm.so libdrm_ \
    libvdpau.so libvulkan.so libgbm.so libEGL.so libGL.so libGLX.so libcuda.so libnvidia; do
    rm -f "$appdir/usr/lib/$lib"*
done
# The FFmpeg the programs were built against must be in the image (the
# release builds its own: packaging/ffmpeg.sh).
for bin in fernsicht-client fernsicht-host-agent; do
    for lib in $(readelf -d "../../target/release/$bin" |
        sed -n 's/.*(NEEDED).*\[\(libav[a-z]*\.so\.[0-9]*\)\]/\1/p'); do
        if [ ! -e "$appdir/usr/lib/$lib" ]; then
            echo "$lib ($bin) is not in the AppImage" >&2
            exit 1
        fi
    done
done

# SDL3 goes next to them: the client looks for it in ../lib beside itself
# first (crates/input/src/sdl.rs).
cp -L ../../target/sdl3/lib/libSDL3.so.0 "$appdir/usr/lib/"

# The AppImage catalog's metadata, named after the desktop entry as the
# catalog wants it. Only now, not through Tauri's bundler: its appimagetool
# runs appstreamcli, where there is one, and stops at the warning that the
# name is not the component's id (or that a link did not answer).
install -Dm644 ../../packaging/appimage/Fernsicht.appdata.xml \
    "$appdir/usr/share/metainfo/Fernsicht.appdata.xml"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=target/release/bundle/appimage/Fernsicht-$version-x86_64.AppImage
# appimagetool, a fixed release, checked against the digest GitHub publishes
# for it: what packs the release must not change under us.
tool_version=1.9.1
tool_sha256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
tool=../../target/tools/appimagetool-$tool_version
if ! echo "$tool_sha256  $tool" | sha256sum --check --quiet --status 2>/dev/null; then
    mkdir -p ../../target/tools
    curl -fsSL -o "$tool.part" \
        "https://github.com/AppImage/appimagetool/releases/download/$tool_version/appimagetool-x86_64.AppImage"
    echo "$tool_sha256  $tool.part" | sha256sum --check --quiet
    mv "$tool.part" "$tool"
    chmod +x "$tool"
fi
ARCH=x86_64 "$tool" --appimage-extract-and-run --no-appstream "$appdir" "$out"
rm -f target/release/bundle/appimage/Fernsicht_*.AppImage
ls -l "$out"
