//! Soft glyph atlas: coverage masks that look like the browser prototype's canvas text after the browser shrinks the
//! canvas to widget size.
//!
//! The prototype (`xl/tree_xl.js`, `createRenderer`) draws every glyph into a 12 × 20 px cell with
//! `ctx.font = "<400|700> <20 × 0.96 × scale>px "JetBrains Mono", ui-monospace, "DejaVu Sans Mono", …"`,
//! `textAlign = 'center'`, `textBaseline = 'middle'` at `(x + 12/2, y + 20 × 0.54)`; the page then displays the
//! 1920 × 2000 canvas at 800 px wide (area-averaged). We do the same per glyph:
//!
//! 1. rasterise the glyph at `px = 0.96 × 20 × scale` into a hi-res box (3 cells wide × 2 cells tall, cell centred in it)
//!    so overflowing glyphs are not clipped; centre = `(6, 20 × 0.54)` of the cell, `middle` baseline as in Chrome
//!    (`baseline = centre + (emAscent − emDescent) / 2`, see `middle_offset`);
//! 2. box-filter (exact area average) down by `cell_w / 12` horizontally and `cell_h / 20` vertically, at the row's
//!    vertical sub-pixel phase.
//!
//! Masks are built lazily and cached by `(char, bold, scale bits, phase)`.

use std::collections::HashMap;

use ab_glyph::{Font, FontRef, Glyph, GlyphId, PxScale, ScaleFont, point};

/// Hi-res cell the prototype draws into (CSS px of the 1920 × 2000 canvas).
const HI_CELL_W: f64 = 12.0;
const HI_CELL_H: f64 = 20.0;
/// `fontFor`: `CH * 0.96`.
const FONT_FACTOR: f64 = 0.96;
/// `fillText(.., y + CH * 0.54)`.
const BASELINE_Y: f64 = 0.54;

static JB_REGULAR: &[u8] = include_bytes!("../fonts/JetBrainsMono-Regular.ttf");
static JB_BOLD: &[u8] = include_bytes!("../fonts/JetBrainsMono-Bold.ttf");
static DEJAVU_REGULAR: &[u8] = include_bytes!("../fonts/DejaVuSansMono.ttf");
static DEJAVU_BOLD: &[u8] = include_bytes!("../fonts/DejaVuSansMono-Bold.ttf");

/// Which embedded font a glyph comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontUsed {
    JetBrainsMono,
    /// Fallback, used only when JetBrains Mono has no glyph for the char.
    DejaVuSansMono,
    /// Neither font has the char: nothing is drawn (empty mask).
    Missing,
}

/// Coverage of one glyph, relative to the cell's top-left pixel: pixel `(x, y)` of `a` (row-major, `w` wide) lands on
/// cell pixel `(ox + x, oy + y)`. Only the bounding box of the non-zero coverage is stored (`w == h == 0` for blanks).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mask {
    pub w: u32,
    pub h: u32,
    pub ox: i32,
    pub oy: i32,
    pub a: Vec<u8>,
}

struct Face {
    regular: FontRef<'static>,
    bold: FontRef<'static>,
}

impl Face {
    fn new(regular: &'static [u8], bold: &'static [u8]) -> Face {
        let load = |d| FontRef::try_from_slice(d).expect("embedded font parses");
        Face {
            regular: load(regular),
            bold: load(bold),
        }
    }
    fn pick(&self, bold: bool) -> &FontRef<'static> {
        if bold { &self.bold } else { &self.regular }
    }
}

struct Fonts {
    primary: Face,
    fallback: Face,
}

impl Fonts {
    fn font(&self, ch: char, bold: bool) -> (FontUsed, Option<&FontRef<'static>>) {
        let has = |f: &FontRef<'static>| f.glyph_id(ch) != GlyphId(0);
        let p = self.primary.pick(bold);
        if has(p) {
            return (FontUsed::JetBrainsMono, Some(p));
        }
        let f = self.fallback.pick(bold);
        if has(f) {
            (FontUsed::DejaVuSansMono, Some(f))
        } else {
            (FontUsed::Missing, None)
        }
    }
}

