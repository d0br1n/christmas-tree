#!/usr/bin/env python3
"""Make the app icons from the widget's own artwork. Needs Pillow; the results are committed.

    cd desklet && cargo run --release -p render --example render_png -- default 40 /tmp/tree.png
    python3 ../packaging/icons/make_icons.py /tmp/tree.png

64 px and up are a square crop of that render. Below that the glyphs turn to mush, so the small sizes are drawn from
the same shapes in the same colours: night sky, tree, star, baubles.
"""

import sys
from pathlib import Path

from PIL import Image, ImageDraw

OUT = Path(__file__).resolve().parent
BIG = (64, 128, 256, 512, 1024)
SMALL = (16, 24, 32, 48)
SKY_TOP, SKY_BOTTOM = (8, 12, 30), (32, 44, 80)
GREEN, GREEN_DARK = (46, 160, 67), (24, 104, 48)
GOLD, RED, WHITE = (255, 214, 64), (228, 52, 60), (255, 246, 214)


def rounded(img):
    """Cut the corners (4x supersampled mask)."""
    n = img.width
    mask = Image.new("L", (n * 4, n * 4), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, n * 4 - 1, n * 4 - 1), radius=n * 4 * 0.2, fill=255)
    out = img.convert("RGBA")
    out.putalpha(mask.resize((n, n), Image.LANCZOS))
    return out


def small(size):
    s = 8  # supersampling
    n = size * s
    img = Image.new("RGB", (n, n))
    d = ImageDraw.Draw(img)
    for y in range(n):
        t = y / n
        d.line((0, y, n, y), fill=tuple(round(a + (b - a) * t) for a, b in zip(SKY_TOP, SKY_BOTTOM)))

    def p(*pts):
        return [(x * n, y * n) for x, y in pts]

    # trunk, two tiers, star
    d.polygon(p((0.43, 0.82), (0.57, 0.82), (0.57, 0.94), (0.43, 0.94)), fill=(112, 70, 36))
    d.polygon(p((0.5, 0.36), (0.9, 0.84), (0.1, 0.84)), fill=GREEN_DARK)
    d.polygon(p((0.5, 0.18), (0.79, 0.58), (0.21, 0.58)), fill=GREEN)
    d.polygon(p((0.5, 0.2), (0.62, 0.5), (0.38, 0.5)), fill=GREEN)
    d.polygon(
        p((0.5, 0.02), (0.565, 0.16), (0.71, 0.175), (0.6, 0.275), (0.635, 0.42), (0.5, 0.34),
          (0.365, 0.42), (0.4, 0.275), (0.29, 0.175), (0.435, 0.16)),
        fill=GOLD,
    )
    r = 0.075 if size <= 24 else 0.06
    for x, y, c in ((0.38, 0.55, RED), (0.62, 0.68, GOLD), (0.34, 0.74, WHITE)):
        d.ellipse(p((x - r, y - r), (x + r, y + r)), fill=c)
    return rounded(img.resize((size, size), Image.LANCZOS))


def main():
    art = Image.open(sys.argv[1]).convert("RGB")
    if art.size != (800, 833):
        sys.exit(f"expected the 800x833 render, got {art.size}")
    master = art.crop((30, 0, 770, 740))
    icons = {n: small(n) for n in SMALL}
    icons.update({n: rounded(master.resize((n, n), Image.LANCZOS)) for n in BIG})
    for n, img in icons.items():
        img.save(OUT / f"xmas-tree-{n}.png", optimize=True)
    icons[256].save(
        OUT / "xmas-tree.ico",
        sizes=[(n, n) for n in (16, 24, 32, 48, 64, 256)],
        append_images=[icons[n] for n in (16, 24, 32, 48, 64)],
    )
    icons[1024].save(OUT / "xmas-tree.icns", append_images=[icons[n] for n in (16, 32, 64, 128, 256, 512)])


if __name__ == "__main__":
    main()
