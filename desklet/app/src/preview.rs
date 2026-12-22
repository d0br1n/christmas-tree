//! Ornament pictures outside the tree (`page.html:248-266`, `paintPreview`): the palette chips and the drag ghost.
//!
//! The cells come from `Engine::preview_ornament`. Each cell's background is filled, then its glyph (bold, as the page's
//! `700` font) is drawn from a soft [`Atlas`] built for the cell size, so a picture looks like the same ornament on the
//! tree. The result is premultiplied ARGB with a transparent background, made into a Cairo surface.

use engine::PreviewCell;
use render::Atlas;

/// A painted preview: `w × h` premultiplied ARGB pixels, and the pixel the ornament's anchor cell is centred on
/// (`page.html:419`: the ghost's `_off`, where the pointer holds it).
pub struct Preview {
    pub w: usize,
    pub h: usize,
    pub argb: Vec<u32>,
    pub hot: (f64, f64),
}

/// `c` over `d`, coverage `a` (0..=1): premultiplied ARGB.
fn over(d: u32, rgb: u32, a: f64) -> u32 {
    let a = a.clamp(0.0, 1.0);
    if a <= 0.0 {
        return d;
    }
    let k = 1.0 - a;
    let ch = |shift: u32, src: f64| {
        let dv = f64::from((d >> shift) & 0xff);
        ((src * a + dv * k).round() as u32).min(255) << shift
    };
    let (r, g, b) = (
        f64::from((rgb >> 16) & 0xff),
        f64::from((rgb >> 8) & 0xff),
        f64::from(rgb & 0xff),
    );
    ch(24, 255.0) | ch(16, r) | ch(8, g) | ch(0, b)
}

/// Paint `cells` at `cw × ch` px per cell with `atlas` (which must be built for that cell size: `Atlas::new(cw, ch)`,
/// and `3 × ch` must be whole, as for 15 and 25/3, so a row's sub-pixel phase is `row % 3`). `heavy` thickens the
/// strokes (the page's `strokeText` pen for the candy cane chip).
pub fn paint(cells: &[PreviewCell], atlas: &mut Atlas, cw: u32, ch: f64, heavy: bool) -> Preview {
    let (mut x0, mut x1, mut y0, mut y1) = (0, 0, 0, 0);
    for c in cells {
        x0 = x0.min(c.dx);
        x1 = x1.max(c.dx);
        y0 = y0.min(c.dy);
        y1 = y1.max(c.dy);
    }
    let (wc, hc) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    let cwf = f64::from(cw);
    let (w, h) = (wc * cw as usize, (hc as f64 * ch).ceil() as usize);
    let mut argb = vec![0u32; w * h];

    // backgrounds: the cell rectangle, its partly covered device rows weighted by their coverage
    for c in cells.iter().filter(|c| c.bg >= 0) {
        let (px, top) = (((c.dx - x0) as usize) * cw as usize, f64::from(c.dy - y0) * ch);
        let (bottom, rgb) = (top + ch, c.bg as u32 & 0xff_ffff);
        for y in (top.floor() as usize)..(bottom.ceil() as usize).min(h) {
            let cov = ((y as f64 + 1.0).min(bottom) - (y as f64).max(top)).clamp(0.0, 1.0);
            for x in px..(px + cw as usize).min(w) {
                argb[y * w + x] = over(argb[y * w + x], rgb, cov);
            }
        }
    }
    // glyphs
    for c in cells {
        let (col, row) = (c.dx - x0, c.dy - y0);
        let m = atlas.get(c.ch, true, 1.0, (row % 3) as u8);
        if m.w == 0 {
            continue;
        }
        let (cx, cy) = (col * cw as i32, (f64::from(row) * ch).floor() as i32);
        let rgb = c.color & 0xff_ffff;
        let (mw, mh) = (m.w as i32, m.h as i32);
        let at = |x: i32, y: i32| -> f64 {
            if (0..mw).contains(&x) && (0..mh).contains(&y) {
                f64::from(m.a[(y * mw + x) as usize]) / 255.0
            } else {
                0.0
            }
        };
        let grow = i32::from(heavy);
        for my in -grow..mh + grow {
            for mx in -grow..mw + grow {
                let mut a = at(mx, my);
                if heavy {
                    // a pen about 1.4 px wide around the outline: neighbours bleed in at 0.7
                    let n = at(mx - 1, my)
                        .max(at(mx + 1, my))
                        .max(at(mx, my - 1))
                        .max(at(mx, my + 1));
                    a = a.max(n * 0.7);
                }
                let (x, y) = (cx + m.ox + mx, cy + m.oy + my);
                if a > 0.0 && (0..w as i32).contains(&x) && (0..h as i32).contains(&y) {
                    let i = y as usize * w + x as usize;
                    argb[i] = over(argb[i], rgb, a);
                }
            }
        }
    }
    Preview {
        w,
        h,
        argb,
        hot: (f64::from(-x0) * cwf + cwf / 2.0, f64::from(-y0) * ch + ch / 2.0),
    }
}