/// Hi-res coverage (0..=1) in the 3 × 2 cell box. `bx, by` is the cell's top-left inside the box.
struct HiRes {
    w: usize,
    h: usize,
    bx: f64,
    by: f64,
    cov: Vec<f32>,
}

/// px-per-em → ab_glyph's `PxScale` (which is the ascent − descent height).
fn px_scale(font: &FontRef<'_>, px: f64) -> PxScale {
    let upem = font.units_per_em().unwrap_or(1000.0);
    PxScale::from((px * f64::from(font.height_unscaled() / upem)) as f32)
}

/// Chrome's canvas `textBaseline = 'middle'`: the baseline lies `(emAscent − emDescent) / 2` below the requested y, where
/// the em box is the font's hhea ascent/descent rescaled to one em (`emAscent = px × ascent / (ascent + descent)`), so
/// the offset is `px × (ascent − descent) / (2 × (ascent + descent))`. Chrome 159 measures 0.2727 em for JetBrains Mono
/// (hhea 1020/300), i.e. 5.24 px at 19.2 px. It is *not* the `(ascent − descent) / 2` of the raw line box (0.36 em),
/// which sits ~0.7 device px lower at the widget's 800 px scale.
fn middle_offset(font: &FontRef<'_>, px: f64) -> f64 {
    let (asc, desc) = (f64::from(font.ascent_unscaled()), -f64::from(font.descent_unscaled()));
    px * (asc - desc) / (2.0 * (asc + desc))
}

fn rasterise(fonts: &Fonts, ch: char, bold: bool, scale: f64) -> Option<HiRes> {
    let (_, face) = fonts.font(ch, bold);
    let face = face?;
    let px = FONT_FACTOR * HI_CELL_H * scale;
    // box: 3 × 2 cells, grown by whole cells for scale > 1 (glyphs are drawn larger around the same centre)
    let k = scale.max(1.0).ceil();
    let (w, h) = ((3.0 * HI_CELL_W * k) as usize, (2.0 * HI_CELL_H * k) as usize);
    let (bx, by) = (HI_CELL_W * k, HI_CELL_H * k / 2.0);

    // `textBaseline = 'middle'`: the baseline sits `middle_offset` below the requested y, from the *primary* font's
    // metrics even for a fallback glyph (the browser takes the line metrics from the first font in the stack)
    let baseline = by + HI_CELL_H * BASELINE_Y + middle_offset(fonts.primary.pick(bold), px);

    let scaled = face.as_scaled(px_scale(face, px));
    let id = face.glyph_id(ch);
    // `textAlign = 'center'`: the glyph's advance is centred on the cell centre
    let pen_x = bx + HI_CELL_W / 2.0 - f64::from(scaled.h_advance(id)) / 2.0;
    let glyph = Glyph {
        id,
        scale: px_scale(face, px),
        position: point(pen_x as f32, baseline as f32),
    };
    let mut cov = vec![0.0f32; w * h];
    if let Some(outlined) = face.outline_glyph(glyph) {
        let b = outlined.px_bounds();
        let (x0, y0) = (b.min.x.floor() as i64, b.min.y.floor() as i64);
        outlined.draw(|x, y, c| {
            let (px_, py_) = (x0 + i64::from(x), y0 + i64::from(y));
            if (0..w as i64).contains(&px_) && (0..h as i64).contains(&py_) {
                let cell = &mut cov[py_ as usize * w + px_ as usize];
                *cell = (*cell + c).min(1.0);
            }
        });
    }
    Some(HiRes { w, h, bx, by, cov })
}

/// Summed-area table of the hi-res coverage; `integral` is exact for the piecewise-constant image.
struct Sat {
    w: usize,
    h: usize,
    t: Vec<f64>,
}

