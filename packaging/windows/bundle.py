#!/usr/bin/env python3
"""The Windows bundle: what goes in it, and the sources it was built from.

    python bundle.py stage   --gtk C:\\gtk --redist CRTDIR --exe xmas-tree.exe --out DIR
    python bundle.py check   DIR
    python bundle.py sources --manifest DIR/licenses/gtk-runtime/manifest.json --out FILE.tar --cache DIR

`stage` takes GTK from an unpacked gvsbuild zip and fails on anything it cannot account for: an imported DLL that is
neither bundled nor part of Windows, a bundled DLL with no known source, a missing licence text. Layout (flat, so that
the portable zip has the program at its top): the program and DLLs in DIR, data in DIR/share, DIR/lib and DIR/etc.
GLib finds those next to its own DLL (gvsbuild's GLib strips only a trailing `bin` or `lib`), so nothing has to be set
in the environment.

Standard library only.
"""

import argparse
import ast
import concurrent.futures
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent

# The GTK the sources are derived for; move the version and the commit together with the workflows' GVSBUILD_VERSION.
GVSBUILD_VERSION = "2026.12.0"
GVSBUILD_COMMIT = "9c5bf707fba325fc4c8b25eebcacc19a825c7730"
GVSBUILD_REPO = "https://github.com/wingtk/gvsbuild"

# bundled DLL -> the gvsbuild project it is built from
DLL_PROJECT = {
    "atk-1.0-0.dll": "atk",
    "cairo-2.dll": "cairo",
    "cairo-gobject-2.dll": "cairo",
    "epoxy-0.dll": "libepoxy",
    "ffi-8.dll": "libffi",
    "fontconfig-1.dll": "fontconfig",
    "freetype-6.dll": "freetype",
    "fribidi-0.dll": "fribidi",
    "gdk-3-vs17.dll": "gtk3",
    "gdk_pixbuf-2.0-0.dll": "gdk-pixbuf",
    "gio-2.0-0.dll": "glib",
    "glib-2.0-0.dll": "glib",
    "gmodule-2.0-0.dll": "glib",
    "gobject-2.0-0.dll": "glib",
    "gtk-3-vs17.dll": "gtk3",
    "harfbuzz.dll": "harfbuzz",
    "iconv.dll": "win-iconv",
    "intl.dll": "gettext",
    "jpeg62.dll": "libjpeg-turbo",
    "libexpat.dll": "expat",
    "libpng16.dll": "libpng",
    "pango-1.0-0.dll": "pango",
    "pangocairo-1.0-0.dll": "pango",
    "pangoft2-1.0-0.dll": "pango",
    "pangowin32-1.0-0.dll": "pango",
    "pixman-1-0.dll": "pixman",
    "tiff.dll": "libtiff-4",
    "zlib1.dll": "zlib",
}
# linked statically into one of the DLLs above, or bundled as data: PCRE2 is inside glib
EXTRA_PROJECTS = ["pcre2", "adwaita-icon-theme", "hicolor-icon-theme"]

# Folders of the zip's licence texts (share/doc, share/licenses); packaging/windows/licences/<project> adds what the
# zip lacks, taken from the same source tarballs.
DOC_DIRS = {
    "libtiff-4": [],
    "freetype": [],
    "hicolor-icon-theme": [],
    "zlib": [],
    "adwaita-icon-theme": ["share/licenses/adwaita-icon-theme"],
}
LICENCE_NAMES = ("licen", "copying", "readme.ijg", "lgpl", "gpl-", "apache", "mit.txt", "mpl-", "afl", "cc0", "cc-by")

# DLLs that are part of every supported Windows. The Visual C++ runtime (vcruntime*, msvcp*) is not: it is bundled.
SYSTEM_DLLS = set(
    """advapi32 bcrypt bcryptprimitives comctl32 comdlg32 crypt32 d3d11 dnsapi dwmapi dwrite dxgi gdi32 hid imm32
    iphlpapi kernel32 msimg32 ntdll ole32 oleaut32 opengl32 rpcrt4 secur32 setupapi shcore shell32 shlwapi user32
    userenv usp10 uxtheme version winmm ws2_32""".split()
) - {""}
SYSTEM_PREFIXES = ("api-ms-win-", "ext-ms-")  # API sets (the C runtime's `api-ms-win-crt-*` is part of Windows 10)

