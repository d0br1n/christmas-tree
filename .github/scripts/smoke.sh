#!/usr/bin/env bash
# Smoke check (Linux under Xvfb, macOS): the built widget starts, draws its first frame, stays up, a second launch
# opens the decorator in it and leaves, and SIGTERM ends it cleanly. Uses a scratch config directory.
#
#   smoke.sh path/to/xmas-tree
#
# For the packaging tests: XMAS_SMOKE_SHOT is a command run while the widget and the decorator are both open;
# XMAS_SMOKE_EXEC is the Exec= value "Start at login" must write.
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
# a cold start can be slow (an AppImage in a container): wait for the first frame, then let it settle
for _ in $(seq 150); do grep -q "trace: first draw" "$tmp/err" && break; sleep 0.2; done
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
[[ -z ${XMAS_SMOKE_SHOT:-} ]] || "$XMAS_SMOKE_SHOT"

if [[ $os == Linux ]]; then
    # "Start at login" from the right-click menu writes the autostart entry, and takes it away again
    entry="$XDG_CONFIG_HOME/autostart/xmas-tree.desktop"
    toggle_login() {
        read -r wx wy < <(xwininfo -root -children |
            sed -n 's/.*("xmas-tree" "Xmas-tree") *800x833+\(-\?[0-9]*\)+\(-\?[0-9]*\).*/\1 \2/p' | head -1)
        xdotool mousemove $((wx + 40)) $((wy + 40)) click 3
        sleep 1
        xdotool key Down Down Down Down Return
        sleep 1
    }
    # start afresh, without the decorator over the widget
    kill -TERM "$pid"
    wait "$pid" || fail "exit status after SIGTERM with the decorator open"
    "$bin" 2>>"$tmp/err" &
    pid=$!
    sleep 4
    [[ ! -e $entry ]] || fail "start at login is on without being chosen"
    toggle_login
    [[ -f $entry ]] || fail "the menu did not write the autostart entry"
    grep -q "^Exec=.*xmas-tree" "$entry" || fail "the entry does not start the widget"
    cat "$entry"
    [[ -z ${XMAS_SMOKE_EXEC:-} ]] || grep -qxF "Exec=$XMAS_SMOKE_EXEC" "$entry" || fail "Exec is not $XMAS_SMOKE_EXEC"
    toggle_login
    [[ ! -e $entry ]] || fail "the menu did not remove the autostart entry"
    echo "start at login: on and off from the menu"
fi

kill -TERM "$pid"
code=0
wait "$pid" || code=$?
pid=
[[ $code == 0 ]] || fail "exit status $code after SIGTERM"

if [[ $os == Darwin && $bin != *.app/Contents/MacOS/* ]]; then
    # Finder and Launchpad "open" an app that is already running: no second process, the running one is asked instead.
    # That takes an app bundle, so the binary is put into a bare one.
    app="$tmp/XmasSmoke.app"
    mkdir -p "$app/Contents/MacOS"
    cp "$bin" "$app/Contents/MacOS/xmas-tree"
    cat >"$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
    <key>CFBundleExecutable</key><string>xmas-tree</string>
    <key>CFBundleIdentifier</key><string>io.github.xmastree.Desklet.smoke</string>
    <key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
PLIST
    open --env XDG_CONFIG_HOME="$XDG_CONFIG_HOME" --env XMAS_INSTANCE=ci --env XMAS_TREE_TRACE=1 --stderr "$tmp/err" "$app"
    for _ in $(seq 50); do pid=$(pgrep -f XmasSmoke.app/Contents/MacOS/xmas-tree || true); [[ -z $pid ]] || break; sleep 0.2; done
    [[ -n $pid ]] || fail "the app bundle did not start"
    sleep 8
    [[ $(windows | grep -c .) == 1 ]] || fail "the app bundle: expected one window"
    open "$app"
    sleep 4
    echo "windows after opening the running app again: $(windows)"
    [[ $(windows | grep -c .) == 2 ]] || fail "opening the running app again did not open the decorator"
    [[ $(pgrep -f XmasSmoke.app/Contents/MacOS/xmas-tree) == "$pid" ]] || fail "a second process was started"
    kill -TERM "$pid"
    for _ in $(seq 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.2; done
    pid=
    echo "reopen: the decorator opened"
fi
echo "smoke: ok"
