#!/usr/bin/env bash
# Renders the Rust side of the look comparison: tools/compare/out/<scenario>_<frame>.png (gitignored).
# usage: tools/compare/make.sh            (then serve the repo root and open tools/compare/index.html, see that file)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$here/out"
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
cd "$here/../../desklet"
cargo build -p render --release --example render_png
for sc in default bare; do
  for f in 0 17 74 203; do
    cargo run -q -p render --release --example render_png -- "$sc" "$f" "$here/out/${sc}_${f}.png"
  done
done
ls -l "$here/out"