SCHEMAS = ["ColorChooser", "Debug", "EmojiChooser", "FileChooser"]
# symbolic icons GTK's own widgets ask for: the build fails without them
REQUIRED_ICONS = [
    "color-select",
    "image-missing",
    "list-add",
    "object-select",
    "pan-down",
    "pan-end",
    "pan-up",
    "window-close",
]


def fail(why):
    sys.exit(f"bundle: {why}")


def is_system(dll):
    name = dll.lower()
    if name.startswith(SYSTEM_PREFIXES):
        return True
    return name == "winspool.drv" or (name.endswith(".dll") and name[:-4] in SYSTEM_DLLS)


def imports(path):
    """The DLL names in a 64-bit PE file's import and delay-load import tables."""
    data = Path(path).read_bytes()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe : pe + 4] != b"PE\0\0":
        fail(f"{path}: not a PE file")
    machine, sections = struct.unpack_from("<HH", data, pe + 4)
    opt_size = struct.unpack_from("<H", data, pe + 20)[0]
    opt = pe + 24
    if machine != 0x8664 or struct.unpack_from("<H", data, opt)[0] != 0x20B:
        fail(f"{path}: not an x86_64 binary")
    table = []
    for i in range(sections):
        s = opt + opt_size + 40 * i
        vsize, vaddr, rsize, raddr = struct.unpack_from("<IIII", data, s + 8)
        table.append((vaddr, max(vsize, rsize), raddr))

    def offset(rva):
        for vaddr, size, raddr in table:
            if vaddr <= rva < vaddr + size:
                return rva - vaddr + raddr
        fail(f"{path}: address {rva:#x} is in no section")

    def name(rva):
        start = offset(rva)
        return data[start : data.index(b"\0", start)].decode("ascii")

    found = []
    # data directory index, size of one entry, offset of the name's address in it
    for index, size, name_at in ((1, 20, 12), (13, 32, 4)):
        if struct.unpack_from("<I", data, opt + 108)[0] <= index:
            continue
        rva = struct.unpack_from("<I", data, opt + 112 + 8 * index)[0]
        if not rva:
            continue
        at = offset(rva)
        while True:
            entry_name = struct.unpack_from("<I", data, at + name_at)[0]
            if not entry_name:
                break
            found.append(name(entry_name))
            at += size
    return found


def closure(exe, search):
    """The DLLs `exe` needs, directly or not, from the `search` directories: {lower-case name: path}."""
    have = {}
    for directory in search:
        for f in sorted(Path(directory).iterdir()):
            if f.suffix.lower() == ".dll":
                have.setdefault(f.name.lower(), f)
    found, todo, missing = {}, [Path(exe)], {}
    while todo:
        binary = todo.pop()
        for dll in imports(binary):
            key = dll.lower()
            if is_system(key) or key in found:
                continue
            if key in have:
                found[key] = have[key]
                todo.append(have[key])
            else:
                missing.setdefault(dll, binary.name)
    if missing:
        fail("imported, but neither bundled nor part of Windows: " + ", ".join(f"{d} (by {b})" for d, b in missing.items()))
    return found


def check(root):
    """Every import of every binary in the bundle is in the bundle's top directory (where the loader looks) or Windows."""
    root = Path(root)
    here = {f.name.lower() for f in root.iterdir() if f.suffix.lower() == ".dll"}
    binaries = [f for f in root.rglob("*") if f.suffix.lower() in (".exe", ".dll") and not f.name.startswith("unins")]
    bad = [f"{d} (by {f.name})" for f in binaries for d in imports(f) if d.lower() not in here and not is_system(d)]
    if not binaries or bad:
        fail("imports not satisfied: " + (", ".join(bad) or "no binaries"))
    print(f"imports: {len(binaries)} binaries, all satisfied by the bundle or Windows")


