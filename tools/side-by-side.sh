#!/usr/bin/env bash
# Run two copies of the desklet next to each other on screen, to compare frame rates by eye: the LEFT one draws all 20
# frames a second, the RIGHT one only every DIV_RIGHT-th (XMAS_FPS_DIV), so 20 / DIV_RIGHT frames a second. Both run at
# the same animation speed (the frame index is the wall clock's); only the smoothness differs.
#
# Usage: tools/side-by-side.sh [DIV_RIGHT]      (1..8, default 2, i.e. 20 against 10 frames a second)
#
# The copies are two instances of the release binary (build it first: cargo build --release -p app), each with its own
# GApplication id (XMAS_INSTANCE) and its own scratch config dir with only a position: left at x=100, right at
# x=1000, both at y=120 (the app keeps the windows on the screen), no spin. The real save file is not touched. The
# script refuses to start while any xmas-tree is running, prints the PIDs, and on Enter or Ctrl-C stops exactly those
# two PIDs and removes the scratch dirs.
set -euo pipefail
export LC_ALL=C

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bin="$here/../desklet/target/release/xmas-tree"
div=${1:-2}
[[ $div =~ ^[1-8]$ ]] || { echo "DIV_RIGHT must be a whole number from 1 to 8 (got '$div')" >&2; exit 2; }

if pgrep -x xmas-tree >/dev/null; then
    echo "an xmas-tree is already running (pid $(pgrep -x xmas-tree | tr '\n' ' ')); stop it first" >&2
    exit 1
fi
[[ -x $bin ]] || { echo "no binary at $bin (cargo build --release -p app)" >&2; exit 1; }

root="${TMPDIR:-/tmp}/xmas-side-by-side"
rm -rf "$root"
for side in left right; do
    mkdir -p "$root/$side/xmas-tree"
done
printf '{"app":{"x":100,"y":120}}\n' >"$root/left/xmas-tree/tree.json"
printf '{"app":{"x":1000,"y":120}}\n' >"$root/right/xmas-tree/tree.json"

pids=()
cleanup() {
    trap - EXIT INT TERM
    for pid in "${pids[@]}"; do
        kill "$pid" 2>/dev/null || true
    done
    for pid in "${pids[@]}"; do
        wait "$pid" 2>/dev/null || true
    done
    rm -rf "$root"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

XDG_CONFIG_HOME="$root/left" XMAS_INSTANCE=left XMAS_SPIN=0 "$bin" &
pids+=($!)
XDG_CONFIG_HOME="$root/right" XMAS_INSTANCE=right XMAS_SPIN=0 XMAS_FPS_DIV="$div" "$bin" &
pids+=($!)

echo "LEFT  (x=100,  20 frames/s)           pid ${pids[0]}"
echo "RIGHT (x=1000, $(awk -v d="$div" 'BEGIN { printf "%g", 20 / d }') frames/s, XMAS_FPS_DIV=$div)  pid ${pids[1]}"
echo "Press Enter or Ctrl-C to stop both."
read -r || true
