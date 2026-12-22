#!/usr/bin/env bash
# Build dist/xmas-tree-<ver>-macos-<arm64|x86_64>.dmg and dist-sources/xmas-tree-<ver>-sources-macos-<arch>.tar.
# Run on a Mac of that arch after `cargo build --release` (in desklet/), with the same PKG_CONFIG as the build. The GTK
# is taken from where pkg-config finds it: a conda environment or Homebrew. Link with
# RUSTFLAGS containing -C link-arg=-Wl,-headerpad_max_install_names (the library names in the program get longer).
#
#   packaging/macos/package.sh            (XMAS_BIN overrides the program, SOURCE_CACHE keeps source downloads)
#
# bash 3.2.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
die() { echo "package: $*" >&2; exit 1; }
step() { echo; echo "=== $*"; }

case $(uname -m) in
    arm64) arch=arm64 triple=aarch64-apple-darwin ;;
    x86_64) arch=x86_64 triple=x86_64-apple-darwin ;;
    *) die "unknown machine $(uname -m)" ;;
esac
ver=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$root/desklet/app/Cargo.toml" | head -1)
[[ -n $ver ]] || die "no version in desklet/app/Cargo.toml"
bin=${XMAS_BIN:-${CARGO_TARGET_DIR:-$root/desklet/target}/release/xmas-tree}
[[ -f $bin ]] || die "no program at $bin (cargo build --release first)"
pkgconfig=${PKG_CONFIG:-pkg-config}
prefix=$("$pkgconfig" --variable=prefix gtk+-3.0) || die "pkg-config does not find gtk+-3.0"

step "GTK"
echo "gtk $("$pkgconfig" --modversion gtk+-3.0) at $prefix"
cellar=
forbidden="/opt/homebrew /usr/local"
if [[ -d $prefix/conda-meta ]]; then
    forbidden="$forbidden $prefix"
    echo "conda environment:"
    # name version build, from the records themselves
    ls "$prefix/conda-meta" | sed -n 's/\.json$//p' | sed 's/^/  /'
    schemas=$prefix/share/glib-2.0/schemas
    compile=$prefix/bin/glib-compile-schemas
    loaders=$prefix/lib/gdk-pixbuf-2.0
else
    cellar=$(brew --cellar)
    brewroot=$(brew --prefix)
    forbidden="$forbidden $brewroot"
    brew --version
    brew list --versions
    schemas=$brewroot/share/glib-2.0/schemas
    compile=$brewroot/bin/glib-compile-schemas
    loaders=$brewroot/lib/gdk-pixbuf-2.0
fi
# PNG must be built into gdk-pixbuf: the bundle carries no loader modules
if [[ -d $loaders ]] && find "$loaders" -name 'libpixbufloader*png*' | grep -q .; then
    die "gdk-pixbuf has its PNG loader as a module; the bundle would have to carry it"
fi

dist=$root/dist
work=$root/dist/work-$arch
app="$work/dmg/Xmas Tree.app"
contents="$app/Contents"
res="$contents/Resources"
rm -rf "$work"
mkdir -p "$contents/MacOS" "$res/share/glib-2.0/schemas" "$res/share/icons" "$res/lib/gdk-pixbuf-2.0" \
    "$res/lib/gtk-3.0" "$res/lib/gio/modules" "$res/licenses" "$root/dist-sources"
cp "$bin" "$contents/MacOS/xmas-tree"
chmod 755 "$contents/MacOS/xmas-tree"

step "library closure"
if [[ -n $cellar ]]; then
    python3 "$here/bundle.py" closure "$app" "$brewroot" "$work/manifest.json" --cellar "$cellar"
else
    python3 "$here/bundle.py" closure "$app" "$prefix" "$work/manifest.json"
fi
# shellcheck disable=SC2086
python3 "$here/bundle.py" check "$app" $forbidden

step "GTK data"
# only GTK's own schemas (the colour chooser reads one)
cp "$schemas"/org.gtk.Settings.*.gschema.xml "$work/"
"$compile" --strict --targetdir="$res/share/glib-2.0/schemas" "$work"
grep -qa 'org.gtk.Settings.ColorChooser' "$res/share/glib-2.0/schemas/gschemas.compiled" ||
    die "the colour chooser's schema is not in gschemas.compiled"