impl Sat {
    fn new(hi: &HiRes) -> Sat {
        let (w, h) = (hi.w, hi.h);
        let mut t = vec![0.0; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0.0;
            for x in 0..w {
                row += f64::from(hi.cov[y * w + x]);
                t[(y + 1) * (w + 1) + x + 1] = t[y * (w + 1) + x + 1] + row;
            }
        }
        Sat { w, h, t }
    }
    fn at(&self, x: usize, y: usize) -> f64 {
        self.t[y * (self.w + 1) + x]
    }
    /// ∫∫ over `[0, x] × [0, y]` (clamped to the box; outside it the coverage is zero).
    fn integral(&self, x: f64, y: f64) -> f64 {
        let (x, y) = (x.clamp(0.0, self.w as f64), y.clamp(0.0, self.h as f64));
        let (xi, yi) = (
            (x.floor() as usize).min(self.w - 1),
            (y.floor() as usize).min(self.h - 1),
        );
        let (fx, fy) = (x - xi as f64, y - yi as f64);
        self.at(xi, yi) * (1.0 - fx) * (1.0 - fy)
            + self.at(xi + 1, yi) * fx * (1.0 - fy)
            + self.at(xi, yi + 1) * (1.0 - fx) * fy
            + self.at(xi + 1, yi + 1) * fx * fy
    }
}

