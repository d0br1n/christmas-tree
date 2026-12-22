#!/usr/bin/env python3
"""The parts of package.sh that are about the Mach-O files and about where each bundled library came from.

    bundle.py closure APP PREFIX MANIFEST [--cellar DIR]   copy the library closure into APP and rewrite the names
    bundle.py machos APP                                   every Mach-O file under Contents/Frameworks
    bundle.py check APP FORBIDDEN_PREFIX...                no reference leaves the bundle or the system
    bundle.py minos APP                                    the highest minimum macOS of all Mach-O files
    bundle.py sources MANIFEST LICENCES_DIR SOURCES_TAR    licence texts into the app, source code into the archive

Without --cellar, PREFIX is a conda environment; with it, a Homebrew prefix. OTOOL and INSTALL_NAME_TOOL name the
tools. Python 3.9, standard library only.
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import urllib.parse
from pathlib import Path

OTOOL = os.environ.get("OTOOL", "otool")
INSTALL_NAME_TOOL = os.environ.get("INSTALL_NAME_TOOL", "install_name_tool")
HERE = Path(__file__).resolve().parent

MAGICS = {b"\xfe\xed\xfa\xce", b"\xfe\xed\xfa\xcf", b"\xce\xfa\xed\xfe", b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe"}
LOADS = {"LC_LOAD_DYLIB", "LC_LOAD_WEAK_DYLIB", "LC_REEXPORT_DYLIB", "LC_LAZY_LOAD_DYLIB", "LC_LOAD_UPWARD_DYLIB"}
SYSTEM = ("/usr/lib/", "/System/Library/")
LICENCE_NAME = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense|lgpl|gpl|ftl|authors)", re.I)


def die(message):
    sys.exit("bundle: " + message)


def is_macho(path):
    if path.is_symlink() or not path.is_file():
        return False
    with open(path, "rb") as f:
        return f.read(4) in MAGICS


def machos(root):
    return sorted(p for p in root.rglob("*") if is_macho(p))


def load_commands(path):
    """`{"id": name|None, "loads": [names], "rpaths": [paths], "minos": "x.y"|None}` of a thin Mach-O file."""
    text = subprocess.check_output([OTOOL, "-l", str(path)], universal_newlines=True)
    info = {"id": None, "loads": [], "rpaths": [], "minos": None}
    command = None
    for line in text.splitlines():
        words = line.split()
        if len(words) < 2:
            continue
        key = words[0]
        if key == "cmd":
            command = words[1]
        elif key == "name" and command in LOADS | {"LC_ID_DYLIB"}:
            name = line.strip()[len("name ") :].rsplit(" (offset", 1)[0]
            if command == "LC_ID_DYLIB":
                info["id"] = name
            else:
                info["loads"].append(name)
        elif key == "path" and command == "LC_RPATH":
            info["rpaths"].append(line.strip()[len("path ") :].rsplit(" (offset", 1)[0])
        elif (key == "minos" and command == "LC_BUILD_VERSION") or (
            key == "version" and command == "LC_VERSION_MIN_MACOSX"
        ):
            info["minos"] = words[1]
    return info


def is_system(name):
    return name.startswith(SYSTEM)


def expand(path, loader_dir, exe_dir):
    return path.replace("@loader_path", str(loader_dir)).replace("@executable_path", str(exe_dir))


def resolve(name, loader, loader_info, exe_dir, exe_rpaths, prefix):
    """The file a load command of `loader` (at its original place) means, or None."""
    if name.startswith("@rpath/"):
        rest = name[len("@rpath/") :]
        dirs = [expand(r, loader.parent, exe_dir) for r in loader_info["rpaths"] + exe_rpaths]
        dirs += [str(loader.parent), str(prefix / "lib")]
        candidates = [Path(d) / rest for d in dirs]
    else:
        candidates = [Path(expand(name, loader.parent, exe_dir))]
    for c in candidates:
        if c.is_file():
            return c.resolve()
    return None


class Owners:
    """Which package a file of the GTK installation belongs to."""

    def __init__(self, prefix, cellar):
        self.prefix = prefix.resolve()
        self.cellar = cellar.resolve() if cellar else None
        self.files = {}
        if not cellar:
            for meta in sorted((self.prefix / "conda-meta").glob("*.json")):
                record = json.loads(meta.read_text())
                package = {
                    "name": record["name"],
                    "version": record["version"],
                    "kind": "conda",
                    "dir": record["extracted_package_dir"],
                }
                for f in record["files"]:
                    path = self.prefix / f
                    if path.is_file() and not path.is_symlink():
                        self.files[str(path.resolve())] = package

    def of(self, path):
        if not self.cellar:
            return self.files.get(str(path))
        try:
            name, version = path.relative_to(self.cellar).parts[:2]
        except ValueError:
            return None
        return {"name": name, "version": version, "kind": "brew", "dir": str(self.cellar / name / version)}


def change(path, args):
    result = subprocess.run(
        [INSTALL_NAME_TOOL] + args + [str(path)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True
    )
    # it warns that the signature is now invalid; the bundle is signed afterwards
    if result.returncode != 0:
        die(
            "install_name_tool {} {} failed: {}\n(if the load commands do not fit, link with "
            "-C link-arg=-Wl,-headerpad_max_install_names)".format(" ".join(args), path, result.stderr.strip())
        )


def closure(app, prefix, cellar, manifest):
    exe = app / "Contents" / "MacOS" / "xmas-tree"
    frameworks = app / "Contents" / "Frameworks"
    frameworks.mkdir(parents=True, exist_ok=True)
    owners = Owners(prefix, cellar)
    exe_info = load_commands(exe)
    exe_rpaths = exe_info["rpaths"]
    names = {}  # original real file -> name in Frameworks
    taken = {}  # name in Frameworks -> original real file
    packages = {}  # name in Frameworks -> package
    todo = [(exe, exe, exe_info)]  # (original place, bundled file, load commands)
    jobs = []
    while todo:
        original, bundled, info = todo.pop(0)
        changes = []
        for name in info["loads"]:
            if is_system(name):
                continue
            found = resolve(name, original, info, exe.parent, exe_rpaths, prefix)
            if found is None:
                die("{} needs {}, which was not found".format(original, name))
            if found not in names:
                owner = owners.of(found)
                if owner is None:
                    die("{} (needed by {}) belongs to no known package".format(found, original))
                its = load_commands(found)
                new = Path(its["id"] or found.name).name
                if new in taken:
                    die("two libraries are called {}: {} and {}".format(new, taken[new], found))
                names[found], taken[new], packages[new] = new, found, owner
                copy = frameworks / new
                shutil.copyfile(str(found), str(copy))
                copy.chmod(0o755)
                todo.append((found, copy, its))
            base = "@executable_path/../Frameworks/" if bundled == exe else "@loader_path/"
            changes += ["-change", name, base + names[found]]
        jobs.append((bundled, info, changes))
    for bundled, info, changes in jobs:
        args = list(changes)
        if info["id"]:
            args += ["-id", "@executable_path/../Frameworks/" + bundled.name]
        for rpath in info["rpaths"]:
            args += ["-delete_rpath", rpath]
        if args:
            change(bundled, args)
    manifest.write_text(
        json.dumps({n: dict(packages[n], origin=str(taken[n])) for n in sorted(packages)}, indent=1) + "\n"
    )
    print("bundle: {} libraries".format(len(packages)))
    for n in sorted(packages):
        print("  {:40} {} {}  <- {}".format(n, packages[n]["name"], packages[n]["version"], taken[n]))


def check(app, forbidden):
    contents = app / "Contents"
    bad = []
    for f in machos(contents):
        info = load_commands(f)
        for name in info["loads"]:
            if is_system(name):
                continue
            if name.startswith("@loader_path/"):
                target = f.parent / name[len("@loader_path/") :]
            elif name.startswith("@executable_path/"):
                target = contents / "MacOS" / name[len("@executable_path/") :]
            else:
                bad.append("{}: loads {}".format(f.name, name))
                continue
            if not target.is_file():
                bad.append("{}: loads {}, which is not in the bundle".format(f.name, name))
        for name in info["loads"] + info["rpaths"] + [info["id"] or ""]:
            if name.startswith("@@") or any(name.startswith(p.rstrip("/") + "/") for p in forbidden):
                bad.append("{}: still refers to {}".format(f.name, name))
        if info["rpaths"]:
            bad.append("{}: still has rpaths {}".format(f.name, info["rpaths"]))
    if bad:
        die("the bundle is not self-contained:\n  " + "\n  ".join(bad))
    print("bundle: {} Mach-O files, all self-contained".format(len(machos(contents))))


def version_key(v):
    parts = [int(x) for x in v.split(".")]
    return parts + [0] * (3 - len(parts))


def minos(app):
    found = []
    for f in machos(app / "Contents"):
        v = load_commands(f)["minos"]
        if v is None:
            die("{} states no minimum macOS version".format(f))
        found.append((v, f.name))
    found.sort(key=lambda x: (version_key(x[0]), x[1]))
    for v, name in found:
        print("  minos {:8} {}".format(v, name), file=sys.stderr)
    print(found[-1][0])


# --- licences and sources ---


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


GNU_MIRRORS = (
    "https://ftpmirror.gnu.org/",
    "https://mirrors.kernel.org/gnu/",
    "https://mirrors.ocf.berkeley.edu/gnu/",
    "https://ftp.fau.de/gnu/",
)


def mirrors(urls):
    out = list(urls)
    for u in urls:
        # ftp.gnu.org is often unreachable from the CI's Intel Macs; the checksum is what is trusted
        for gnu in GNU_MIRRORS:
            out += [re.sub(r"^https?://ftp(mirror)?\.gnu\.org/(pub/)?(gnu/)?", gnu, u)]
        out += [re.sub(r"^https?://(ftp\.gnome\.org/pub/(gnome|GNOME))/", "https://download.gnome.org/", u)]
    return list(dict.fromkeys(out))


def download(urls, digest, directory):
    """The file at one of `urls` with the SHA-256 `digest`, in `directory`."""
    directory.mkdir(parents=True, exist_ok=True)
    name = urllib.parse.unquote(urllib.parse.urlparse(urls[0]).path.rstrip("/").split("/")[-1]) or digest
    if "?" in urls[0] and not name.endswith((".patch", ".diff")):
        name = digest[:12] + ".patch"
    target = directory / name
    if target.exists() and sha256(target) != digest:
        target = directory / (digest[:12] + "-" + name)
    if target.exists() and sha256(target) == digest:
        return target
    for url in mirrors(urls):
        print("bundle: fetching " + url)
        sys.stdout.flush()
        got = subprocess.call(
            ["curl", "-sSfL", "--retry", "3", "--connect-timeout", "30", "--max-time", "900", "-o", str(target), url]
        )
        if got == 0:
            if sha256(target) == digest:
                return target
            print("bundle: checksum mismatch from {}: {}".format(url, sha256(target)))
    die("could not fetch a file with sha256 {} from {}".format(digest, ", ".join(urls)))


def conda_sources(recipe_text):
    """`[([urls], sha256)]` from the `source` sections of a rendered conda recipe (meta.yaml or recipe.yaml)."""
    entries = []
    indent = None
    current = None
    listing = False
    for line in recipe_text.splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        here = len(line) - len(line.lstrip())
        if indent is not None and (here < indent or (here == indent and not stripped.startswith("-"))):
            indent, listing = None, False
        if indent is None:
            if re.match(r"^(- )?(source|finalized_sources):\s*$", stripped):
                indent = here
                current = None
            continue
        item = stripped[2:].strip() if stripped.startswith("- ") else stripped
        if listing and stripped.startswith("- ") and re.match(r"^(https?|ftp)://", item):
            current[0].append(item.strip("'\""))
            continue
        listing = False
        key, _, value = item.partition(":")
        value = value.strip().strip("'\"")
        if key == "url":
            if current is None or current[0]:
                current = [[], None]
                entries.append(current)
            if value:
                current[0].append(value)
            else:
                listing = True
        elif key == "sha256" and current is not None:
            current[1] = value
    seen, out = set(), []
    for urls, digest in entries:
        if not digest:
            die("a source without a sha256: {}".format(urls))
        if digest not in seen:
            seen.add(digest)
            out.append((urls, digest))
    return out


def brew_sources(formula_text):
    """From a formula: `(files, locals)`, where files are `([urls], sha256)` of the source, resources and patches,
    and locals are the patch files the formula keeps in its tap."""
    files, local, stack = [], [], []
    stable = {"urls": [], "sha": None}
    for line in formula_text.splitlines():
        stripped = line.strip()
        if stripped == "__END__":
            break
        here = len(line) - len(line.lstrip())
        heredoc = stack and stack[-1][1] == "heredoc"
        if heredoc:
            if stripped == stack[-1][0]:
                stack.pop()
            continue
        opened = re.search(r"<<[~-]([A-Z_]+)", stripped)
        if opened:
            stack.append((opened.group(1), "heredoc", None))
            continue
        block = re.match(r"^([a-z_]+)\b.*\bdo(\s*\|.*\|)?$", stripped)
        if block and not stripped.startswith(("if ", "unless ")):
            # a resource only the tests use is no part of the library
            kind = "test" if ":test" in stripped else block.group(1)
            stack.append((here, kind, {"urls": [], "sha": None}))
            continue
        if stripped == "end" and stack and stack[-1][0] == here:
            _, kind, data = stack.pop()
            if kind in ("patch", "resource") and data and data["urls"]:
                files.append((data["urls"], data["sha"]))
            continue
        kinds = [k for _, k, _ in stack]
        if any(k in ("on_linux", "head", "livecheck", "bottle", "test") for k in kinds):
            continue
        target = None
        if kinds and kinds[-1] in ("patch", "resource"):
            target = stack[-1][2]
        elif (not kinds and here == 2) or (kinds and kinds[-1] in ("stable", "on_macos")):
            target = stable
        url = re.match(r'^(url|mirror)\s+"([^"]+)"', stripped)
        sha = re.match(r'^sha256\s+"([0-9a-f]{64})"', stripped)
        keep = re.match(r'^file\s+"([^"]+)"', stripped)
        if keep and kinds and kinds[-1] == "patch":
            local.append(keep.group(1))
        elif target is not None and url:
            target["urls"].append(url.group(2))
        elif target is not None and sha:
            target["sha"] = sha.group(1)
    files.insert(0, (stable["urls"], stable["sha"]))
    for urls, digest in files:
        if not urls or not digest:
            die("a source without a url and sha256 in the formula: {}".format(urls))
    return files, local


def licence_members(archive, directory):
    """Copy the licence files near the top of a source archive into `directory`."""
    if not tarfile.is_tarfile(str(archive)):
        return
    with tarfile.open(str(archive)) as tar:
        for member in tar.getmembers():
            parts = Path(member.name).parts
            if not member.isfile() or len(parts) > 4 or ".." in parts or member.size > 1 << 20:
                continue
            named = LICENCE_NAME.match(parts[-1]) and not parts[-1].endswith((".c", ".h", ".py", ".in", ".am", ".build"))
            if named or "LICENSES" in parts[1:-1]:
                directory.mkdir(parents=True, exist_ok=True)
                flat = "_".join(parts[1:]) or parts[-1]
                (directory / flat).write_bytes(tar.extractfile(member).read())


def conda_package(package, licences, sources):
    info = Path(package["dir"]) / "info"
    recipe = info / "recipe"
    rendered = next((recipe / n for n in ("rendered_recipe.yaml", "meta.yaml") if (recipe / n).is_file()), None)
    if rendered is None:
        die("{}: no rendered recipe in {}".format(package["name"], recipe))
    shutil.copytree(str(recipe), str(sources / "recipe"))
    found = conda_sources(rendered.read_text(errors="replace"))
    if not found:
        die("{}: its recipe names no source".format(package["name"]))
    if (info / "licenses").is_dir():
        shutil.copytree(str(info / "licenses"), str(licences))
    return found


def brew_package(package, licences, sources):
    keg = Path(package["dir"])
    formula = keg / ".brew" / (package["name"] + ".rb")
    if not formula.is_file():
        die("{}: no formula at {}".format(package["name"], formula))
    (sources / "recipe").mkdir(parents=True)
    shutil.copy(str(formula), str(sources / "recipe"))
    found, local = brew_sources(formula.read_text())
    if local:
        receipt = json.loads((keg / "INSTALL_RECEIPT.json").read_text())
        # bottles installed through Homebrew's API record no tap commit; the tap's current one holds the same patch
        head = receipt["source"].get("tap_git_head") or "HEAD"
        for path in local:
            out = sources / "recipe" / path
            out.parent.mkdir(parents=True, exist_ok=True)
            url = "https://raw.githubusercontent.com/Homebrew/homebrew-core/{}/{}".format(head, path)
            if subprocess.call(["curl", "-sSfL", "--retry", "3", "-o", str(out), url]) != 0:
                die("{}: could not fetch its patch {}".format(package["name"], url))
    for f in keg.iterdir():
        if f.is_file() and LICENCE_NAME.match(f.name):
            licences.mkdir(parents=True, exist_ok=True)
            shutil.copy(str(f), str(licences / f.name))
    return found


def sources(manifest, licences, archive):
    cache = Path(os.environ.get("SOURCE_CACHE") or manifest.parent / "source-cache")
    top = archive.name[: -len(".tar")]
    stage = archive.parent / top
    if stage.exists():
        shutil.rmtree(str(stage))
    stage.mkdir(parents=True)
    packages = {}
    for library, p in json.loads(manifest.read_text()).items():
        entry = packages.setdefault(p["name"] + "-" + p["version"], dict(p, libraries=[]))
        entry["libraries"].append(library)
    icons = json.loads((HERE / "icons" / "SOURCE.json").read_text())
    packages[icons["name"] + "-" + icons["version"]] = dict(
        icons, kind="icons", libraries=["icons converted to PNG with: " + icons["made"]]
    )
    index = ["Source code of what is bundled in Xmas Tree for macOS, besides the program itself and its Rust crates.\n"]
    for key in sorted(packages):
        p = packages[key]
        out, lic = stage / key, licences / key
        if p["kind"] == "conda":
            found = conda_package(p, lic, out)
        elif p["kind"] == "brew":
            found = brew_package(p, lic, out)
        else:
            found = [([p["url"]], p["sha256"])]
        out.mkdir(exist_ok=True)
        index.append("\n{}\n  for: {}\n".format(key, ", ".join(p["libraries"])))
        for urls, digest in found:
            got = download(urls, digest, cache / key)
            shutil.copy(str(got), str(out / got.name))
            index.append("  {}  sha256 {}\n  from {}\n".format(got.name, digest, urls[0]))
            # a conda package carries its own licence files; the others may have gaps the source fills
            if p["kind"] != "conda" or not lic.is_dir():
                licence_members(got, lic)
        if not lic.is_dir() or not any(lic.rglob("*")):
            die("{}: no licence text found".format(key))
    (stage / "README.txt").write_text("".join(index))
    with tarfile.open(str(archive), "w") as tar:
        tar.add(str(stage), arcname=top)
    shutil.rmtree(str(stage))
    print("bundle: sources of {} packages in {}".format(len(packages), archive))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["closure", "machos", "check", "minos", "sources"])
    parser.add_argument("paths", nargs="+")
    parser.add_argument("--cellar")
    args = parser.parse_args()
    paths = [Path(p) for p in args.paths]
    if args.command == "closure":
        closure(paths[0], paths[1], Path(args.cellar) if args.cellar else None, paths[2])
    elif args.command == "machos":
        for f in machos(paths[0] / "Contents" / "Frameworks"):
            print(f)
    elif args.command == "check":
        check(paths[0], args.paths[1:])
    elif args.command == "minos":
        minos(paths[0])
    else:
        sources(paths[0], paths[1], paths[2])


if __name__ == "__main__":
    main()