/// The cell the tinsel tile's glyphs are drawn at: twice its size on screen.
pub const TILE_CELL: (f64, f64) = (12.0, 22.0);

/// A piece of tinsel in the tree's own glyphs, for the panel's brush and colour keys: two sagging rows, their pairs of
/// glyphs cycling through `colors`. 88 × 40 px, to be shown at half that size; `atlas` is built for [`TILE_CELL`].
pub fn tinsel_tile(atlas: &mut Atlas, colors: &[u32]) -> Preview {
    const GLYPHS: [char; 7] = ['*', '%', '#', '*', '%', '#', '*'];
    let (w, h) = (88usize, 40usize);
    let mut argb = vec![0u32; w * h];
    for row in 0..2usize {
        for i in 0..GLYPHS.len() {
            let m = atlas.get(GLYPHS[(i + row * 2) % GLYPHS.len()], true, 1.0, 0);
            let sag = (i as f64 / 6.0 * std::f64::consts::PI).sin() * 8.0;
            let x0 = 2 + i as i32 * 12 + m.ox;
            let y0 = (12.0 * row as f64 + sag).round() as i32 + m.oy - 1;
            let rgb = colors[(i / 2) % colors.len()] & 0xff_ffff;
            for (k, a) in m.a.iter().enumerate() {
                let (x, y) = (x0 + (k as u32 % m.w) as i32, y0 + (k as u32 / m.w) as i32);
                if (0..w as i32).contains(&x) && (0..h as i32).contains(&y) {
                    let i = y as usize * w + x as usize;
                    argb[i] = over(
                        argb[i],
                        rgb,
                        (f64::from(*a) / 200.0).min(1.0) * if row == 0 { 1.0 } else { 0.6 },
                    );
                }
            }
        }
    }
    Preview {
        w,
        h,
        argb,
        hot: (0.0, 0.0),
    }
}

impl Preview {
    /// The picture as a Cairo ARGB32 surface (it owns a copy of the pixels).
    pub fn surface(&self) -> Option<cairo::ImageSurface> {
        let (w, h) = (self.w.max(1) as i32, self.h.max(1) as i32);
        let stride = cairo::Format::ARgb32.stride_for_width(w as u32).ok()?;
        let mut bytes = vec![0u8; stride as usize * h as usize];
        for y in 0..self.h {
            for x in 0..self.w {
                let px = self.argb[y * self.w + x].to_ne_bytes();
                let o = y * stride as usize + x * 4;
                bytes[o..o + 4].copy_from_slice(&px);
            }
        }
        cairo::ImageSurface::create_for_data(bytes, cairo::Format::ARgb32, w, h, stride).ok()
    }

