#!/usr/bin/env bash
# Smoke check (Linux under Xvfb, macOS): the built widget starts, draws its first frame, stays up, a second launch
# opens the decorator in it and leaves, and SIGTERM ends it cleanly. Uses a scratch config directory.
#
#   smoke.sh path/to/xmas-tree
set -euo pipefail

bin=$1
tmp=$(mktemp -d)
export XDG_CONFIG_HOME="$tmp" XMAS_INSTANCE=ci XMAS_TREE_TRACE=1
os=$(uname -s)
pid=

finish() {
    status=$?
    [[ -z $pid ]] || kill -KILL "$pid" 2>/dev/null || true
    echo "--- stderr"
    cat "$tmp/err" 2>/dev/null || true
    rm -rf "$tmp"
    exit $status
}
trap finish EXIT
fail() { echo "smoke: FAIL: $*" >&2; exit 1; }
alive() { kill -0 "$pid" 2>/dev/null || fail "the widget is not running ($1)"; }

# the widget's on-screen windows: "layer width height" per line
windows() {
    if [[ $os == Darwin ]]; then
        swift "$tmp/windows.swift" "$pid"
    else
        xwininfo -root -children | sed -n 's/.*("xmas-tree" "Xmas-tree") *\([0-9]*\)x\([0-9]*\)+.*/x \1 \2/p' |
            awk '$2 >= 400 && $3 >= 400'
    fi
}
cat >"$tmp/windows.swift" <<'SWIFT'
import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
for w in CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
where w[kCGWindowOwnerPID as String] as! Int == pid {
    let b = w[kCGWindowBounds as String] as! [String: Any]
    let (width, height) = (b["Width"] as! Int, b["Height"] as! Int)
    if width >= 400 && height >= 400 { print(w[kCGWindowLayer as String] as! Int, width, height) }
}
SWIFT

"$bin" 2>"$tmp/err" &
pid=$!
sleep 8
alive "after 8 s"
grep "trace: first draw" "$tmp/err" || fail "no first draw"
echo "memory: rss $(ps -o rss= -p "$pid" | tr -d ' ') kB"
echo "cpu after 8 s: $(ps -o %cpu= -p "$pid" | tr -d ' ') %"
before=$(windows)
echo "windows (layer width height): $before"
[[ $(grep -c . <<<"$before") == 1 ]] || fail "expected one window"
if [[ $os == Darwin ]]; then
    [[ $before == "-1 "* ]] || fail "the widget is not just below the normal window level"
fi

"$bin" 2>>"$tmp/err" &
second=$!
for _ in $(seq 50); do kill -0 "$second" 2>/dev/null || break; sleep 0.2; done
kill -0 "$second" 2>/dev/null && { kill -KILL "$second"; fail "the second launch did not exit"; }
wait "$second" || fail "the second launch failed"
sleep 4
alive "after a second launch"
after=$(windows)
echo "windows after a second launch: $after"
[[ $(grep -c . <<<"$after") == 2 ]] || fail "the second launch did not open the decorator"

kill -TERM "$pid"
code=0
wait "$pid" || code=$?
pid=
[[ $code == 0 ]] || fail "exit status $code after SIGTERM"
echo "smoke: ok"
