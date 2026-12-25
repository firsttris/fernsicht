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

# WebView2's debugging port. A program with administrator rights, as on
# GitHub's machines, takes it from the machine's policies only, not from the
# environment (Microsoft: "Develop secure WebView2 apps").
port=9222
flag="--remote-debugging-port=$port"
policy='HKLM\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
if net session >/dev/null 2>&1; then
    MSYS2_ARG_CONV_EXCL='*' reg add "$policy" /v fernsicht.exe /d "$flag" /f
    trap 'MSYS2_ARG_CONV_EXCL="*" reg delete "$policy" /v fernsicht.exe /f' EXIT
fi
WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="$flag" "$installed/fernsicht.exe" &
app=$!
bun packaging/windows-app-page.mjs "$port" "$screenshot"

# Closed as with the X of its window, it ends.
running() { MSYS2_ARG_CONV_EXCL='*' tasklist /FI 'IMAGENAME eq fernsicht.exe' | grep -q fernsicht.exe; }
MSYS2_ARG_CONV_EXCL='*' taskkill /IM fernsicht.exe
for _ in $(seq 20); do
    running || break
    sleep 1
done
if running; then
    echo "the app does not close" >&2
    exit 1
fi
wait "$app"

# The uninstaller copies itself away and goes on in the background.
MSYS2_ARG_CONV_EXCL='*' "$installed/uninstall.exe" /S
for _ in $(seq 30); do
    [ -e "$installed/fernsicht.exe" ] || break
    sleep 1
done
[ ! -e "$installed/fernsicht.exe" ] || { echo "still installed" >&2; exit 1; }
echo "installed, started and removed"
