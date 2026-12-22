#!/usr/bin/env bash
# Make the Linux x86_64 downloads from an already built program. Run on Ubuntu 22.04 (best in a clean `ubuntu:22.04`
# container: the AppImage takes the GTK libraries installed here) after `cargo build --release` in desklet/.
#
#   packaging/linux/package.sh
#
# Writes dist/xmas-tree-<ver>-linux-x86_64.tar.gz, dist/xmas-tree_<ver>_amd64.deb, dist/xmas-tree-<ver>-1.x86_64.rpm,
# dist/xmas-tree-<ver>-x86_64.AppImage and dist-sources/xmas-tree-<ver>-sources-appimage.tar.
# Environment: BIN (the program), DIST, DIST_SOURCES, TOOLS (where the pinned downloads are kept).
#
# apt packages: build-essential pkg-config dpkg-dev rpm python3 curl ca-certificates file patchelf desktop-file-utils
#   libgtk-3-dev libx11-dev libxext-dev librsvg2-dev libgirepository1.0-dev libglib2.0-bin libgtk-3-bin shared-mime-info ubuntu-keyring
# and cargo on PATH (notices.py reads the crate list from it).
set -euo pipefail
export LC_ALL=C.UTF-8
umask 022

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
ver="$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$root/desklet/app/Cargo.toml" | head -1)"
[[ -n $ver ]] || { echo "package.sh: no version in desklet/app/Cargo.toml" >&2; exit 1; }
BIN=${BIN:-${CARGO_TARGET_DIR:-$root/desklet/target}/release/xmas-tree}
DIST=${DIST:-$root/dist}
DIST_SOURCES=${DIST_SOURCES:-$root/dist-sources}
TOOLS=${TOOLS:-$root/desklet/target/packaging-tools}
[[ -x $BIN ]] || { echo "package.sh: no program at $BIN (cargo build --release in desklet/ first)" >&2; exit 1; }
maintainer='d0br1n <191987446+d0br1n@users.noreply.github.com>'
homepage='https://github.com/d0br1n/christmas-tree'
summary='Animated glyph Christmas tree on the desktop'
entry=io.github.xmastree.Desklet.desktop
sizes='16 24 32 48 64 128 256 512'

mkdir -p "$DIST" "$DIST_SOURCES" "$TOOLS"
DIST="$(cd "$DIST" && pwd)"
DIST_SOURCES="$(cd "$DIST_SOURCES" && pwd)"
TOOLS="$(cd "$TOOLS" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT

# fetch NAME URL SHA256
fetch() {
    local out="$TOOLS/$1"
    if ! echo "$3  $out" | sha256sum -c --status 2>/dev/null; then
        curl -sSfL --retry 3 -o "$out" "$2"
        echo "$3  $out" | sha256sum -c --quiet
    fi
    chmod +x "$out"
}

install -m 0755 "$BIN" "$work/xmas-tree"
strip "$work/xmas-tree"
desktop-file-validate "$here/$entry"
python3 "$root/packaging/notices.py" "$work/notices" x86_64-unknown-linux-gnu

icons() { # icons DIR: the hicolor theme files under DIR
    local s
    for s in $sizes; do
        install -D -m 0644 "$root/packaging/icons/xmas-tree-$s.png" "$1/hicolor/${s}x$s/apps/xmas-tree.png"
    done
}

echo "== tar.gz"
name="xmas-tree-$ver-linux-x86_64"
t="$work/$name"
mkdir -p "$t"
install -m 0755 "$work/xmas-tree" "$root/desklet/install.sh" "$t/"
install -m 0644 "$here/$entry" "$t/"
icons "$t/icons"
cp -r "$work/notices" "$t/licences"
cat >"$t/README.txt" <<TXT
Christmas tree $ver for Linux x86_64. Needs GTK 3 (Debian/Ubuntu: libgtk-3-0 librsvg2-common; Fedora: gtk3) and glibc 2.35 or newer.
libgtk-layer-shell is used when present (Wayland compositors).

./install.sh              install for your user (no root): the program, a menu entry and the icon
./install.sh --uninstall  remove them again; your saved tree stays

