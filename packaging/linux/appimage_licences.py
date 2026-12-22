#!/usr/bin/env python3
"""The licence duties for the libraries an AppImage bundles, all from dpkg's metadata.

    appimage_licences.py APPDIR LICENCE_DIR SOURCES_TAR

Every file in APPDIR that is not ours must belong to an installed package, or this fails. For each such package the
copyright file (and the common licence texts it refers to) goes into LICENCE_DIR with a list of file -> source package
and version, and the exact source packages are downloaded into SOURCES_TAR. Permissive and copyleft licences are
treated the same: every package gets its text and its source.
"""

import hashlib
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

# files this build or its tools write; everything else must come from a package
GENERATED = re.compile(
    r"^(AppRun|apprun-hooks/.*|\.DirIcon|xmas-tree\.png|.*\.desktop|usr/bin/xmas-tree"
    r"|usr/share/icons/hicolor/[^/]+/apps/xmas-tree\.png|usr/share/licenses/xmas-tree/.*"
    r"|usr/share/doc/[^/]+/copyright|.*/gschemas\.compiled|.*/(immodules|loaders)\.cache|usr/share/mime/(?!packages/).*)$"
)


def run(*args, **kw):
    return subprocess.run(args, check=True, text=True, stdout=subprocess.PIPE, **kw).stdout


def owners():
    """real file -> package, for every installed regular file. Symlinks are skipped: a -dev package's `libx.so` link
    would otherwise claim the library it points to (and it also copes with a merged /usr)."""
    table = {}
    for lst in Path("/var/lib/dpkg/info").glob("*.list"):
        package = lst.name[: -len(".list")]
        for line in lst.read_text(errors="replace").splitlines():
            if not os.path.islink(line):
                table[os.path.realpath(line)] = package
    return table


def system_files(appdir):
    """(path in the AppDir, the installed file it was copied from) for each bundled file."""
    libs = {}
    for top in ("/usr/lib/x86_64-linux-gnu", "/lib/x86_64-linux-gnu", "/usr/lib"):
        for d, _, names in os.walk(top):
            for n in names:
                libs.setdefault(n, []).append(os.path.join(d, n))
    for path in sorted(appdir.rglob("*")):
        if path.is_symlink() or not path.is_file():
            continue
        rel = path.relative_to(appdir).as_posix()
        if GENERATED.match(rel):
            continue
        same = "/" + rel
        if rel.startswith("usr/share/"):
            source = same if os.path.isfile(same) else None
        else:
            found = libs.get(path.name, [])
            # prefer the same directory layout (modules), else the multiarch library directory, searched first
            tail = rel.removeprefix("usr/lib/")
            source = next((f for f in found if f.endswith("/x86_64-linux-gnu/" + tail)), found[0] if found else None)
        if source is None:
            sys.exit(f"appimage_licences: {rel} does not come from an installed file")
        yield rel, source


def download(source, version, into, apt):
    try:
        run(*apt, "source", "--download-only", "--only-source", f"{source}={version}", cwd=into)
        return
    except subprocess.CalledProcessError:
        print(f"appimage_licences: {source} {version} is not in the archive any more, asking Launchpad", flush=True)
    # a superseded version: Launchpad keeps every one
    base = f"https://launchpad.net/ubuntu/+archive/primary/+sourcefiles/{source}/{version.split(':', 1)[-1]}/"
    dsc = f"{source}_{version.split(':', 1)[-1]}.dsc"
    run("curl", "-sSfL", "--retry", "3", "-o", dsc, base + dsc, cwd=into)
    block = re.search(r"^Checksums-Sha256:\n((?: .*\n)+)", (into / dsc).read_text(), re.M)
    for sha, _, name in (line.split() for line in block.group(1).splitlines()):
        run("curl", "-sSfL", "--retry", "3", "-o", name, base + name, cwd=into)
        if hashlib.sha256((into / name).read_bytes()).hexdigest() != sha:
            sys.exit(f"appimage_licences: checksum mismatch for {name}")