def run(args, env=None):
    result = subprocess.run([str(a) for a in args], env=env, capture_output=True, text=True, errors="replace")
    if result.returncode:
        fail(f"{' '.join(str(a) for a in args)} exited with {result.returncode}: {result.stdout}{result.stderr}")


def schemas(gtk, out, env):
    """GTK 3's own settings schemas, compiled (a missing one aborts the program when its dialog opens)."""
    target = out / "share" / "glib-2.0" / "schemas"
    target.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        for name in SCHEMAS:
            shutil.copy(gtk / "share" / "glib-2.0" / "schemas" / f"org.gtk.Settings.{name}.gschema.xml", tmp)
        run([gtk / "bin" / "glib-compile-schemas.exe", "--strict", f"--targetdir={target}", tmp], env)
    if b"org.gtk.Settings.ColorChooser" not in (target / "gschemas.compiled").read_bytes():
        fail("the compiled schemas have no org.gtk.Settings.ColorChooser")


def icons(gtk, out, env):
    """Adwaita without SVG: GTK reads `NAME-symbolic.symbolic.png`, so the symbolic icons are rendered to that here and
    the bundle needs no SVG loader (and no librsvg)."""
    source = gtk / "share" / "icons" / "Adwaita"
    target = out / "share" / "icons" / "Adwaita"
    target.mkdir(parents=True)
    shutil.copytree(source / "16x16", target / "16x16")
    jobs, contexts = [], set()
    for svg in sorted((source / "symbolic").rglob("*.svg")):
        context = svg.parent.name
        contexts.add(context)
        for size in (16, 32):
            directory = target / f"{size}x{size}" / context
            directory.mkdir(parents=True, exist_ok=True)
            jobs.append([gtk / "bin" / "gtk-encode-symbolic-svg.exe", "-o", directory, svg, f"{size}x{size}"])
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count() or 4) as pool:
        list(pool.map(lambda j: run(j, env), jobs))
    for name in REQUIRED_ICONS:
        for size in (16, 32):
            if not list((target / f"{size}x{size}").rglob(f"{name}-symbolic.symbolic.png")):
                fail(f"no {size}x{size} symbolic icon {name}")

    # the theme's index, listing only the directories that are here
    head, *blocks = (source / "index.theme").read_text(encoding="utf-8").split("\n[")
    sections = {b.split("]", 1)[0]: "[" + b.rstrip() for b in blocks}
    for context in contexts:
        small = sections.get(f"16x16/{context}") or f"[16x16/{context}]\nContext={context}\nSize=16\nType=Fixed"
        sections[f"16x16/{context}"] = small
        sections[f"32x32/{context}"] = small.replace(f"[16x16/{context}]", f"[32x32/{context}]").replace(
            "Size=16", "Size=32"
        )
    directories = sorted(n for n in sections if (target / n).is_dir())
    lines = [
        "Directories=" + ",".join(directories) if line.startswith("Directories=") else line
        for line in head.splitlines()
        if not line.startswith("ScaledDirectories=")
    ]
    text = "\n".join(lines) + "\n\n" + "\n\n".join(sections[d] for d in directories) + "\n"
    (target / "index.theme").write_text(text, encoding="utf-8", newline="\n")

    hicolor = out / "share" / "icons" / "hicolor"
    hicolor.mkdir(parents=True)
    shutil.copy(gtk / "share" / "icons" / "hicolor" / "index.theme", hicolor)


def licences(gtk, out, projects):
    top = out / "licenses" / "gtk-runtime"
    for project in projects:
        target = top / project
        target.mkdir(parents=True)
        found = []
        for doc in DOC_DIRS.get(project, [f"share/doc/{project}"]):
            directory = gtk / doc
            if directory.is_dir():
                found += [
                    f
                    for f in directory.iterdir()
                    if f.is_file() and (any(n in f.name.lower() for n in LICENCE_NAMES) or project == "zlib")
                ]
        kept = HERE / "licences" / project
        if kept.is_dir():
            found += [f for f in kept.iterdir() if f.is_file()]
        if not found:
            fail(f"no licence text for {project}")
        for f in found:
            shutil.copy(f, target / f.name)


