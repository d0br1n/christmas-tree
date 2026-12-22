#!/usr/bin/env bash
# Runs inside a test container, as root (see test.sh): install one download, smoke it, remove it.
set -euo pipefail
export HOME=/root
fail() { echo "test: FAIL: $*" >&2; exit 1; }
entry=io.github.xmastree.Desklet.desktop

# an X server whose framebuffer is a file, so a screenshot needs no tool that might bring libraries along
mkdir -p /tmp/fb
Xvfb :99 -screen 0 1920x1080x24 -fbdir /tmp/fb -nolisten tcp >/tmp/xvfb.log 2>&1 &
export DISPLAY=:99
for _ in $(seq 100); do xwininfo -root >/dev/null 2>&1 && break; sleep 0.1; done
cat >/tmp/shot.sh <<SHOT
#!/bin/sh
cp /tmp/fb/Xvfb_screen0 /shots/$CASE.xwd && chmod 644 /shots/$CASE.xwd
SHOT
chmod +x /tmp/shot.sh
export XMAS_SMOKE_SHOT=/tmp/shot.sh

# smoke PROGRAM [EXEC]: EXEC is what "Start at login" must write (default: the program)
smoke() {
    XMAS_SMOKE_EXEC=${2:-$1} dbus-run-session -- bash /test/smoke.sh "$1" 2>&1 | tee /tmp/smoke.log
    # a missing image loader, icon or font shows up as a warning (the accessibility bus is not there on purpose)
    ! grep -E '(Gtk|Gdk|GLib|GLib-GObject|Pango|Fontconfig)[-a-z]*-?(WARNING|CRITICAL|error)' /tmp/smoke.log ||
        fail "the program logged warnings"
    [[ -s /shots/$CASE.xwd ]] || fail "no screenshot"
}
no_gtk() {
    if ldconfig -p | grep -E 'lib(gtk|gdk|pango|cairo|gdk_pixbuf)[-_.]'; then
        fail "this image already has GTK libraries, the test would prove nothing"
    fi
}
# gone FILE...
gone() {
    local f
    for f; do
        [[ ! -e $f ]] || fail "$f is left behind"
    done
}

case $CASE in
    deb-*)
        no_gtk
        apt-get update -qq
        # without Recommends: the declared dependencies alone must be enough
        DEBIAN_FRONTEND=noninteractive apt-get install -qy --no-install-recommends "/dist/xmas-tree_${VER}_amd64.deb"
        apt-get install -qs libgtk-layer-shell0 >/dev/null || fail "the recommended package does not resolve"
        [[ -f /usr/share/applications/$entry ]] || fail "no menu entry"
        gone /etc/xdg/autostart/*xmas* "$HOME/.config/autostart/xmas-tree.desktop"
        smoke /usr/bin/xmas-tree
        mapfile -t files < <(dpkg -L xmas-tree | while read -r f; do [[ -d $f ]] || echo "$f"; done)
        DEBIAN_FRONTEND=noninteractive apt-get remove -qy xmas-tree
        gone "${files[@]}" /usr/share/doc/xmas-tree
        ! dpkg -s xmas-tree >/dev/null 2>&1 || fail "dpkg still knows the package"
        ;;
    rpm-*)
        no_gtk
        dnf install -y --setopt=install_weak_deps=False "/dist/xmas-tree-$VER-1.x86_64.rpm"
        dnf -q repoquery gtk-layer-shell | grep -q . || fail "the recommended package does not exist"
        [[ -f /usr/share/applications/$entry ]] || fail "no menu entry"
        smoke /usr/bin/xmas-tree
        mapfile -t files < <(rpm -ql xmas-tree | while read -r f; do [[ -d $f ]] || echo "$f"; done)
        dnf remove -y --setopt=clean_requirements_on_remove=False xmas-tree
        gone "${files[@]}" /usr/share/doc/xmas-tree
        ! rpm -q xmas-tree >/dev/null || fail "rpm still knows the package"
        ;;
    appimage*)
        no_gtk
        mkdir -p /opt/apps /tmp/x
        image=/opt/apps/xmas-tree-$VER-x86_64.AppImage
        install -m 0755 "/dist/xmas-tree-$VER-x86_64.AppImage" "$image"
        (cd /tmp/x && "$image" --appimage-extract >/dev/null)
        app=/tmp/x/squashfs-root
        ! grep -rnE 'GDK_BACKEND|GTK_THEME' "$app/AppRun" "$app/apprun-hooks" || fail "a backend or theme is forced"
        [[ -z $(find "$app" -name 'libgtk-layer-shell*') ]] || fail "libgtk-layer-shell is bundled"
        [[ -s $app/usr/share/licenses/xmas-tree/bundled-libraries.tsv ]] || fail "no list of bundled libraries"
        missing=$(find "$app/usr" -type f \( -name '*.so*' -o -name xmas-tree \) -exec env LD_LIBRARY_PATH="$app/usr/lib" ldd {} + |
            grep 'not found' | sort -u || true)
        [[ -z $missing ]] || fail "libraries neither bundled nor on a plain system: $missing"
        smoke "$image"
        ;;
    targz)
        mkdir -p /tmp/x
        tar -C /tmp/x -xzf "/dist/xmas-tree-$VER-linux-x86_64.tar.gz"
        cd "/tmp/x/xmas-tree-$VER-linux-x86_64"
        ./install.sh
        bin=$HOME/.local/bin/xmas-tree
        menu=$HOME/.local/share/applications/$entry
        [[ -x $bin ]] || fail "not installed"
        grep -qxF "Exec=$bin" "$menu" || fail "the menu entry does not start $bin"
        [[ -f $HOME/.local/share/icons/hicolor/48x48/apps/xmas-tree.png ]] || fail "no icon"
        gone "$HOME/.config/autostart/xmas-tree.desktop"
        ./install.sh # twice is fine
        smoke "$bin"
        mkdir -p "$HOME/.config/xmas-tree" "$HOME/.config/autostart"
        echo '{}' >"$HOME/.config/xmas-tree/tree.json"
        : >"$HOME/.config/autostart/xmas-tree.desktop" # as "Start at login" leaves it
        ./install.sh --uninstall
        gone "$bin" "$menu" "$HOME/.config/autostart/xmas-tree.desktop"
        [[ -z $(find "$HOME/.local" -type f) ]] || fail "files left under ~/.local"
        [[ -f $HOME/.config/xmas-tree/tree.json ]] || fail "the save file is gone"
        ;;
esac
echo "test: ok ($CASE)"
