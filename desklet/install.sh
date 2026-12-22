#!/usr/bin/env bash
# Install the Christmas-tree desklet for the current user, no root needed.
#
# From an unpacked release tarball (no Cargo project next to this script):
#   ./install.sh              copy the shipped program to ~/.local/bin/xmas-tree, with a menu entry and icons under
#                             ~/.local/share. Nothing is set to start at login (the widget's right-click menu does that).
#   ./install.sh --uninstall  remove all of it; the save file ~/.config/xmas-tree/tree.json stays
#
# From a source checkout:
#   ./install.sh              cargo build --release, copy the binary to ~/.local/bin/xmas-tree and write the autostart
#                             entry ~/.config/autostart/xmas-tree.desktop (the widget then starts at the next login)
#   ./install.sh --skip-build copy the binary that is already built (desklet/target/release/xmas-tree)
#   ./install.sh --uninstall  remove both files; the save file ~/.config/xmas-tree/tree.json stays
#
# Safe to run again: it replaces the files with the same content. The autostart dir follows XDG_CONFIG_HOME, and the
# menu entry and icons XDG_DATA_HOME, when that is an absolute path (else ~/.config and ~/.local/share).
# The build prerequisites (Rust toolchain, libgtk-3-dev, ...) are in README.md.
set -euo pipefail

usage() {
    sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'
}

mode=install
build=1
for arg in "$@"; do
    case $arg in
        --uninstall) mode=uninstall ;;
        --skip-build) build=0 ;;
        -h | --help) usage; exit 0 ;;
        *) echo "install.sh: unknown option '$arg'" >&2; usage >&2; exit 2 ;;
    esac
done

: "${HOME:?HOME is not set}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bin_dir="$HOME/.local/bin"
bin="$bin_dir/xmas-tree"
cfg_home="$HOME/.config"
if [[ -n ${XDG_CONFIG_HOME:-} && $XDG_CONFIG_HOME == /* ]]; then
    cfg_home="$XDG_CONFIG_HOME"
fi
autostart_dir="$cfg_home/autostart"
entry="$autostart_dir/xmas-tree.desktop"
save_file="$cfg_home/xmas-tree/tree.json"
data_home="$HOME/.local/share"
if [[ -n ${XDG_DATA_HOME:-} && $XDG_DATA_HOME == /* ]]; then
    data_home="$XDG_DATA_HOME"
fi
menu_entry="$data_home/applications/io.github.xmastree.Desklet.desktop"
icon_sizes=(16 24 32 48 64 128 256 512)
icon_of() { echo "$data_home/icons/hicolor/${1}x$1/apps/xmas-tree.png"; }
tarball=0
[[ -f $here/Cargo.toml ]] || tarball=1

if [[ $mode == uninstall ]]; then
    # Stop a copy that runs from the installed path (and only that one: its exe is the installed file; a dev build
    # elsewhere is left alone). SIGTERM makes it save and quit.
    if [[ -e $bin ]]; then
        real_bin="$(readlink -f "$bin")"
        while read -r pid; do
            [[ -n $pid ]] || continue
            if [[ "$(readlink -f "/proc/$pid/exe" 2>/dev/null || true)" == "$real_bin" ]]; then
                echo "stopping xmas-tree (pid $pid)"
                kill -TERM "$pid" 2>/dev/null || true
            fi
        done < <(pgrep -u "$(id -u)" -x xmas-tree || true)
    fi
    rm -f -- "$bin" "$entry" "$menu_entry"
    for size in "${icon_sizes[@]}"; do
        rm -f -- "$(icon_of "$size")"
    done
    echo "removed $bin, $entry, the menu entry and the icons"
    echo "kept the save file $save_file (delete it by hand to start from the default tree)"
    echo "if a copy of xmas-tree is still on the desktop, quit it from its right-click menu"
    exit 0
fi

if ((tarball)); then
    built="$here/xmas-tree"
    [[ -x $built ]] || { echo "install.sh: no program at $built (unpack the whole tarball)" >&2; exit 1; }
else
    if ((build)); then
        (cd "$here" && cargo build --release)
    fi
    built="$here/target/release/xmas-tree"
    [[ -x $built ]] || { echo "install.sh: no binary at $built (build failed or --skip-build without a build)" >&2; exit 1; }
fi

# copy to a temporary name and rename, so a running copy (the old binary) is not "text file busy"
mkdir -p -- "$bin_dir"
tmp="$(mktemp "$bin_dir/.xmas-tree.XXXXXX")"
trap 'rm -f -- "$tmp"' EXIT
install -m 0755 -- "$built" "$tmp"
mv -f -- "$tmp" "$bin"
trap - EXIT

# Exec uses the full path: ~/.local/bin is not always on PATH in the session at login, when autostart runs.
# The Desktop Entry spec wants a path with spaces in double quotes and a literal % written %%.
exec_path="${bin//%/%%}"
if [[ $exec_path == *[[:space:]]* ]]; then
    exec_path="\"$exec_path\""
fi

if ((tarball)); then
    mkdir -p -- "${menu_entry%/*}"
    # the full path: ~/.local/bin is not on every session's PATH
    while IFS= read -r line; do
        [[ $line != Exec=* ]] || line="Exec=$exec_path"
        printf '%s\n' "$line"
    done <"$here/io.github.xmastree.Desklet.desktop" >"$menu_entry"
    for size in "${icon_sizes[@]}"; do
        install -D -m 0644 -- "$here/icons/hicolor/${size}x$size/apps/xmas-tree.png" "$(icon_of "$size")"
    done
    echo "installed $bin"
    echo "wrote     $menu_entry and the icons"
    echo "start it from the application menu or with: $bin &"
    exit 0
fi

mkdir -p -- "$autostart_dir"
tmp="$(mktemp "$autostart_dir/.xmas-tree.desktop.XXXXXX")"
trap 'rm -f -- "$tmp"' EXIT
cat >"$tmp" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Christmas tree
Comment=Animated glyph Christmas tree on the desktop
Exec=$exec_path
Terminal=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
DESKTOP
chmod 0644 -- "$tmp"
mv -f -- "$tmp" "$entry"
trap - EXIT

echo "installed $bin"
echo "wrote     $entry"
echo "it starts at the next login; to start it now run: $bin &"