def check_pin():
    """The workflows download the GTK; the version pinned there must be the one the sources are derived for."""
    pins = []
    for f in sorted((HERE.parent.parent / ".github").rglob("*.yml")):
        pins += re.findall(r'GVSBUILD_VERSION:\s*"?([0-9][0-9.]*)', f.read_text(encoding="utf-8"))
    if not pins or set(pins) != {GVSBUILD_VERSION}:
        fail(f".github pins gvsbuild {pins}, bundle.py {GVSBUILD_VERSION}: move its version and commit together")


def stage(gtk, redist, exe, out):
    gtk, out = Path(gtk).resolve(), Path(out).resolve()
    check_pin()
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)

    needed = closure(exe, [gtk / "bin"] + ([Path(redist)] if redist else []))
    projects, microsoft = set(EXTRA_PROJECTS), []
    for key, path in sorted(needed.items()):
        if redist and path.parent == Path(redist):
            microsoft.append(path.name)
        elif key in DLL_PROJECT:
            projects.add(DLL_PROJECT[key])
        else:
            fail(f"{path.name} has no known source: add it to DLL_PROJECT")
        shutil.copy(path, out / path.name)
    shutil.copy(exe, out / "xmas-tree.exe")

    env = dict(os.environ, PATH=str(gtk / "bin") + os.pathsep + os.environ.get("PATH", ""))
    schemas(gtk, out, env)
    icons(gtk, out, env)
    # no loader modules: PNG and JPEG are built into gdk-pixbuf. An empty list, so it has a file to read.
    cache = out / "lib" / "gdk-pixbuf-2.0" / "2.10.0" / "loaders.cache"
    cache.parent.mkdir(parents=True)
    cache.write_text("# no loader modules: the formats used are built in\n")
    shutil.copytree(gtk / "etc" / "fonts", out / "etc" / "fonts")
    licences(gtk, out, sorted(projects))

    manifest = {
        "gvsbuild": GVSBUILD_VERSION,
        "commit": GVSBUILD_COMMIT,
        "projects": sorted(projects),
        "dlls": {p.name: DLL_PROJECT.get(k, "Microsoft Visual C++ runtime") for k, p in sorted(needed.items())},
    }
    top = out / "licenses" / "gtk-runtime"
    (top / "manifest.json").write_text(json.dumps(manifest, indent=1) + "\n", newline="\n")
    check(out)
    print(f"stage: {len(needed)} DLLs ({', '.join(microsoft) or 'no VC runtime'} from the Visual C++ redistributable)")
    print("stage: xmas-tree.exe imports " + ", ".join(sorted(imports(out / "xmas-tree.exe"), key=str.lower)))


def recipes(repo):
    """Every project of a gvsbuild checkout, read from its recipes without running them."""
    found = {}
    for f in sorted((Path(repo) / "gvsbuild" / "projects").glob("*.py")):
        for node in ast.parse(f.read_text(encoding="utf-8")).body:
            if not isinstance(node, ast.ClassDef):
                continue
            for call in ast.walk(node):
                if isinstance(call, ast.Call) and getattr(call.func, "attr", "") == "__init__":
                    name = next((a.value for a in call.args if isinstance(a, ast.Constant)), None)
                    values = {k.arg: k.value.value for k in call.keywords if isinstance(k.value, ast.Constant)}
                    if name:
                        found[name] = values
    return found


def source_of(recipe):
    """(url, file name, sha256) of a recipe's source tarball, formatted as gvsbuild formats them."""
    version = recipe["version"]
    major, minor, micro = (version.split(".") + ["", ""])[:3]
    values = {"version": version, "major": major, "minor": minor, "micro": micro}
    url = recipe["archive_url"].format(**values)
    name = recipe.get("archive_filename", "").format(**values) or url.rsplit("/", 1)[1]
    return url, name, recipe["hash"]


