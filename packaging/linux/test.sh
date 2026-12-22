#!/usr/bin/env bash
# Test the downloads themselves (not the build tree) in clean containers without a GTK development setup. The host
# needs only docker (and /dev/fuse for the AppImage).
#
#   packaging/linux/test.sh [DIST_DIR [SHOTS_DIR]]     defaults: dist/ and shots/ at the repo root
#
# ONLY="deb-trixie appimage" runs some cases; KEEP_IMAGES=1 keeps the xmas-pkgtest-* images.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
dist="$(cd "${1:-$root/dist}" && pwd)"
mkdir -p "${2:-$root/shots}"
shots="$(cd "${2:-$root/shots}" && pwd)"
ver="$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$root/desklet/app/Cargo.toml" | head -1)"
cases=${ONLY:-deb-ubuntu2204 deb-trixie rpm-fedora appimage appimage-trixie targz}
images=()
cleanup() {
    [[ -n ${KEEP_IMAGES:-} || ${#images[@]} == 0 ]] || docker image rm -f "${images[@]}" >/dev/null 2>&1 || true
}
trap cleanup EXIT

# the X server, the tools smoke.sh drives it with and a font; none of these brings GTK
apt_tools='xvfb x11-utils xdotool dbus procps fonts-dejavu-core ca-certificates'
# what linuxdeploy leaves out of an AppImage on purpose (its excludelist): every desktop has these. fuse3 mounts it.
appimage_host='fuse3 libfontconfig1 libfreetype6 libharfbuzz0b libfribidi0 libx11-6 libx11-xcb1 libxcb1 libexpat1 zlib1g libwayland-client0 libcom-err2 libgpg-error0'

# image NAME BASE COMMAND
image() {
    images+=("xmas-pkgtest-$1")
    printf 'FROM %s\nRUN %s\n' "$2" "$3" | docker build -q -t "xmas-pkgtest-$1" - >/dev/null
}
apt_image() {
    image "$1" "$2" "apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -qy --no-install-recommends $3"
}

results=()
failed=0
for c in $cases; do
    echo "=================== $c"
    run_args=()
    case $c in
        deb-ubuntu2204) apt_image "$c" ubuntu:22.04 "$apt_tools" ;;
        deb-trixie) apt_image "$c" debian:trixie "$apt_tools" ;;
        rpm-fedora)
            image "$c" fedora:latest "dnf install -y --setopt=install_weak_deps=False xorg-x11-server-Xvfb xwininfo \
                xdotool dbus-daemon procps-ng dejavu-sans-mono-fonts"
            ;;
        appimage) apt_image "$c" ubuntu:22.04 "$apt_tools $appimage_host" ;;
        appimage-trixie) apt_image "$c" debian:trixie "$apt_tools $appimage_host" ;;
        targz) apt_image "$c" ubuntu:22.04 "$apt_tools libgtk-3-0 librsvg2-common" ;;
        *) echo "test.sh: unknown case $c" >&2; exit 2 ;;
    esac
    [[ $c != appimage* ]] ||
        run_args=(--device /dev/fuse --cap-add SYS_ADMIN --security-opt apparmor=unconfined)
    rm -f "$shots/$c.xwd" "$shots/$c.png"
    if docker run --rm "${run_args[@]}" -e CASE="$c" -e VER="$ver" -v "$dist:/dist:ro" -v "$shots:/shots" \
        -v "$here/inside.sh:/test/inside.sh:ro" -v "$root/.github/scripts/smoke.sh:/test/smoke.sh:ro" \
        "xmas-pkgtest-$c" bash /test/inside.sh; then
        results+=("PASS $c")
    else
        results+=("FAIL $c")
        failed=1
    fi
done

# the screenshots are X window dumps; make PNGs of them
if compgen -G "$shots/*.xwd" >/dev/null; then
    apt_image convert ubuntu:22.04 imagemagick
    docker run --rm --user "$(id -u):$(id -g)" -v "$shots:/shots" xmas-pkgtest-convert \
        bash -c 'for f in /shots/*.xwd; do convert "xwd:$f" "${f%.xwd}.png" && rm -f "$f"; done'
fi

printf '%s\n' "=================== results" "${results[@]}"
exit $failed