def fetch_sources(sources, tar_path):
    codename = re.search(r"^VERSION_CODENAME=(\w+)", Path("/etc/os-release").read_text(), re.M).group(1)
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        # a private apt state with deb-src on: the system's own sources are not touched and no root is needed
        (tmp / "lists" / "partial").mkdir(parents=True)
        (tmp / "cache").mkdir()
        (tmp / "sources.list").write_text(
            "".join(
                f"deb-src http://archive.ubuntu.com/ubuntu {suite} main restricted universe multiverse\n"
                for suite in (codename, f"{codename}-updates", f"{codename}-security")
            )
        )
        apt = [
            "apt-get",
            "-o", f"Dir::Etc::sourcelist={tmp}/sources.list",
            "-o", "Dir::Etc::sourceparts=-",
            "-o", f"Dir::State::lists={tmp}/lists",
            "-o", f"Dir::Cache={tmp}/cache",
            "-o", "Debug::NoLocking=1",
            "-o", "APT::Sandbox::User=",
        ]  # fmt: skip
        run(*apt, "update")
        out = tmp / tar_path.name.removesuffix(".tar")
        out.mkdir()
        for source, version in sources:
            print(f"source: {source} {version}", flush=True)
            download(source, version, out, apt)
        with tarfile.open(tar_path, "w") as tar:
            tar.add(out, arcname=out.name)


def main():
    appdir, licences, tar_path = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), Path(sys.argv[3]).resolve()
    owner = owners()
    rows, packages = [], {}
    for rel, source_file in system_files(appdir):
        package = owner.get(os.path.realpath(source_file))
        if package is None:
            sys.exit(f"appimage_licences: no package owns {source_file} (bundled as {rel})")
        if package not in packages:
            fields = run("dpkg-query", "-W", "-f=${binary:Package}|${Version}|${source:Package}|${source:Version}", package)
            packages[package] = fields.split("|")
        rows.append((rel, package))

    common = set()
    for package in packages:
        name = package.split(":")[0]
        copyright_file = Path("/usr/share/doc") / name / "copyright"
        if not copyright_file.is_file():
            sys.exit(f"appimage_licences: no copyright file for {name}")
        shutil.copyfile(copyright_file, licences / f"{name}.copyright.txt")
        text = copyright_file.read_text(errors="replace")
        common.update(re.findall(r"/usr/share/common-licenses/([A-Za-z0-9.+-]*[A-Za-z0-9+])", text))
    for name in sorted(common):
        src = Path("/usr/share/common-licenses") / name
        if src.is_file():
            (licences / "common-licenses").mkdir(exist_ok=True)
            shutil.copyfile(src, licences / "common-licenses" / name)

    listing = ["# bundled file\tUbuntu package\tversion\tsource package\tsource version"]
    listing += [f"{rel}\t" + "\t".join(packages[p]) for rel, p in rows]
    (licences / "bundled-libraries.tsv").write_text("\n".join(listing) + "\n")
    version = tar_path.name.removesuffix("-sources-appimage.tar").removeprefix("xmas-tree-")
    (licences / "SOURCES.txt").write_text(
        f"""This AppImage bundles libraries from Ubuntu. bundled-libraries.tsv names each bundled file, the Ubuntu package
and source package it comes from and their exact versions; <package>.copyright.txt has its licence, and
common-licenses/ the full texts those files refer to.
This software is based in part on the work of the Independent JPEG Group. Portions of this software are copyright (c) The FreeType Project (www.freetype.org). All rights reserved.
 The files were stripped and had their library search path
changed while being bundled; nothing else was modified.

The complete corresponding source of these libraries is in {tar_path.name}, attached to the same release as this
AppImage: https://github.com/d0br1n/christmas-tree/releases/tag/v{version}

The AppImage runtime (type2-runtime-LICENSE.txt) is from https://github.com/AppImage/type2-runtime/tree/20251108
"""
    )
    fetch_sources(sorted({(p[2], p[3]) for p in packages.values()}), tar_path)
    print(f"appimage_licences: {len(rows)} files from {len(packages)} packages")


if __name__ == "__main__":
    main()