Start at login is off until you pick it in the widget's right-click menu.
$homepage
TXT
tar -C "$work" --owner=0 --group=0 --numeric-owner --sort=name -czf "$DIST/$name.tar.gz" "$name"

# what the deb and the rpm both install
pkg="$work/pkgroot"
install -D -m 0755 "$work/xmas-tree" "$pkg/usr/bin/xmas-tree"
install -D -m 0644 "$here/$entry" "$pkg/usr/share/applications/$entry"
icons "$pkg/usr/share/icons"
mkdir -p "$pkg/usr/share/doc/xmas-tree"
cp "$work/notices"/* "$pkg/usr/share/doc/xmas-tree/"

echo "== deb"
d="$work/deb"
cp -a "$pkg" "$d"
# Depends from what the program links to. The names are Ubuntu 22.04's; Debian trixie's renamed packages
# (libgtk-3-0t64, ...) provide them.
mkdir -p "$work/shlibs/debian"
printf 'Source: xmas-tree\n\nPackage: xmas-tree\nArchitecture: amd64\n' >"$work/shlibs/debian/control"
depends="$(cd "$work/shlibs" && dpkg-shlibdeps -O "$d/usr/bin/xmas-tree" | sed -n 's/^shlibs:Depends=//p')"
[[ $depends == *libgtk-3-0* ]] || { echo "package.sh: no GTK in Depends: $depends" >&2; exit 1; }
cp "$work/notices/LICENSE.txt" "$d/usr/share/doc/xmas-tree/copyright"
# not linked but loaded at run time: the SVG image loader GTK needs for its own check marks (only a Recommends of GTK)
depends="$depends, librsvg2-common"
mkdir -p "$d/DEBIAN"
cat >"$d/DEBIAN/control" <<TXT
Package: xmas-tree
Version: $ver
Architecture: amd64
Maintainer: $maintainer
Installed-Size: $(du -ks --exclude=DEBIAN "$d" | cut -f1)
Depends: $depends
Recommends: libgtk-layer-shell0
Section: x11
Priority: optional
Homepage: $homepage
Description: $summary
 A small Christmas tree widget that sits on the desktop, with a decorator window.
TXT
dpkg-deb --root-owner-group -Zxz --build "$d" "$DIST/xmas-tree_${ver}_amd64.deb"

echo "== rpm"
# by soname, so the names of the distribution's packages do not matter
requires="$(objdump -p "$work/xmas-tree" | awk '$1 == "NEEDED" { print "Requires: " $2 "()(64bit)" }')"
glibc="$(objdump -T "$work/xmas-tree" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1)"
cat >"$work/xmas-tree.spec" <<TXT
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none
Name: xmas-tree
Version: $ver
Release: 1
Summary: $summary
License: MIT
URL: $homepage
Packager: $maintainer
AutoReqProv: no
$requires
Requires: libc.so.6($glibc)(64bit)
Recommends: gtk-layer-shell

%description
A small Christmas tree widget that sits on the desktop, with a decorator window.

%install
cp -a $pkg/. %{buildroot}/

%files
%defattr(-,root,root,-)
/usr/bin/xmas-tree
/usr/share/applications/$entry
/usr/share/icons/hicolor/*/apps/xmas-tree.png
%dir /usr/share/doc/xmas-tree
%license /usr/share/doc/xmas-tree/*
TXT
rpmbuild -bb --target x86_64 --define "_topdir $work/rpm" --define "_rpmdir $DIST" \
    --define '_rpmfilename %{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}.rpm' "$work/xmas-tree.spec"

echo "== AppImage"
ld_url=https://github.com/linuxdeploy
fetch linuxdeploy-x86_64.AppImage "$ld_url/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage" \
    c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d
fetch linuxdeploy-plugin-gtk.sh \
    https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/87d45fbe85bfcb31d885c4c66baba34b26443997/linuxdeploy-plugin-gtk.sh \
    2e5ca25dd35816e963f37f4e98479c928eea841dc75aed1314cb6cccee136207
fetch appimagetool-x86_64.AppImage \
    https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage \
    ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
fetch runtime-x86_64 https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 \
    2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
export APPIMAGE_EXTRACT_AND_RUN=1 # the tools are AppImages themselves; no FUSE needed to run them
app="$work/AppDir"
icon_args=()
for s in $sizes; do
    install -D -m 0644 "$root/packaging/icons/xmas-tree-$s.png" "$work/icons/$s/xmas-tree.png"
    icon_args+=(-i "$work/icons/$s/xmas-tree.png")
done
(
    cd "$work"
    PATH="$TOOLS:$PATH" DEPLOY_GTK_VERSION=3 "$TOOLS/linuxdeploy-x86_64.AppImage" --appdir "$app" \
        -e "$work/xmas-tree" -d "$here/$entry" "${icon_args[@]}" --plugin gtk
)

# The plugin's start script forces X11 (which would stop the widget using layer-shell on Wayland, and overrides the
# user's GDK_BACKEND) and an Adwaita theme (the other packages follow the user's theme). Drop both.
hook="$app/apprun-hooks/linuxdeploy-plugin-gtk.sh"
sed -i -e '/^COLOR_SCHEME=/,/^APPIMAGE_GTK_THEME=/d' -e '/^export GTK_THEME=/d' -e '/^export GDK_BACKEND=/d' \
    -e '/^export GI_TYPELIB_PATH=/d' "$hook"
if grep -nE 'GDK_BACKEND|GTK_THEME|COLOR_SCHEME' "$hook"; then
    echo "package.sh: the GTK hook still sets a backend or theme" >&2
    exit 1
fi
# nothing here uses GObject introspection
rm -rf -- "$app/usr/lib/girepository-1.0"
# the plugin also copies the libraries under their development and full-version names; nothing loads those
for f in "$app"/usr/lib/lib*.so*; do
    [[ -f $f && ! -L $f ]] || continue
    soname="$(patchelf --print-soname "$f")"
    if [[ -n $soname && ${f##*/} != "$soname" && -f $app/usr/lib/$soname ]]; then
        rm -- "$f"
    fi
