# Embedded fonts

| File | Font | Source | Licence |
|------|------|--------|---------|
| `JetBrainsMono-Regular.ttf`, `JetBrainsMono-Bold.ttf` | JetBrains Mono 2.304 | https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304 (`fonts/ttf/`) | SIL OFL 1.1 — `JetBrainsMono-OFL.txt` |
| `DejaVuSansMono.ttf`, `DejaVuSansMono-Bold.ttf` | DejaVu Sans Mono (Debian `fonts-dejavu-mono`) | `/usr/share/fonts/truetype/dejavu/` | Bitstream Vera / DejaVu (public-domain changes) — `DejaVu-LICENSE.txt` (Debian copyright file), `DejaVu-AUTHORS.txt` |

The fonts are embedded unmodified with `include_bytes!` (see `src/atlas.rs`).
