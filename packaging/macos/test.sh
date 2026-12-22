#!/usr/bin/env bash
# Test the disk image on a Mac of its arch that has not installed any GTK: the app must run from /Applications with
# nothing but what it carries and what macOS has. On CI (GITHUB_ACTIONS=true) Homebrew is moved aside for the run and put
# back. Writes screenshots to shots/.
#
#   packaging/macos/test.sh [path/to/xmas-tree-...dmg]
#
# Only system tools (bash 3.2, swiftc from the Command Line Tools or Xcode).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
arch=$(uname -m)
name=macos-$arch
dmg=${1:-$(ls "$root"/dist/xmas-tree-*-macos-"$arch".dmg | head -1)}
shots=${SHOTS:-$root/shots}
app="/Applications/Xmas Tree.app"
agent="$HOME/Library/LaunchAgents/io.github.xmastree.Desklet.plist"
tmp=$(mktemp -d /tmp/xmas-test.XXXXXX)
mkdir -p "$shots"
pid=
mnt=
hidden=
first_click="NOT CHECKED"
login_refusal="NOT CHECKED"
# set once it is known that nothing of the user's is in the way; only then does the clean-up remove anything
owned=

restore() {
    status=$?
    set +e
    [[ -z $pid ]] || kill -KILL "$pid" 2>/dev/null
    if [[ -n $owned ]]; then
        pkill -KILL -x xmas-tree 2>/dev/null
        rm -f "$agent"
    fi
    [[ -z $mnt ]] || hdiutil detach -force "$mnt" >/dev/null
    for d in $hidden; do sudo mv "$d.xmas-aside" "$d" || echo "test: could not put $d back" >&2; done
    if [[ $status != 0 ]]; then
        for f in "$tmp"/*.err; do
            [[ -f $f ]] || continue
            echo "--- $(basename "$f")"
            grep -v '^dyld' "$f"
        done
        screencapture -x "$shots/$name-failure.png"
    fi
    rm -rf "$tmp"
    exit $status
}
trap restore EXIT
fail() { echo "test: FAIL: $*" >&2; exit 1; }
alive() { kill -0 "$pid" 2>/dev/null || fail "the widget is not running ($1)"; }
shot() { screencapture -x "$shots/$name-$1.png" || echo "test: no screenshot $1"; }
ui() { "$tmp/uitool" "$@"; }
count() { ui windows "$pid" | grep -c . || true; }
big() { ui windows "$pid" | awk '$4 >= 400 && $5 >= 400' | grep -c . || true; }
# wait_for seconds command...: until the command succeeds
wait_for() {
    local n=$(($1 * 5))
    shift
    while [[ $n -gt 0 ]]; do
        "$@" && return 0
        sleep 0.2
        n=$((n - 1))
    done
    return 1
}
drawn() { grep -q "trace: first draw" "$1"; }
gone() { ! kill -0 "$1" 2>/dev/null; }

echo "=== this Mac"
sw_vers
echo "arch $arch, image $dmg"
[[ -f $dmg ]] || fail "no disk image"
# the test installs, starts and removes; off CI it must not touch what is already there
[[ ! -e $agent ]] || fail "there is a launch agent already: $agent"
! pgrep -x xmas-tree >/dev/null || fail "Xmas Tree is running already"
[[ ${GITHUB_ACTIONS:-} == true || ! -e $app ]] || fail "$app exists; move it away first"
owned=yes
swiftc -O -o "$tmp/uitool" "$here/uitool.swift"
echo "may post events: $(ui may-post)"

if [[ ${GITHUB_ACTIONS:-} == true ]]; then
    echo "=== moving Homebrew aside"
    if [[ $arch == arm64 ]]; then dirs="/opt/homebrew"; else dirs="/usr/local/opt /usr/local/lib /usr/local/Cellar"; fi
    for d in $dirs; do
        [[ -e $d ]] || continue
        sudo mv "$d" "$d.xmas-aside"
        hidden="$hidden $d"
        echo "  $d"
    done
else
    echo "test: not on CI, Homebrew stays; the loaded-library check below still applies"
fi

echo "=== the image"
mnt=$(hdiutil attach -nobrowse -readonly "$dmg" | sed -n 's|.*\(/Volumes/.*\)$|\1|p' | tail -1)
[[ -n $mnt ]] || fail "the image did not mount"
ls -l "$mnt"
[[ -L $mnt/Applications ]] || fail "no Applications link in the image"
codesign --verify --deep --strict "$mnt/Xmas Tree.app" || fail "the signature does not verify"
plist="$mnt/Xmas Tree.app/Contents/Info.plist"
for key in CFBundleIdentifier CFBundleShortVersionString LSMinimumSystemVersion LSUIElement; do
    echo "$key: $(/usr/libexec/PlistBuddy -c "Print :$key" "$plist")"
done
rm -rf "$app"
ditto "$mnt/Xmas Tree.app" "$app"
inner="$app/Contents/MacOS/xmas-tree"

echo "=== open"
open -n "$app" || fail "open failed"
opened() {
    pid=$(pgrep -x xmas-tree | head -1)
    [[ -n $pid ]] && [[ $(big) == 1 ]]
}
wait_for 60 opened || fail "open did not bring the widget up"
ui windows "$pid"
kill -TERM "$pid"
wait_for 10 gone "$pid" || fail "the opened widget did not end on SIGTERM"
pid=

echo "=== from /Applications"
export XDG_CONFIG_HOME="$tmp/config" XMAS_INSTANCE=ci XMAS_TREE_TRACE=1
DYLD_PRINT_LIBRARIES=1 "$inner" 2>"$tmp/app.err" &
pid=$!
wait_for 60 drawn "$tmp/app.err" || fail "no first draw"
sleep 3
alive "after the first draw"
grep "trace: first draw" "$tmp/app.err"
echo "windows (layer x y width height):"
ui windows "$pid"
[[ $(count) == 1 ]] || fail "expected one window"
[[ $(ui windows "$pid") == "-1 "* ]] || fail "the widget is not just below the normal window level"
shot widget
policy=$(ui policy "$pid") || fail "no running application for the widget"
echo "activation policy: $policy"
[[ $policy == 1 ]] || fail "not an accessory application: it has a Dock tile"
echo "Dock, show-recents: $(defaults read com.apple.dock show-recents 2>/dev/null || echo unset)"
echo "Dock, recent applications:"
defaults read com.apple.dock recent-apps 2>/dev/null | grep -E 'bundle-identifier|file-label' | sed 's/^ */  /' || echo "  none recorded"

echo "=== first click while another application is frontmost"
open -a Finder
sleep 3
front=$(ui front)
echo "frontmost: $front"
point=$(ui uncovered "$pid") || point=
# right click on the widget; true when a window (the menu) appeared
menu_opens() {
    local before
    before=$(count)
    # shellcheck disable=SC2086
    ui right $point
    sleep 1.5
    [[ $(count) -gt $before ]]
}
close_menu() { ui key 53; sleep 1; }
# the open menu is over the other applications' windows, the widget stays under them
menu_above() {
    local menu
    menu=$(ui menu "$pid") || fail "no menu window to look at"
    echo "menu window (layer, against other applications): $menu"
    [[ ${menu% *} -gt 0 && ${menu#* } == front ]] || fail "the menu is not above normal windows: $menu"
}
events=
if [[ -z $point ]]; then
    echo "test: the widget is covered everywhere"
else
    echo "clicking at $point"
    cold=no
    if menu_opens; then
        cold=yes
        events=yes
        shot menu
        menu_above
    else
        # control: the same click again with the application active (a left click makes it so)
        # shellcheck disable=SC2086
        ui left $point
        sleep 1
        if menu_opens; then
            events=yes
            shot menu
            menu_above
        fi
    fi
    close_menu
    [[ $(ui windows "$pid") == "-1 "* ]] || fail "the widget is not just below the normal level after its menu"
    if [[ -z $events ]]; then
        echo "test: no menu even with the application active: synthetic clicks do not reach it here"
    elif [[ $front != com.apple.finder ]]; then
        echo "test: Finder could not be made frontmost"
    elif [[ $cold == yes ]]; then
        # the menu alone could also mean the app was active after all: the filter must have been what passed it on
        grep -q "trace: press passed on" "$tmp/app.err" || fail "the menu opened, but not through the first-click filter"
        first_click=PASS
    else
        fail "the first right click on the widget, with Finder frontmost, opened no menu"
    fi
fi

echo "=== start at login, from /Applications"
# Up, Up from the end of the menu: Quit, then Start at login (whether or not an item is selected already)
choose_login() {
    menu_opens || return 1
    ui key 126
    ui key 126
    ui key 36
    sleep 2
}
login_menu=
if [[ -n $events ]] && choose_login && [[ -f $agent ]]; then
    cat "$agent"
    grep -q "Xmas Tree.app/Contents/MacOS/xmas-tree" "$agent" || fail "the launch agent does not start the app"
    choose_login || fail "the menu did not open again"
    [[ ! -e $agent ]] || fail "start at login was not turned off again"
    login_menu=yes
    echo "start at login: on and off from the menu"
else
    echo "test: could not turn start at login on from the menu"
    rm -f "$agent"
    [[ -z $events ]] || close_menu
fi
alive "after the menu"

echo "=== the decorator"
"$inner" 2>"$tmp/second.err" &
second=$!
wait_for 15 gone "$second" || fail "the second launch did not exit"
wait "$second" || fail "the second launch failed"
decorator() { [[ $(big) == 2 ]]; }
wait_for 20 decorator || fail "the second launch did not open the decorator"
sleep 5
alive "with the decorator open"
ui windows "$pid"
shot decorator

kill -TERM "$pid"
code=0
wait "$pid" || code=$?
pid=
[[ $code == 0 ]] || fail "exit status $code after SIGTERM"

echo "=== warnings"
bad=$(cat "$tmp/app.err" "$tmp/second.err" | grep -v '^dyld' |
    grep -E '(WARNING|CRITICAL|ERROR) \*\*|^\(xmas-tree:[0-9]+\)|^xmas-tree:|[Pp]ixbuf|gschema|GSettings|icon theme|Could not load' |
    grep -v '^xmas-tree: trace:' || true)
# Without an SVG loader (librsvg is not bundled) GTK warns once about its own check mark and draws the PNG it also
# carries: that one warning, and its two lines, are expected.
bad=$(grep -vE 'check-symbolic\.svg|pixbuf loaders or the mime database|^\(xmas-tree:[0-9]+\): Gtk-WARNING.*check-symbolic' <<<"$bad" || true)
[[ -z $bad ]] || fail "warnings:
$bad"
echo none

echo "=== loaded libraries"
# "dyld[123]: <UUID> /path" (macOS 12 on), "dyld: loaded: <UUID> /path" before
sed -n -e 's/^dyld\[[0-9]*\]: <[^>]*> //p' -e 's/^dyld: loaded: <[^>]*> //p' "$tmp/app.err" | sort -u >"$tmp/loaded"
echo "$(grep -c . "$tmp/loaded") loaded, from the bundle:"
grep -qF "$app/Contents/Frameworks/libgtk-3" "$tmp/loaded" ||
    fail "GTK was not loaded from the bundle (or DYLD_PRINT_LIBRARIES printed in a form not read here)"
grep -F "$app/" "$tmp/loaded" | sed "s|$app/|  |"
foreign=$(grep -vF "$app/" "$tmp/loaded" | grep -vE '^(/usr/lib/|/System/|/Library/Apple/)' || true)
# input method and similar system plug-ins under /Library are the machine's own affair
echo "$foreign" | grep '^/Library/' | sed 's/^/  note: /' || true
foreign=$(echo "$foreign" | grep -v '^/Library/' || true)
[[ -z $foreign ]] || fail "loaded from outside the bundle and the system:
$foreign"

echo "=== start at login, from the disk image"
if [[ -n $login_menu ]]; then
    inner="$mnt/Xmas Tree.app/Contents/MacOS/xmas-tree"
    "$inner" 2>"$tmp/dmg.err" &
    pid=$!
    wait_for 60 drawn "$tmp/dmg.err" || fail "no first draw from the disk image"
    sleep 3
    open -a Finder
    sleep 2
    point=$(ui uncovered "$pid") || fail "the widget is covered everywhere"
    before=$(count)
    choose_login || fail "no menu when run from the disk image"
    grep -q "cannot change start at login: it is running from the disk image" "$tmp/dmg.err" ||
        fail "start at login was not refused from the disk image"
    [[ ! -e $agent ]] || fail "a launch agent pointing into the disk image was written"
    [[ $(count) -gt $before ]] || fail "the refusal was not explained in a window"
    shot login-refused
    login_refusal=PASS
    kill -TERM "$pid"
    wait_for 10 gone "$pid" || fail "did not end on SIGTERM with the message open"
    pid=
fi

echo
echo "first click while inactive: $first_click"
echo "start at login refused from the disk image: $login_refusal"
for r in "first click:$first_click" "disk image refusal:$login_refusal"; do
    case $r in *"NOT CHECKED") echo "::warning::$name ${r%%:*} NOT CHECKED (see the log)" ;; esac
done
echo "test: ok"
