#!/usr/bin/env python3
"""Write the notices every download carries: this program's licence, the embedded fonts', the adapted maths code's and
those of the Rust crates compiled into the program. Bundled shared libraries are each packaging script's own job.

    python3 packaging/notices.py OUTDIR RUST_TARGET_TRIPLE
"""

import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DESKLET = ROOT / "desklet"
NAMES = re.compile(r"^(licen[cs]e|copying|notice|unlicense|copyright)", re.I)


def shipped_crates(target):
    """The packages linked into the program for `target`: normal dependencies of `app`, no dev or build ones."""
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
            cwd=DESKLET,
        )
    )
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    seen, todo = set(), [i for i in meta["workspace_members"] if packages[i]["name"] == "app"]
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for dep in nodes[i]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    return sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"]))


def main():
    out, target = Path(sys.argv[1]), sys.argv[2]
    out.mkdir(parents=True, exist_ok=True)
    shutil.copy(ROOT / "LICENSE", out / "LICENSE.txt")
    fonts = DESKLET / "render" / "fonts"
    for name in ("JetBrainsMono-OFL.txt", "DejaVu-LICENSE.txt", "DejaVu-AUTHORS.txt"):
        shutil.copy(fonts / name, out / name)
    shutil.copy(DESKLET / "app" / "fonts" / "Gabarito-OFL.txt", out / "Gabarito-OFL.txt")
    shutil.copy(DESKLET / "engine" / "licenses" / "ARM-optimized-routines.LICENSE", out / "ARM-optimized-routines.txt")
    header = []
    for line in (DESKLET / "engine" / "src" / "fdlibm_trig.rs").read_text().splitlines():
        if not line.startswith("//!"):
            break
        header.append(line[3:].strip())
    fdlibm = "\n".join(header) + "\n"
    if "Sun Microsystems" not in fdlibm:
        sys.exit("notices: the fdlibm notice is not where it was")
    (out / "fdlibm.txt").write_text(fdlibm)

    missing = []
    parts = ["Rust crates compiled into xmas-tree, with the licence files each one ships.\n"]
    for p in shipped_crates(target):
        parts.append(f"\n{'=' * 78}\n{p['name']} {p['version']}  ({p['license']})\n{p.get('repository') or ''}\n")
        files = sorted(f for f in Path(p["manifest_path"]).parent.iterdir() if f.is_file() and NAMES.match(f.name))
        if not files:
            # kept here for crates that publish none
            files = [f for f in [ROOT / "packaging" / "crate-licences" / f"{p['name']}.txt"] if f.is_file()]
        if not files:
            missing.append(f"{p['name']} {p['version']}")
        for f in files:
            parts.append(f"\n--- {f.name}\n{f.read_text(errors='replace')}")
    if missing:
        sys.exit("notices: no licence file in: " + ", ".join(missing))
    (out / "rust-crates.txt").write_text("".join(parts))


if __name__ == "__main__":
    main()