# GTK carries its other icons and its theme itself; these few exist only as SVG in Adwaita (converted beforehand, so
# that no SVG loader is needed: icons/SOURCE.json)
cp -R "$here/icons/hicolor" "$res/share/icons/"
# PNG and JPEG are built into gdk-pixbuf; an empty cache keeps it from reading the builder's
echo "# no loader modules: PNG and JPEG are built into gdk-pixbuf" >"$res/lib/gdk-pixbuf-2.0/loaders.cache"
cp "$root/packaging/icons/xmas-tree.icns" "$res/xmas-tree.icns"

step "licences and sources"
python3 "$root/packaging/notices.py" "$res/licenses" "$triple"
sources_tar=xmas-tree-$ver-sources-macos-$arch.tar
python3 "$here/bundle.py" sources "$work/manifest.json" "$res/licenses" "$root/dist-sources/$sources_tar"
cat >"$res/licenses/SOURCE.txt" <<EOF
Xmas Tree is MIT licensed (LICENSE.txt). The libraries in Contents/Frameworks and the icons are separate works under
their own licences, several of them the GNU LGPL; the texts are in the directories next to this file.

The exact source code of each of them, with the build recipes and patches, is in
    $sources_tar
on the same release this download came from: https://github.com/d0br1n/christmas-tree/releases

The libraries are ordinary dynamic libraries. You may replace any of them with a modified build of the same name and
then sign the application again:  codesign --force --deep -s - "Xmas Tree.app"

This software is based in part on the work of the Independent JPEG Group. Portions of this software are copyright
(c) The FreeType Project (www.freetype.org). All rights reserved.
EOF

step "Info.plist"
python3 "$here/bundle.py" minos "$app" >"$work/minos"
minos=$(cat "$work/minos")
echo "LSMinimumSystemVersion $minos"
cat >"$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleIdentifier</key><string>io.github.xmastree.Desklet</string>
    <key>CFBundleName</key><string>Xmas Tree</string>
    <key>CFBundleDisplayName</key><string>Xmas Tree</string>
    <key>CFBundleExecutable</key><string>xmas-tree</string>
    <key>CFBundleIconFile</key><string>xmas-tree.icns</string>
    <key>CFBundleShortVersionString</key><string>$ver</string>
    <key>CFBundleVersion</key><string>$ver</string>
    <key>LSMinimumSystemVersion</key><string>$minos</string>
    <key>LSUIElement</key><true/>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
if command -v plutil >/dev/null; then plutil -lint "$contents/Info.plist"; fi

step "what is in the bundle"
otool_bin=${OTOOL:-otool}
"$otool_bin" -L "$contents/MacOS/xmas-tree"
python3 "$here/bundle.py" machos "$app" | while IFS= read -r f; do "$otool_bin" -L "$f"; done
# shellcheck disable=SC2086
python3 "$here/bundle.py" check "$app" $forbidden

step "sign (ad hoc), inside out"
# nothing may change in the bundle after this
chmod -R u+w "$app"
xattr -cr "$app"
python3 "$here/bundle.py" machos "$app" >"$work/machos"
while IFS= read -r f; do
    codesign --force --timestamp=none -s - "$f"
done <"$work/machos"
codesign --force --timestamp=none -s - "$app"
codesign --verify --deep --strict --verbose=2 "$app"

step "disk image"
ln -s /Applications "$work/dmg/Applications"
dmg=$dist/xmas-tree-$ver-macos-$arch.dmg
rm -f "$dmg"
# "Resource busy" happens now and then on hosted runners
tries=0
until hdiutil create -volname "Xmas Tree" -srcfolder "$work/dmg" -fs HFS+ -format UDZO -ov "$dmg"; do
    tries=$((tries + 1))
    [[ $tries -lt 5 ]] || die "hdiutil create failed $tries times"
    sleep 10
done
ls -l "$dmg" "$root/dist-sources/$sources_tar"
echo "package: ok (needs macOS $minos or later)"