def sha256(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def fetch(url, path, digest):
    if path.is_file() and sha256(path) == digest:
        return
    urls = [url]
    if url.startswith("http://"):
        urls.insert(0, "https://" + url[len("http://") :])
    if "/gnu/gettext/" in url:
        urls.append("https://ftp.gnu.org/gnu/gettext/" + path.name)
    errors = []
    for attempt in range(3):
        for u in urls:
            try:
                request = urllib.request.Request(u, headers={"User-Agent": "packaging-script"})
                with urllib.request.urlopen(request, timeout=120) as r, open(path, "wb") as f:
                    shutil.copyfileobj(r, f)
                if sha256(path) == digest:
                    return
                errors.append(f"{u}: checksum {sha256(path)}, expected {digest}")
            except OSError as e:
                errors.append(f"{u}: {e}")
        time.sleep(10 * (attempt + 1))
    fail("cannot download " + path.name + "\n" + "\n".join(errors))


def sources(manifest, out, cache):
    manifest = json.loads(Path(manifest).read_text())
    cache, out = Path(cache).resolve(), Path(out).resolve()
    cache.mkdir(parents=True, exist_ok=True)
    out.parent.mkdir(parents=True, exist_ok=True)

    repo = cache / f"gvsbuild-{GVSBUILD_VERSION}"
    if not repo.is_dir():
        run(["git", "clone", "-q", "-c", "core.autocrlf=false", "--depth", "1", "--branch", GVSBUILD_VERSION,
             GVSBUILD_REPO, repo])
    head = subprocess.check_output(["git", "-C", str(repo), "rev-parse", "HEAD"], text=True).strip()
    if head != GVSBUILD_COMMIT:
        fail(f"gvsbuild {GVSBUILD_VERSION} is at {head}, not {GVSBUILD_COMMIT}")
    top = out.name.removesuffix(".tar")
    recipe_tar = cache / f"gvsbuild-{GVSBUILD_VERSION}.tar"
    run(["git", "-C", repo, "-c", "core.autocrlf=false", "archive", f"--prefix=gvsbuild-{GVSBUILD_VERSION}/",
         "-o", recipe_tar, "HEAD"])

    known = recipes(repo)
    lines = [
        f"The sources of the GTK libraries and icons in the Windows downloads of xmas-tree.\n\n"
        f"They are the binaries of gvsbuild {GVSBUILD_VERSION} ({GVSBUILD_REPO}, commit {GVSBUILD_COMMIT}),\n"
        f"built from the upstream archives in upstream/ with the recipes and patches in\n"
        f"gvsbuild-{GVSBUILD_VERSION}.tar (gvsbuild/projects, gvsbuild/patches). The symbolic icons of\n"
        "adwaita-icon-theme are additionally rendered to PNG by packaging/windows/bundle.py.\n\n"
        "project  version  file  sha256  url\n"
    ]
    files = []
    for project in manifest["projects"]:
        if project not in known:
            fail(f"gvsbuild has no recipe for {project}")
        url, name, digest = source_of(known[project])
        fetch(url, cache / name, digest)
        files.append(cache / name)
        lines.append(f"{project}  {known[project]['version']}  {name}  {digest}  {url}\n")
        print(f"sources: {project} {known[project]['version']} verified")

    readme = cache / "README.txt"
    readme.write_text("".join(lines), newline="\n")
    with tarfile.open(out, "w") as tar:
        tar.add(readme, f"{top}/README.txt")
        tar.add(recipe_tar, f"{top}/{recipe_tar.name}")
        for f in files:
            tar.add(f, f"{top}/upstream/{f.name}")
    print(f"sources: {out} ({out.stat().st_size / 1e6:.0f} MB)")


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    s = commands.add_parser("stage")
    for flag in ("--gtk", "--exe", "--out"):
        s.add_argument(flag, required=True)
    s.add_argument("--redist", default="")
    commands.add_parser("check").add_argument("root")
    s = commands.add_parser("sources")
    for flag in ("--manifest", "--out", "--cache"):
        s.add_argument(flag, required=True)
    args = vars(parser.parse_args())
    command = args.pop("command")
    {"stage": stage, "check": check, "sources": sources}[command](**args)


if __name__ == "__main__":
    main()
