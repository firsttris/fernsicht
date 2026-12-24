#!/bin/sh
# Measures what raising the GPU's clocks during sessions brings: the host's
# encode time with and without it, in turns (off, on, off, on), so that a
# change of the scene in between does not pass for a result.
#
#   scripts/measure-boost.sh HOST [SECONDS]
#
# Runs on a device paired with HOST, without a window, without input and
# without sound. Something has to move on the host's screen (a video at its
# normal size). The clocks are switched on the host, in the app under
# Einstellungen → Dieser Rechner als Host; the script says when.
# CLIENT names the client program, ARGS more options for it.
set -eu

host=${1:?usage: $0 HOST [SECONDS]}
seconds=${2:-20}
client=${CLIENT:-fernsicht-client}
command -v jq >/dev/null || { echo "$0 needs jq" >&2; exit 1; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Median and 95th percentile in ms of the numbers (µs) on stdin.
summary() {
    sort -n | awk '{ v[NR] = $1 } END {
        if (!NR) { print "no numbers"; exit 1 }
        p = int(NR * 0.95 + 0.999)
        printf "%.2f ms (95 %%: %.2f ms, %d seconds)\n", v[int((NR + 1) / 2)] / 1000, v[p] / 1000, NR
    }'
}

for run in off-1 on-1 off-2 on-2; do
    boost=${run%-*}
    printf 'On %s, switch "Hochtakten" %s, then press Enter. ' "$host" "$boost"
    read -r _
    # The lines for the app: one per second. The first ones are the start.
    # shellcheck disable=SC2086 # ARGS is a list
    "$client" "$host" --app --headless --view-only --no-audio \
        --duration "$((seconds + 3))" ${ARGS:-} >"$tmp/lines"
    # Its last words are not JSON.
    jq -rR 'fromjson? | .stagesUs.encode? // empty' "$tmp/lines" | tail -n +4 >"$tmp/run"
    printf '%s: ' "$run"
    summary <"$tmp/run"
    cat "$tmp/run" >>"$tmp/$boost"
done
for boost in off on; do
    printf 'encode, clocks raised %s: ' "$boost"
    summary <"$tmp/$boost"
done