/// Area-average the hi-res box onto the device pixel grid. `sx, sy` = device px per hi-res px; `frac` = how far below
/// a device pixel boundary the cell's top edge lies (the row phase), in device px.
fn downscale(hi: &HiRes, sx: f64, sy: f64, frac: f64) -> Mask {
    let sat = Sat::new(hi);
    // device pixel ranges (cell-relative) that touch the box
    let i0 = (-hi.bx * sx).floor() as i32;
    let i1 = ((hi.w as f64 - hi.bx) * sx).ceil() as i32;
    let j0 = (-hi.by * sy + frac).floor() as i32;
    let j1 = ((hi.h as f64 - hi.by) * sy + frac).ceil() as i32;
    let (gw, gh) = ((i1 - i0) as usize, (j1 - j0) as usize);
    let mut grid = vec![0u8; gw * gh];
    let norm = sx * sy; // mean = area / (footprint area in hi-res px)
    for (gy, row) in grid.chunks_mut(gw).enumerate() {
        let j = f64::from(j0 + gy as i32);
        let (y0, y1) = ((j - frac) / sy + hi.by, (j + 1.0 - frac) / sy + hi.by);
        for (gx, out) in row.iter_mut().enumerate() {
            let i = f64::from(i0 + gx as i32);
            let (x0, x1) = (i / sx + hi.bx, (i + 1.0) / sx + hi.bx);
            let area = sat.integral(x1, y1) - sat.integral(x0, y1) - sat.integral(x1, y0) + sat.integral(x0, y0);
            *out = (area * norm * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
    // trim to the bounding box of the ink
    let (mut xmin, mut xmax, mut ymin, mut ymax) = (usize::MAX, 0, usize::MAX, 0);
    for (gy, row) in grid.chunks(gw).enumerate() {
        for (gx, &v) in row.iter().enumerate() {
            if v != 0 {
                (xmin, xmax, ymin, ymax) = (xmin.min(gx), xmax.max(gx), ymin.min(gy), ymax.max(gy));
            }
        }
    }
    if xmin == usize::MAX {
        return Mask::default();
    }
    let (w, h) = (xmax - xmin + 1, ymax - ymin + 1);
    let mut a = Vec::with_capacity(w * h);
    for gy in ymin..=ymax {
        a.extend_from_slice(&grid[gy * gw + xmin..=gy * gw + xmax]);
    }
    Mask {
        w: w as u32,
        h: h as u32,
        ox: i0 + xmin as i32,
        oy: j0 + ymin as i32,
        a,
    }
}

type Key = (char, bool, u64, u8);

/// Lazily built, cached soft glyph masks.
pub struct Atlas {
    fonts: Fonts,
    cell_w: f64,
    cell_h: f64,
    cache: HashMap<Key, Mask>,
}

impl Atlas {
    /// `cell_w × cell_h`: the device-pixel cell (5 × 25/3 for the desklet). Columns must start on whole pixels
    /// (`cell_w` integral); rows may start on fractions, see `phase` in [`Atlas::get`].
    pub fn new(cell_w: f64, cell_h: f64) -> Atlas {
        assert!(cell_w > 0.0 && cell_h > 0.0, "cell size must be positive");
        debug_assert!(
            (cell_w - cell_w.round()).abs() < 1e-9,
            "columns must start on whole pixels"
        );
        Atlas {
            fonts: Fonts {
                primary: Face::new(JB_REGULAR, JB_BOLD),
                fallback: Face::new(DEJAVU_REGULAR, DEJAVU_BOLD),
            },
            cell_w,
            cell_h,
            cache: HashMap::new(),
        }
    }

    /// Which font draws `ch` (JetBrains Mono, else DejaVu Sans Mono) — the same for any scale and phase.
    pub fn font_for(&self, ch: char, bold: bool) -> FontUsed {
        self.fonts.font(ch, bold).0
    }

    /// Coverage mask for `ch`, built on first use. `phase` is the row's vertical sub-pixel phase: row `r` starts at
    /// `y = r × cell_h`, and with `cell_h = 25/3` the fractional part repeats every 3 rows, so pass `r % 3`.
    /// A cached lookup does not allocate.
    pub fn get(&mut self, ch: char, bold: bool, scale: f64, phase: u8) -> &Mask {
        debug_assert!(scale > 0.0 && scale.is_finite(), "scale must be positive");
        let key = (ch, bold, scale.to_bits(), phase);
        let (fonts, cell_w, cell_h) = (&self.fonts, self.cell_w, self.cell_h);
        self.cache.entry(key).or_insert_with(|| {
            if ch == ' ' || ch == '\0' {
                return Mask::default();
            }
            let frac = (f64::from(phase) * cell_h).fract();
            match rasterise(fonts, ch, bold, scale) {
                Some(hi) => downscale(&hi, cell_w / HI_CELL_W, cell_h / HI_CELL_H, frac),
                None => Mask::default(),
            }
        })
    }

    /// Number of cached masks.
    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(m: &Mask) -> f64 {
        m.a.iter().map(|&v| f64::from(v) / 255.0).sum()
    }

    /// Area-downscale conserves ink: sum(mask) = sum(hi-res) × (5/12) × ((25/3)/20), for every phase.
    #[test]
    fn downscale_preserves_ink() {
        let mut atlas = Atlas::new(5.0, 25.0 / 3.0);
        for bold in [false, true] {
            let hi = rasterise(&atlas.fonts, '#', bold, 1.0).expect("'#' exists");
            let hi_sum: f64 = hi.cov.iter().map(|&c| f64::from(c)).sum();
            assert!(hi_sum > 20.0, "hi-res '#' has ink ({hi_sum})");
            let want = hi_sum * (5.0 / 12.0) * ((25.0 / 3.0) / 20.0);
            for phase in 0..3 {
                let got = ink(atlas.get('#', bold, 1.0, phase));
                let err = (got - want).abs() / want;
                assert!(
                    err < 0.02,
                    "bold={bold} phase={phase}: got {got:.3}, want {want:.3} ({:.2} %)",
                    err * 100.0
                );
            }
        }
    }

    #[test]
    fn blank_and_cache() {
        let mut atlas = Atlas::new(5.0, 25.0 / 3.0);
        assert_eq!(*atlas.get(' ', false, 1.0, 0), Mask::default());
        let first = atlas.get('A', false, 1.0, 1).clone();
        assert!(first.w > 0 && first.h > 0);
        let n = atlas.len();
        assert_eq!(*atlas.get('A', false, 1.0, 1), first);
        assert_eq!(atlas.len(), n, "second lookup hits the cache");
        atlas.get('A', false, 1.0, 2);
        atlas.get('A', true, 1.0, 1);
        atlas.get('A', false, 1.5, 1);
        assert_eq!(atlas.len(), n + 3, "phase, bold and scale are part of the key");
    }

    /// Ink centroid (x, y) of a mask in cell pixels (0 = the cell's top-left pixel's edge).
    fn centroid(m: &Mask) -> (f64, f64) {
        let (mut sx, mut sy, mut s) = (0.0, 0.0, 0.0);
        for y in 0..m.h {
            for x in 0..m.w {
                let v = f64::from(m.a[(y * m.w + x) as usize]);
                sx += v * (f64::from(m.ox) + f64::from(x) + 0.5);
                sy += v * (f64::from(m.oy) + f64::from(y) + 0.5);
                s += v;
            }
        }
        (sx / s, sy / s)
    }

    /// Vertical placement pinned to the browser. Reference: Chrome 159 (Linux), canvas 2D, the prototype's exact call
    /// (`font = "<400|700> 19.2px "JetBrains Mono", …"`, `textAlign = 'center'`, `textBaseline = 'middle'`,
    /// `fillText(ch, 6, 20 × 0.54)` in a 12 × 20 cell), ink centroid y (alpha-weighted, pixel centres) in hi-res cell px:
    /// `A` 9.486, `o` 10.546, `H` 8.983, bold `A` 9.595. Scaled by the cell's 25/3 ÷ 20 device px per hi-res px.
    /// Chrome's `middle` baseline is `(emAscent − emDescent) / 2` of the em box built from the primary font's hhea
    /// ascent/descent (JetBrains Mono: 1020/300) = 0.2727 em = 5.24 px at 19.2 px, then snapped to a whole canvas pixel;
    /// the old `(ascent + descent) / 2` = 0.36 em put every glyph ~0.7 device px too low.
    #[test]
    fn grid_glyph_vertical_placement_matches_browser() {
        let mut atlas = Atlas::new(5.0, 25.0 / 3.0);
        let k = (25.0 / 3.0) / 20.0;
        for (ch, bold, hi_cy) in [
            ('A', false, 9.486),
            ('o', false, 10.546),
            ('H', false, 8.983),
            ('A', true, 9.595),
        ] {
            let (_, cy) = centroid(atlas.get(ch, bold, 1.0, 0));
            let want = hi_cy * k;
            assert!(
                (cy - want).abs() < 0.15,
                "{ch:?} bold={bold}: centroid y {cy:.3} device px, browser {want:.3}"
            );
        }
    }

    /// A row at sub-pixel phase `p` starts `p / 3` px lower, so its ink does too (area-averaging is exact).
    #[test]
    fn phase_shifts_ink_by_a_third_of_a_pixel() {
        let mut atlas = Atlas::new(5.0, 25.0 / 3.0);
        for (ch, bold) in [('A', false), ('o', true), ('H', false), ('#', true)] {
            let (_, c0) = centroid(atlas.get(ch, bold, 1.0, 0));
            for p in 1..3u8 {
                let (_, cp) = centroid(atlas.get(ch, bold, 1.0, p));
                let want = c0 + f64::from(p) / 3.0;
                assert!(
                    (cp - want).abs() < 0.05,
                    "{ch:?} bold={bold} phase {p}: centroid y {cp:.3}, want {want:.3}"
                );
            }
        }
    }

    /// Ink is centred on the cell: the centroid of 'o' sits near the cell centre (2.5, 25/6 + the 0.54 line offset).
    #[test]
    fn glyph_is_centred_in_cell() {
        let mut atlas = Atlas::new(5.0, 25.0 / 3.0);
        let m = atlas.get('o', false, 1.0, 0).clone();
        let (mut sx, mut sy, mut s) = (0.0, 0.0, 0.0);
        for y in 0..m.h {
            for x in 0..m.w {
                let v = f64::from(m.a[(y * m.w + x) as usize]);
                sx += v * (f64::from(m.ox) + f64::from(x) + 0.5);
                sy += v * (f64::from(m.oy) + f64::from(y) + 0.5);
                s += v;
            }
        }
        let (cx, cy) = (sx / s, sy / s);
        assert!((cx - 2.5).abs() < 0.3, "cx {cx}");
        // x-height glyph: centre is below the line centre (4.5 = 8.33 × 0.54) by a fraction of a cell
        assert!(cy > 3.5 && cy < 6.5, "cy {cy}");
    }
}
