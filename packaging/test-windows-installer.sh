#!/usr/bin/env bash
# Tries the Windows installer as a user would, in Git Bash on Windows (CI, or
# a machine without Fernsicht: it removes what it installed): installs it
# silently, starts the stream window's program with nothing but its own
# folder, starts the app and looks at its page (windows-app-page.mjs), and
# removes it again.
#
#   ./packaging/test-windows-installer.sh [screenshot.png]
set -euo pipefail

cd "$(dirname "$0")/.."
screenshot=${1:-target/windows-app.png}
installer=$(ls target/windows-installer/Fernsicht-*-setup.exe)
installed="$(cygpath "$LOCALAPPDATA")/Fernsicht"
[ ! -e "$installed" ] || { echo "$installed is there already" >&2; exit 1; }

# MSYS would take /S for a path.
MSYS2_ARG_CONV_EXCL='*' "$installer" /S
ls -l "$installed" "$installed/licenses"

env -i SYSTEMROOT="$SYSTEMROOT" "$installed/fernsicht-client.exe" --version
for lib in SDL3 opus; do
    [ -f "$installed/$lib.dll" ] || { echo "$lib.dll is missing" >&2; exit 1; }
done

port=9222
WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=$port" "$installed/fernsicht.exe" &
app=$!
trap 'kill "$app" 2>/dev/null || true' EXIT
bun packaging/windows-app-page.mjs "$port" "$screenshot"
kill "$app"
wait "$app" 2>/dev/null || true
trap - EXIT

# The uninstaller copies itself away and goes on in the background.
MSYS2_ARG_CONV_EXCL='*' "$installed/uninstall.exe" /S
for _ in $(seq 30); do
    [ -e "$installed/fernsicht.exe" ] || break
    sleep 1
done
[ ! -e "$installed/fernsicht.exe" ] || { echo "still installed" >&2; exit 1; }
echo "installed, started and removed"