done
# AppRun starts the program through a link called AppRun.wrapped, and GTK would take the window class from that name
grep -q '"$this_dir"/AppRun.wrapped' "$app/AppRun" || { echo "package.sh: AppRun has changed" >&2; exit 1; }
sed -i 's|"$this_dir"/AppRun.wrapped|"$this_dir"/usr/bin/xmas-tree|' "$app/AppRun"
rm -f -- "$app/AppRun.wrapped"
if compgen -G "$app/usr/lib/libgtk-layer-shell*" >/dev/null; then
    echo "package.sh: libgtk-layer-shell must not be bundled" >&2
    exit 1
fi

# GTK's SVG images (the menu's check mark) are recognised through the MIME database, which a bare system may lack
install -D -m 0644 /usr/share/mime/packages/freedesktop.org.xml "$app/usr/share/mime/packages/freedesktop.org.xml"
update-mime-database "$app/usr/share/mime"

lic="$app/usr/share/licenses/xmas-tree"
mkdir -p "$lic"
cp "$work/notices"/* "$lic/"
fetch type2-runtime-LICENSE https://raw.githubusercontent.com/AppImage/type2-runtime/20251108/LICENSE \
    aa154fc9070614bbe7921f89db11efd1dba7a1f3a41685958110e2230f9c0ca1
install -m 0644 "$TOOLS/type2-runtime-LICENSE" "$lic/type2-runtime-LICENSE.txt"
python3 "$here/appimage_licences.py" "$app" "$lic" "$DIST_SOURCES/xmas-tree-$ver-sources-appimage.tar"

ARCH=x86_64 VERSION="$ver" "$TOOLS/appimagetool-x86_64.AppImage" --no-appstream \
    --runtime-file "$TOOLS/runtime-x86_64" "$app" "$DIST/xmas-tree-$ver-x86_64.AppImage"
chmod 0755 "$DIST/xmas-tree-$ver-x86_64.AppImage"

echo "== done"
ls -l "$DIST" "$DIST_SOURCES"