    /// The picture scaled to fit `max_w × max_h` (up or down, keeping its shape), as a new surface of that fitted size.
    pub fn fitted(&self, max_w: f64, max_h: f64) -> Option<cairo::ImageSurface> {
        let src = self.surface()?;
        let k = (max_w / self.w.max(1) as f64).min(max_h / self.h.max(1) as f64);
        let (w, h) = (
            ((self.w as f64 * k).round() as i32).max(1),
            ((self.h as f64 * k).round() as i32).max(1),
        );
        let out = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
        {
            let cr = cairo::Context::new(&out).ok()?;
            cr.scale(k, k);
            cr.set_source_surface(&src, 0.0, 0.0).ok()?;
            cr.source().set_filter(cairo::Filter::Good);
            cr.paint().ok()?;
        }
        out.flush();
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::{OrnType, OrnamentSpec};

    fn spec(kind: OrnType) -> OrnamentSpec {
        OrnamentSpec {
            kind,
            color: Some("red".into()),
            r: (kind == OrnType::Bauble).then_some(1.9),
            ..OrnamentSpec::default()
        }
    }

    /// The picture is the cells' box at the cell size, has ink, and holds the anchor cell's centre.
    #[test]
    fn preview_has_the_cells_size_and_ink() {
        let cells = engine::ornaments::preview_ornament(&spec(OrnType::Bauble));
        let mut atlas = Atlas::new(9.0, 15.0);
        let p = paint(&cells, &mut atlas, 9, 15.0, false);
        // a 1.9 bauble is 7 x 6 cells, its anchor 3 cells in and 3 down
        assert_eq!((p.w, p.h), (63, 90));
        assert_eq!(p.hot, (3.0 * 9.0 + 4.5, 3.0 * 15.0 + 7.5));
        let ink = p.argb.iter().filter(|&&px| px >> 24 > 0).count();
        assert!(ink > 200, "ink {ink}");
        let s = p.fitted(56.0, 56.0).expect("surface");
        assert!(s.width() <= 56 && s.height() == 56);
    }

    #[test]
    fn heavy_pen_adds_ink() {
        // the candy cane's cells all have a background, so its glyph ink is measured against the backgrounds alone
        let cells = engine::ornaments::preview_ornament(&spec(OrnType::Cane));
        let blank: Vec<PreviewCell> = cells.iter().map(|c| PreviewCell { ch: ' ', ..c.clone() }).collect();
        let mut atlas = Atlas::new(9.0, 15.0);
        let base = paint(&blank, &mut atlas, 9, 15.0, false);
        let ink = |p: &Preview| -> u64 {
            p.argb
                .iter()
                .zip(&base.argb)
                .map(|(&a, &b)| {
                    (0..4)
                        .map(|k| u64::from((a >> (8 * k)) as u8).abs_diff(u64::from((b >> (8 * k)) as u8)))
                        .sum::<u64>()
                })
                .sum()
        };
        let thin = paint(&cells, &mut atlas, 9, 15.0, false);
        let heavy = paint(&cells, &mut atlas, 9, 15.0, true);
        assert!(ink(&thin) > 0);
        assert!(
            ink(&heavy) > ink(&thin) * 11 / 10,
            "thin {} heavy {}",
            ink(&thin),
            ink(&heavy)
        );
    }

    #[test]
    fn tinsel_tile_has_its_colours() {
        let mut atlas = Atlas::new(TILE_CELL.0, TILE_CELL.1);
        let p = tinsel_tile(&mut atlas, &[0xff0000, 0x0000ff]);
        assert_eq!((p.w, p.h), (88, 40));
        // premultiplied: the red (or blue) of a pixel is its coverage
        let inked = |shift: u32| p.argb.iter().filter(|&&px| (px >> shift) & 255 > 128).count();
        assert!(inked(16) > 50 && inked(0) > 50, "{} red, {} blue", inked(16), inked(0));
    }

    #[test]
    fn ghost_cells_follow_the_tree_cell() {
        let cells = engine::ornaments::preview_ornament(&spec(OrnType::Bell));
        let mut atlas = Atlas::new(5.0, 25.0 / 3.0);
        let p = paint(&cells, &mut atlas, 5, 25.0 / 3.0, false);
        assert_eq!((p.w, p.h), (25, 42)); // 5 x 5 cells
    }
}
