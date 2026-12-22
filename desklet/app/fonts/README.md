# Embedded UI font

| File | Font | Source | Licence |
|------|------|--------|---------|
| `Gabarito-Medium.ttf`, `Gabarito-Bold.ttf`, `Gabarito-ExtraBold.ttf` | Gabarito | https://github.com/naipefoundry/gabarito, commit `1f3fb39d6449eefa880543f109f33ede0cd4064f` (`fonts/ttf/`) | SIL OFL 1.1 — `Gabarito-OFL.txt` |

The decorator's panel uses it (weights 500, 700 and 800). The files are embedded unmodified with `include_bytes!` and
given to Pango for this process only, when the decorator opens (`platform::add_fonts`): from memory on Linux, from
copies in `%LOCALAPPDATA%\xmas-tree\fonts` on Windows and `~/Library/Caches/xmas-tree/fonts` on macOS. Where that fails the panel uses the system's sans-serif font.
