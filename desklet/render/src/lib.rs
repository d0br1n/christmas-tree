//! Draws the engine's character grid into pixels for the desklet widget.
//!
//! * [`atlas`]: the soft glyph atlas (browser-like, area-downscaled glyph coverage masks).
//! * [`Renderer`]: a software port of the prototype's `createRenderer` (`xl/tree_xl.js:1798-1954`) that draws straight
//!   at widget size and reports what it changed.
//!
//! # How the browser's picture is reproduced
//!
//! The prototype draws 12 × 20 px cells into a 1920 × 2000 canvas which the browser shows at 800 × 833⅓. Both axes
//! shrink by exactly 5/12, so the widget has 5 × 8⅓ px cells and every JS length is multiplied by 5/12. This
//! renderer never builds the big canvas; it computes the area-averaged result directly:
//!
//! * **Cell fills.** Cell row `r` covers device rows `[25r/3, 25(r+1)/3)`, so rows start on whole pixels, thirds or
//!   two-thirds. A device row shared by two cell rows is the 1/3 : 2/3 (or 2/3 : 1/3) weighted mean of what the two
//!   cells show there (their fill, or the sky). That is what the browser's downscale does to adjacent opaque
//!   rectangles; it leaves no seams and no 1 px jitter. It is done in integers (weights in thirds).
//! * **Sky.** `sky.rs`: a pure function of the pixel (gradient + moon and tree glows).
//! * **Glyphs.** The atlas holds each glyph's coverage mask for the three possible row phases; the mask is
//!   composited over the pixels with source-over.
//! * **Glows.** Radial gradients with `lighter` (saturating add), sampled at pixel centres.
//! * **Sprites.** Glyph sprites use the atlas at a quantised font size and position; outlines are in `shapes.rs`.
//!
//! # Layers and incremental drawing
//!
//! Three full-size buffers: `base` (sky + cell fills of the static grid), `stat` (base + the static glyphs) and `out`
//! (the picture). Every pixel of each is a pure function of the grids it shows, so "repaint a region" and "repaint
//! everything" agree bit for bit. The glyph masks are clipped to their cell grown by [`MARGIN_R`] / [`MARGIN_T`] / [`MARGIN_B`] pixels
//! (no glyph the engine emits overflows further), which bounds how far a changed cell can disturb its
//! neighbours.
//!
//! A frame marks every pixel it may change in a bitmap of 4 × 4 px tiles: the footprints of the cells touched this
//! frame and the previous one, of the static cells that changed, and of every glow and sprite that is new, gone or
//! different. Those tiles are the [`Damage`] (merged into non-overlapping row-runs); `out` is restored from `stat`
//! there, the touched cells are redrawn from the frame grid, and the glows and sprites over the damage are drawn,
//! clipped to it.

pub mod atlas;

/// Wall-clock time per phase of [`Renderer::draw`], summed over all draws (feature `phase-timers`, for profiling:
/// `perf` is not available to normal users on the target machine).
#[cfg(feature = "phase-timers")]
pub mod phase {
    use std::cell::RefCell;
    use std::time::Instant;

    pub const NAMES: [&str; 12] = [
        "engine",
        "sync_static",
        "mark_cells",
        "glows_diff",
        "sprites_mark",
        "extract",
        "restore",
        "touched",
        "glows",
        "sprites",
        "touched:base",
        "touched:glyphs",
    ];
    thread_local!(static MS: RefCell<[f64; 12]> = const { RefCell::new([0.0; 12]) });

    /// Add the time since `*t` to phase `i` and restart `*t`.
    pub fn mark(i: usize, t: &mut Instant) {
        let n = Instant::now();
        MS.with(|p| p.borrow_mut()[i] += (n - *t).as_secs_f64() * 1e3);
        *t = n;
    }
    /// The sums so far (ms), and reset them.
    pub fn take() -> [f64; 12] {
        MS.with(|p| std::mem::take(&mut *p.borrow_mut()))
    }
}

/// `phase!(i, t)`: [`phase::mark`] when profiling, nothing otherwise.
macro_rules! phase {
    ($i:expr, $t:ident) => {
        #[cfg(feature = "phase-timers")]
        phase::mark($i, &mut $t);
    };
}
mod shapes;
mod sky;

use engine::consts::{COLS, ROWS};
use engine::{Engine, Glow, Sprite, Ui};

pub use atlas::{Atlas, FontUsed, Mask};
use sky::Sky;

/// A rectangle of device pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub(crate) fn from_edges(x0: i32, y0: i32, x1: i32, y1: i32) -> Rect {
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }
    pub(crate) fn right(&self) -> i32 {
        self.x + self.w
    }
    pub(crate) fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub(crate) fn intersect(&self, o: Rect) -> Rect {
        let (x0, y0) = (self.x.max(o.x), self.y.max(o.y));
        Rect::from_edges(
            x0,
            y0,
            self.right().min(o.right()).max(x0),
            self.bottom().min(o.bottom()).max(y0),
        )
    }
    pub(crate) fn union(&self, o: Rect) -> Rect {
        if self.is_empty() {
            return o;
        }
        if o.is_empty() {
            return *self;
        }
        Rect::from_edges(
            self.x.min(o.x),
            self.y.min(o.y),
            self.right().max(o.right()),
            self.bottom().max(o.bottom()),
        )
    }
}

/// What a [`Renderer::draw`] may have changed: non-overlapping rectangles covering the damaged 4 × 4 px tiles, shaped
/// by the [`DamageMode`] (one rectangle for the whole window when more than 60 % of it changed).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Damage {
    pub rects: Vec<Rect>,
}

/// How [`Renderer::draw`] reports its damage tiles (see [`Renderer::set_damage_mode`]). The pixels drawn are the same
/// in every mode: the rectangles only cover more or fewer unchanged pixels around the damaged tiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DamageMode {
    /// Row-runs of tiles, merged with the identical run of the row above: exact, hundreds of rectangles.
    #[default]
    Tiles,
    /// One rectangle, the bounding box of every damaged tile.
    Bounds,
    /// The window cut into horizontal bands `height` px tall; in each band the columns holding damage form runs,
    /// joined across gaps of at most `gap` px (`i32::MAX`: one box per band), each reported as its bounding box.
    Bands { height: i32, gap: i32 },
}

/// Bold flag in `Frame::fg`.
const BOLD: u32 = 0x100_0000;
/// Glyph ink is clipped to the cell rectangle grown by this many device pixels on each side (see the module docs).
/// Measured over every glyph the engine can emit (printable ASCII, `¦°·∞●✦`, both weights, all three row phases):
/// ink reaches at most 1 px past the cell on the right (`&`), at the bottom (descenders, `$ , ; @ Q _ g j p q y`) and at
/// the top (`$ | [ ] { } ( )` and the like, since the glyphs sit on Chrome's `middle` baseline), never past the left edge.
pub const MARGIN_L: i32 = 0;
pub const MARGIN_T: i32 = 1;
pub const MARGIN_R: i32 = 1;
pub const MARGIN_B: i32 = 1;
/// Damage tiles.
const TILE: i32 = 4;
/// Rows of device pixels drawn together (a multiple of `TILE`).
const BAND: i32 = 64;
/// A static change of more than half the cells repaints the static layers whole (the first draw). `syncStatic` does
/// that above 10 %, but for a turning tree (whose every frame is a new view) repainting only the changed cells costs a
/// seventh as much, damages about a third of the window instead of all of it, and gives the same pixels.
const FULL_STATIC_FRACTION: usize = 2;
/// More than this share of the window damaged (percent) = one full-window rectangle.
const FULL_DAMAGE_PERCENT: usize = 60;

// ================================================================================================ geometry

/// Device geometry: the grid mapped onto the window.
pub(crate) struct Geo {
    pub w: i32,
    pub h: i32,
    pub cols: i32,
    pub rows: i32,
    /// Device px per cell column.
    pub cw: i32,
    /// A cell row in thirds of a device px (`5 × cw`: cells are 5:3 tall).
    pub u: i32,
    /// Device px per cell row (`u / 3`).
    pub ch: f64,
    /// Device px per browser canvas px (`cw / 12`).
    pub k: f64,
    /// Per device row: the (up to) two cell rows it shows and the first one's weight in thirds (1..=3).
    row_a: Vec<u16>,
    row_b: Vec<u16>,
    row_wa: Vec<u8>,
}

impl Geo {
    fn new(w: i32, h: i32) -> Geo {
        let (cols, rows) = (COLS as i32, ROWS as i32);
        assert!(w > 0 && w % cols == 0, "width must be a multiple of {cols}");
        let cw = w / cols;
        let u = 5 * cw;
        assert!(
            h > 0 && 3 * h <= u * rows + 2,
            "height {h} is more than the grid's {}",
            u * rows / 3
        );
        let (mut row_a, mut row_b, mut row_wa) = (Vec::new(), Vec::new(), Vec::new());
        for y in 0..h {
            let ra = (3 * y / u).min(rows - 1);
            let rb = ((3 * y + 2) / u).min(rows - 1);
            row_a.push(ra as u16);
            row_b.push(rb as u16);
            row_wa.push(if ra == rb { 3 } else { (u * (ra + 1) - 3 * y) as u8 });
        }
        Geo {
            w,
            h,
            cols,
            rows,
            cw,
            u,
            ch: f64::from(u) / 3.0,
            k: f64::from(cw) / 12.0,
            row_a,
            row_b,
            row_wa,
        }
    }

    /// First device row of cell row `r`.
    fn ya(&self, r: i32) -> i32 {
        self.u * r / 3
    }
    /// One past the last device row `r` touches.
    fn yb(&self, r: i32) -> i32 {
        (self.u * (r + 1) + 2) / 3
    }
    fn window(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: self.w,
            h: self.h,
        }
    }
    /// The glyph clip of cells `c0..=c1` of row `r`: their rectangle dilated by the margins, inside the window.
    fn footprint(&self, r: i32, c0: i32, c1: i32) -> Rect {
        Rect::from_edges(
            self.cw * c0 - MARGIN_L,
            self.ya(r) - MARGIN_T,
            self.cw * (c1 + 1) + MARGIN_R,
            self.yb(r) + MARGIN_B,
        )
        .intersect(self.window())
    }
}

// ================================================================================================ pixels

/// Source-over of colour `c` (0xRRGGBB) with coverage `a` (0..=255) onto opaque `d`.
#[inline]
fn blend(d: u32, c: u32, a: u32) -> u32 {
    if a >= 255 {
        return 0xff00_0000 | c;
    }
    // red and blue in two 16-bit lanes of one multiply, green alone; each lane is `div255(d * (255 - a) + c * a)`
    // exactly (lane values stay below 65536, so no lane carries into the next)
    let na = 255 - a;
    let lanes = |d: u32, c: u32| {
        let v = d * na + c * a + 0x0080_0080;
        ((v + ((v >> 8) & 0x00ff_00ff)) >> 8) & 0x00ff_00ff
    };
    0xff00_0000 | lanes(d & 0x00ff_00ff, c & 0x00ff_00ff) | lanes((d >> 8) & 255, (c >> 8) & 255) << 8
}

/// Fixed-point blend for float coverages (sprite backgrounds).
#[inline]
fn blend_f(d: u32, c: u32, a: f32) -> u32 {
    blend(d, c, (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u32)
}

/// The base layer over `r` for the grid whose cell fills are `fills` (-1 = none, shows the sky; the prototype keeps
/// the static fill where a touched cell has none, so `sbg` backs it up): a device row shared by two cell rows is the
/// weighted mean of the two. `fast`: a finished base layer made from `sbg`; where the fills agree with `sbg` it is
/// copied instead of recomputed.
fn base_region(g: &Geo, sky: &Sky, r: Rect, fills: &[i32], sbg: &[i32], dst: &mut [u32], fast: Option<&[u32]>) {
    let stride = g.w as usize;
    let cols = g.cols as usize;
    let (c0, c1) = ((r.x / g.cw) as usize, ((r.right() - 1) / g.cw) as usize);
    // the fills of the (up to) two cell rows the current device row shows, and whether each equals the static one
    let (mut ga, mut gb) = ([0i32; COLS], [0i32; COLS]);
    let (mut same_a, mut same_b) = ([false; COLS], [false; COLS]);
    let mut cached = (usize::MAX, usize::MAX);
    for y in r.y..r.bottom() {
        let (ra, rb, wa) = (
            usize::from(g.row_a[y as usize]),
            usize::from(g.row_b[y as usize]),
            u32::from(g.row_wa[y as usize]),
        );
        if cached != (ra, rb) {
            cached = (ra, rb);
            for (row, gr, same) in [(ra, &mut ga, &mut same_a), (rb, &mut gb, &mut same_b)] {
                for c in c0..=c1 {
                    let i = row * cols + c;
                    gr[c] = if fills[i] >= 0 { fills[i] } else { sbg[i] };
                    same[c] = gr[c] == sbg[i];
                }
            }
        }
        let wb = 3 - wa;
        let row = y as usize * stride;
        let mix = |ca: u32, cb: u32| {
            let ch = |s: u32| (wa * ((ca >> s) & 255) + wb * ((cb >> s) & 255) + 1) / 3;
            0xff00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0)
        };
        let mut c = c0;
        while c <= c1 {
            let x0 = r.x.max(c as i32 * g.cw);
            if let Some(fast) = fast.filter(|_| same_a[c] && same_b[c]) {
                // a run of cells that show the static fills: one copy from the finished base layer
                let mut e = c + 1;
                while e <= c1 && same_a[e] && same_b[e] {
                    e += 1;
                }
                let x1 = r.right().min(e as i32 * g.cw);
                let (lo, hi) = (row + x0 as usize, row + x1 as usize);
                dst[lo..hi].copy_from_slice(&fast[lo..hi]);
                c = e;
                continue;
            }
            let x1 = r.right().min((c as i32 + 1) * g.cw);
            let (lo, hi) = (row + x0 as usize, row + x1 as usize);
            let (ba, bb) = (ga[c], gb[c]);
            c += 1;
            if ba >= 0 && bb >= 0 {
                // two fills: one colour for the whole run
                dst[lo..hi].fill(mix(ba as u32 & 0xff_ffff, bb as u32 & 0xff_ffff));
                continue;
            }
            for (x, d) in (x0..x1).zip(&mut dst[lo..hi]) {
                let pick = |b: i32| if b >= 0 { b as u32 & 0xff_ffff } else { sky.px(x, y) };
                let ca = pick(ba);
                *d = mix(ca, if bb == ba { ca } else { pick(bb) });
            }
        }
    }
}

/// Masks of the grid's glyphs (scale 1) by `(char, bold, phase)`, copied out of the atlas into a dense two-level table so
/// the per-cell lookup is a couple of array reads instead of a hash.
#[derive(Default)]
struct GlyphCache {
    pages: Vec<Option<Box<[u32]>>>,
    masks: Vec<Mask>,
}

impl GlyphCache {
    fn get(&mut self, atlas: &mut Atlas, ch: u16, bold: bool, phase: u8) -> &Mask {
        if self.pages.is_empty() {
            self.pages.resize_with(256, || None);
        }
        let page = self.pages[usize::from(ch >> 8)].get_or_insert_with(|| vec![0; 256 * 6].into_boxed_slice());
        let slot = &mut page[(usize::from(ch & 255) * 2 + usize::from(bold)) * 3 + usize::from(phase)];
        if *slot == 0 {
            let c = char::from_u32(u32::from(ch)).unwrap_or(' ');
            self.masks.push(atlas.get(c, bold, 1.0, phase).clone());
            *slot = self.masks.len() as u32;
        }
        &self.masks[*slot as usize - 1]
    }
}

/// Composite the grid's glyphs (all regular ones, then all bold ones, each in cell order, as the prototype draws
/// them) onto `dst` inside `r`. A glyph only ever touches pixels inside its own cell's footprint.
fn glyphs(g: &Geo, cache: &mut GlyphCache, atlas: &mut Atlas, ch: &[u16], fg: &[u32], r: Rect, dst: &mut [u32]) {
    let r = r.intersect(g.window());
    if r.is_empty() {
        return;
    }
    // the cells whose footprint meets `r`: `c` with `cw (c+1) + MR > r.x` and `cw c - ML < r.right()`, and likewise rows
    let c0 = (r.x - MARGIN_R).div_euclid(g.cw).max(0);
    let c1 = ((r.right() + MARGIN_L - 1) / g.cw).min(g.cols - 1);
    let first_row = (((r.y - MARGIN_B) * 3).div_euclid(g.u) - 1).max(0);
    let r0 = (first_row..g.rows)
        .find(|&rr| g.yb(rr) + MARGIN_B > r.y)
        .unwrap_or(g.rows);
    for pass in 0..2 {
        for row in r0..g.rows {
            let oy = g.ya(row);
            if oy - MARGIN_T >= r.bottom() {
                break;
            }
            for col in c0..=c1 {
                let i = (row * g.cols + col) as usize;
                let (c, f) = (ch[i], fg[i]);
                if c == 32 || ((f & BOLD) != 0) != (pass == 1) {
                    continue;
                }
                let m = cache.get(atlas, c, pass == 1, (row % 3) as u8);
                if m.w == 0 {
                    continue;
                }
                let clip = r
                    .intersect(g.footprint(row, col, col))
                    .intersect(mask_rect(m, g.cw * col, oy));
                blit(m, g.cw * col, oy, clip, f & 0xff_ffff, 255, dst, g.w as usize);
            }
        }
    }
}

fn mask_rect(m: &Mask, ox: i32, oy: i32) -> Rect {
    Rect {
        x: ox + m.ox,
        y: oy + m.oy,
        w: m.w as i32,
        h: m.h as i32,
    }
}

/// Composite mask `m` (anchored at the cell origin `(ox, oy)`) in colour `c` and opacity `opa` (0..=255) over `clip`.
#[allow(clippy::too_many_arguments)]
fn blit(m: &Mask, ox: i32, oy: i32, clip: Rect, c: u32, opa: u32, dst: &mut [u32], stride: usize) {
    if clip.is_empty() {
        return;
    }
    let n = clip.w as usize;
    let mx = (clip.x - ox - m.ox) as usize;
    for y in clip.y..clip.bottom() {
        let mrow = ((y - oy - m.oy) as usize) * m.w as usize + mx;
        let drow = y as usize * stride + clip.x as usize;
        let (ms, ds) = (&m.a[mrow..mrow + n], &mut dst[drow..drow + n]);
        if opa >= 255 {
            for (&a, d) in ms.iter().zip(ds) {
                if a != 0 {
                    *d = blend(*d, c, u32::from(a));
                }
            }
        } else {
            for (&a, d) in ms.iter().zip(ds) {
                let a = (u32::from(a) * opa + 127) / 255;
                if a != 0 {
                    *d = blend(*d, c, a);
                }
            }
        }
    }
}

// ================================================================================================ sprites

/// Where a glyph sprite's virtual cell lands: whole device columns, thirds of a device row (the atlas' phases).
struct Place {
    x: i32,
    y: i32,
    phase: u8,
    scale: f64,
}

/// `fontFor(true, size)` quantises the size to 0.1 px of font (`toFixed(1)`); position is rounded to the nearest
/// device column and third of a device row. `None` for non-finite or absurd coordinates.
fn place(g: &Geo, x: f64, y: f64, size: f64) -> Option<Place> {
    if !(x.is_finite() && y.is_finite()) || x.abs() > 1e5 || y.abs() > 1e5 {
        return None;
    }
    let size = if size.is_finite() && size > 0.0 { size } else { 1.0 };
    let px = (0.96 * 20.0 * size * 10.0).round() / 10.0;
    let thirds = (y * f64::from(g.u) + 0.5).floor() as i64;
    Some(Place {
        x: (x * f64::from(g.cw) + 0.5).floor() as i32,
        y: thirds.div_euclid(3) as i32,
        phase: thirds.rem_euclid(3) as u8,
        scale: (px / 19.2).clamp(0.1, 8.0),
    })
}

/// A glyph sprite's background fill: the unrounded cell rectangle.
fn sprite_bg_rect(g: &Geo, x: f64, y: f64) -> Rect {
    let (x0, y0) = (x * f64::from(g.cw), y * g.ch);
    Rect::from_edges(
        x0.floor() as i32,
        y0.floor() as i32,
        (x0 + f64::from(g.cw)).ceil() as i32,
        (y0 + g.ch).ceil() as i32,
    )
}

/// Device bounds of a sprite (`None` when it draws nothing).
fn sprite_bounds(g: &Geo, atlas: &mut Atlas, s: &Sprite) -> Option<Rect> {
    match s {
        Sprite::Glyph { x, y, ch, bg, size, .. } => {
            let p = place(g, *x, *y, *size)?;
            let m = atlas.get(*ch, true, p.scale, p.phase);
            let mut b = if m.w > 0 {
                mask_rect(m, p.x, p.y)
            } else {
                Rect::default()
            };
            if bg.is_some_and(|b| b >= 0) {
                b = b.union(sprite_bg_rect(g, *x, *y));
            }
            (!b.is_empty()).then_some(b)
        }
        _ => shapes::bounds(s, g),
    }
}

fn draw_sprite(g: &Geo, atlas: &mut Atlas, sc: &mut shapes::Scratch, s: &Sprite, clip: Rect, out: &mut [u32]) {
    let stride = g.w as usize;
    let Sprite::Glyph {
        x,
        y,
        ch,
        color,
        bg,
        alpha,
        size,
    } = s
    else {
        shapes::draw(s, g, clip, out, stride, sc);
        return;
    };
    let Some(p) = place(g, *x, *y, *size) else { return };
    let a = alpha.clamp(0.0, 1.0);
    if let Some(b) = bg.filter(|&b| b >= 0) {
        let cell = sprite_bg_rect(g, *x, *y);
        let (x0, y0) = (*x * f64::from(g.cw), *y * g.ch);
        let r = clip.intersect(cell).intersect(g.window());
        for py in r.y..r.bottom() {
            let cy = ((f64::from(py) + 1.0).min(y0 + g.ch) - f64::from(py).max(y0)).clamp(0.0, 1.0);
            for px in r.x..r.right() {
                let cx = ((f64::from(px) + 1.0).min(x0 + f64::from(g.cw)) - f64::from(px).max(x0)).clamp(0.0, 1.0);
                let d = &mut out[py as usize * stride + px as usize];
                *d = blend_f(*d, b as u32 & 0xff_ffff, (cx * cy * a) as f32);
            }
        }
    }
    let m = atlas.get(*ch, true, p.scale, p.phase);
    if m.w > 0 {
        let opa = ((a + 0.2).min(1.0) * 255.0 + 0.5) as u32;
        let r = clip.intersect(mask_rect(m, p.x, p.y)).intersect(g.window());
        blit(m, p.x, p.y, r, color & 0xff_ffff, opa, out, stride);
    }
}

// ================================================================================================ glows

fn glow_rect(g: &Geo, gl: &Glow) -> Option<Rect> {
    if !(gl.x.is_finite() && gl.y.is_finite() && gl.r.is_finite())
        || gl.r <= 0.0
        || gl.x.abs() > 1e5
        || gl.y.abs() > 1e5
    {
        return None;
    }
    let (gx, gy, r) = (
        (gl.x + 0.5) * f64::from(g.cw),
        (gl.y + 0.5) * g.ch,
        gl.r * f64::from(g.cw),
    );
    let b = Rect::from_edges(
        (gx - r).floor() as i32,
        (gy - r).floor() as i32,
        (gx + r).ceil() as i32,
        (gy + r).ceil() as i32,
    )
    .intersect(g.window());
    (!b.is_empty()).then_some(b)
}

/// Mark the damage tiles a glow can change: its disc, not its bounding square.
fn mark_glow(tiles: &mut [u8], tw: i32, g: &Geo, gl: &Glow) {
    let Some(b) = glow_rect(g, gl) else { return };
    let (gx, gy, r) = (
        (gl.x + 0.5) * f64::from(g.cw),
        (gl.y + 0.5) * g.ch,
        gl.r * f64::from(g.cw),
    );
    for ty in b.y / TILE..=(b.bottom() - 1) / TILE {
        // nearest pixel-centre row of this tile row to the glow's centre
        let (lo, hi) = (f64::from(ty * TILE) + 0.5, f64::from((ty + 1) * TILE) - 0.5);
        let dy = if gy < lo {
            lo - gy
        } else if gy > hi {
            gy - hi
        } else {
            0.0
        };
        let half = (r * r - dy * dy).max(0.0).sqrt();
        let row = Rect::from_edges(
            (gx - half - 1.0).floor() as i32,
            ty * TILE,
            (gx + half + 1.0).ceil() as i32,
            (ty + 1) * TILE,
        );
        mark_tiles(tiles, tw, g, row.intersect(b));
    }
}

/// `createRadialGradient(gx, gy, 0, gx, gy, r)` from `rgba(c, a)` to `rgba(c, 0)` drawn with `lighter`: add the
/// premultiplied colour, saturating (so the order of glows does not matter).
fn draw_glow(g: &Geo, gl: &Glow, clip: Rect, out: &mut [u32]) {
    const CHUNK: usize = 32;
    let r = clip.intersect(glow_rect(g, gl).unwrap_or_default());
    let (gx, gy, rad) = (
        ((gl.x + 0.5) * f64::from(g.cw)) as f32,
        ((gl.y + 0.5) * g.ch) as f32,
        (gl.r * f64::from(g.cw)) as f32,
    );
    // canvas clamps alpha to 0..=1 (a NaN alpha adds nothing, as before: `NaN as i32` is 0)
    let a = if gl.a.is_nan() {
        0.0
    } else {
        (gl.a as f32).clamp(0.0, 1.0)
    };
    let inv = 1.0 / rad;
    let rgb = gl.rgb.map(|c| f32::from(c) * a);
    let mut al = [0.0f32; CHUNK];
    for y in r.y..r.bottom() {
        let dy = y as f32 + 0.5 - gy;
        let rem = rad * rad - dy * dy;
        if rem <= 0.0 {
            continue;
        }
        // the pixels of this row that can be inside the disc (one spare pixel each side: outside it `al` is 0)
        let half = rem.sqrt();
        let x0 = ((gx - half - 1.0).floor() as i32).max(r.x);
        let x1 = ((gx + half + 1.0).ceil() as i32).min(r.right());
        if x0 >= x1 {
            continue;
        }
        let row = &mut out[y as usize * g.w as usize..][..g.w as usize];
        for xs in (x0..x1).step_by(CHUNK) {
            let n = (x1 - xs).min(CHUNK as i32) as usize;
            for (k, v) in al[..n].iter_mut().enumerate() {
                let dx = (xs + k as i32) as f32 + 0.5 - gx;
                *v = (1.0 - (dx * dx + dy * dy).sqrt() * inv).max(0.0);
            }
            for (o, &al) in row[xs as usize..xs as usize + n].iter_mut().zip(&al[..n]) {
                // `c * al + 0.5` is in 0..=255.5 (0 <= c <= 255, 0 <= al <= 1: `max` drops a NaN), so truncating it
                // needs no saturation
                let add = |s: u32, c: f32| {
                    // SAFETY: the value is finite and in 0..=255.5, inside i32's range
                    let v = unsafe { (c * al + 0.5).to_int_unchecked::<i32>() } as u32;
                    (((*o >> s) & 255) + v).min(255) << s
                };
                *o = 0xff00_0000 | add(16, rgb[0]) | add(8, rgb[1]) | add(0, rgb[2]);
            }
        }
    }
}

/// A total order on glows (they are drawn sorted: `lighter` commutes, so the engine's order is irrelevant, and
/// two frames' lists can be diffed in one merge pass).
fn glow_cmp(a: &Glow, b: &Glow) -> std::cmp::Ordering {
    a.x.total_cmp(&b.x)
        .then(a.y.total_cmp(&b.y))
        .then(a.r.total_cmp(&b.r))
        .then(a.rgb.cmp(&b.rgb))
        .then(a.a.total_cmp(&b.a))
}

// ================================================================================================ renderer

/// The picture's pixels: the renderer's own, or memory lent by the caller ([`Renderer::lend_output`]).
struct OutBuf {
    own: Vec<u32>,
    lent: Option<(std::ptr::NonNull<u32>, usize)>,
}

impl std::ops::Deref for OutBuf {
    type Target = [u32];
    fn deref(&self) -> &[u32] {
        match self.lent {
            // SAFETY: `lend_output`'s contract: valid, aligned and ours alone while lent
            Some((p, n)) => unsafe { std::slice::from_raw_parts(p.as_ptr(), n) },
            None => &self.own,
        }
    }
}

impl std::ops::DerefMut for OutBuf {
    fn deref_mut(&mut self) -> &mut [u32] {
        match self.lent {
            // SAFETY: as above; `&mut self` makes this the only reference the renderer hands out
            Some((p, n)) => unsafe { std::slice::from_raw_parts_mut(p.as_ptr(), n) },
            None => &mut self.own,
        }
    }
}

/// The software renderer. See the crate docs.
pub struct Renderer {
    g: Geo,
    atlas: Atlas,
    cache: GlyphCache,
    sky: Sky,
    shape_scratch: shapes::Scratch,
    /// sky + cell fills of the static grid
    base: Vec<u32>,
    /// `base` + the static grid's glyphs
    stat: Vec<u32>,
    /// the picture
    out: OutBuf,
    /// What `base` / `stat` were last painted from (`pch` / `pfg` / `pbg`).
    pch: Vec<u16>,
    pfg: Vec<u32>,
    pbg: Vec<i32>,
    changed: Vec<u32>,
    /// Damage tiles of the frame being drawn (1 = may change).
    tiles: Vec<u8>,
    tw: i32,
    th: i32,
    /// The cells the previous frame drew differently from the static grid.
    prev_touched: Vec<u32>,
    /// Scratch: the current frame's touched cells as flags, and as runs `(row, first col, last col)`.
    touched_flag: Vec<u8>,
    runs: Vec<(u16, u16, u16)>,
    prev_glows: Vec<Glow>,
    glows: Vec<Glow>,
    glow_rects: Vec<Option<Rect>>,
    prev_sprites: Vec<Sprite>,
    prev_sprite_rects: Vec<Option<Rect>>,
    sprite_rects: Vec<Option<Rect>>,
    /// Run extraction scratch: open rectangles `(tile x0, tile x1, first tile row)`.
    open: Vec<(i32, i32, i32)>,
    next_open: Vec<(i32, i32, i32)>,
    damage: Damage,
    /// The shape of the damage rectangles.
    damage_mode: DamageMode,
}

impl Renderer {
    /// A renderer for a `width × height` window. `width` must be a multiple of 160 (800 for the desklet: 5 px cells),
    /// `height` at most the grid's height (833 of 833⅓).
    pub fn new(width: u32, height: u32) -> Renderer {
        let g = Geo::new(width as i32, height as i32);
        let n = (g.w * g.h) as usize;
        let cells = (g.cols * g.rows) as usize;
        let (tw, th) = ((g.w + TILE - 1) / TILE, (g.h + TILE - 1) / TILE);
        Renderer {
            atlas: Atlas::new(f64::from(g.cw), g.ch),
            cache: GlyphCache::default(),
            sky: Sky::new(g.cw, g.u, g.rows, g.h),
            shape_scratch: shapes::Scratch::default(),
            base: vec![0xff00_0000; n],
            stat: vec![0xff00_0000; n],
            out: OutBuf {
                own: vec![0xff00_0000; n],
                lent: None,
            },
            pch: vec![0; cells],
            pfg: vec![0; cells],
            pbg: vec![-2; cells],
            changed: Vec::new(),
            tiles: vec![0; (tw * th) as usize],
            tw,
            th,
            prev_touched: Vec::new(),
            touched_flag: vec![0; cells],
            runs: Vec::new(),
            prev_glows: Vec::new(),
            glows: Vec::new(),
            glow_rects: Vec::new(),
            prev_sprites: Vec::new(),
            prev_sprite_rects: Vec::new(),
            sprite_rects: Vec::new(),
            open: Vec::new(),
            next_open: Vec::new(),
            damage: Damage::default(),
            damage_mode: DamageMode::Tiles,
            g,
        }
    }

    /// The picture: premultiplied ARGB32 (all pixels opaque), `width` px per row, as Cairo's `FORMAT_ARGB32`.
    pub fn pixels(&self) -> &[u32] {
        &self.out
    }

    /// Draw into memory the caller provides (`width × height` pixels at `ptr`, e.g. a shared-memory image the display
    /// reads) instead of the renderer's own buffer, which is freed. The current picture is copied there first.
    ///
    /// # Safety
    /// `ptr` must be valid for reads and writes of `width × height` `u32`s and aligned for them, and nothing else may
    /// write to that memory, or read it while [`Renderer::draw`] runs, until [`Renderer::reclaim_output`] is called or
    /// the renderer is dropped.
    pub unsafe fn lend_output(&mut self, ptr: std::ptr::NonNull<u32>) {
        let n = (self.g.w * self.g.h) as usize;
        // SAFETY: the caller guarantees `n` writable, aligned u32s that nothing else uses.
        let dst = unsafe { std::slice::from_raw_parts_mut(ptr.as_ptr(), n) };
        dst.copy_from_slice(&self.out);
        self.out = OutBuf {
            own: Vec::new(),
            lent: Some((ptr, n)),
        };
    }

    /// Go back to a buffer of the renderer's own (with a copy of the picture), e.g. before lent memory goes away.
    pub fn reclaim_output(&mut self) {
        if self.out.lent.is_some() {
            self.out = OutBuf {
                own: self.out.to_vec(),
                lent: None,
            };
        }
    }

    /// Shape the damage of every later [`Renderer::draw`] (see [`DamageMode`]): fewer, larger rectangles for a
    /// display path where every rectangle has a fixed cost. The pixels drawn do not change.
    pub fn set_damage_mode(&mut self, mode: DamageMode) {
        self.damage_mode = mode;
    }

    /// How many glyph masks the atlas has built so far (diagnostics: sprite sizes are quantised, so this stays small).
    pub fn cached_masks(&self) -> usize {
        self.atlas.len()
    }

    pub fn width(&self) -> u32 {
        self.g.w as u32
    }

    pub fn height(&self) -> u32 {
        self.g.h as u32
    }

    /// Mark the tiles `r` touches.
    fn mark(&mut self, r: Rect) {
        mark_tiles(&mut self.tiles, self.tw, &self.g, r);
    }

    /// Repaint `base` and `stat` over `r` from the static grid.
    fn paint_static(&mut self, r: Rect, ch: &[u16], fg: &[u32], bg: &[i32]) {
        let r = r.intersect(self.g.window());
        base_region(&self.g, &self.sky, r, bg, bg, &mut self.base, None);
        let stride = self.g.w as usize;
        for y in r.y..r.bottom() {
            let (lo, hi) = (
                y as usize * stride + r.x as usize,
                y as usize * stride + r.right() as usize,
            );
            self.stat[lo..hi].copy_from_slice(&self.base[lo..hi]);
        }
        glyphs(&self.g, &mut self.cache, &mut self.atlas, ch, fg, r, &mut self.stat);
    }

    /// `syncStatic`: repaint the static layers where the static grid changed since the last paint. Returns true when
    /// the whole window was repainted. The repainted areas are marked as damage.
    fn sync_static(&mut self, st: &engine::GridRef<'_>) -> bool {
        let n = st.ch.len();
        self.changed.clear();
        for i in 0..n {
            if st.ch[i] != self.pch[i] || st.fg[i] != self.pfg[i] || st.bg[i] != self.pbg[i] {
                self.changed.push(i as u32);
                (self.pch[i], self.pfg[i], self.pbg[i]) = (st.ch[i], st.fg[i], st.bg[i]);
            }
        }
        if self.changed.is_empty() {
            return false;
        }
        if self.changed.len() * FULL_STATIC_FRACTION > n {
            let w = self.g.window();
            self.paint_static(w, st.ch, st.fg, st.bg);
            self.mark(w);
            return true;
        }
        let cols = self.g.cols as usize;
        let mut k = 0;
        while k < self.changed.len() {
            let i0 = self.changed[k] as usize;
            let (row, c0) = (i0 / cols, i0 % cols);
            let mut c1 = c0;
            k += 1;
            while k < self.changed.len() && self.changed[k] as usize == row * cols + c1 + 1 {
                c1 += 1;
                k += 1;
            }
            let r = self.g.footprint(row as i32, c0 as i32, c1 as i32);
            self.paint_static(r, st.ch, st.fg, st.bg);
            self.mark(r);
        }
        false
    }

    /// Draw frame `fi` (with the editor overlay `ui` and the extra sprites `extra`, drawn after the frame's own) from
    /// `eng` and return what changed since the previous `draw`.
    ///
    /// The result depends only on `eng`'s state and `fi`, never on what was drawn before or on what other callers did
    /// to `eng` in between: calling it on a fresh renderer gives identical pixels. (The first call, or one after the
    /// static grid changed a lot, damages the whole window.)
    pub fn draw(&mut self, eng: &mut Engine, fi: i64, ui: Option<&Ui>, extra: &[Sprite]) -> Damage {
        #[cfg(feature = "phase-timers")]
        let mut tt = std::time::Instant::now();
        let (fr, st) = eng.frame_with_static(fi, ui);
        phase!(0, tt);
        self.tiles.fill(0);
        let full_static = self.sync_static(&st);
        phase!(1, tt);
        let g = &self.g;
        let cols = g.cols as usize;

        // ---- cells: touched now and before
        for &i in &self.prev_touched {
            let (r, c) = ((i as usize / cols) as i32, (i as usize % cols) as i32);
            let f = g.footprint(r, c, c);
            mark_tiles(&mut self.tiles, self.tw, g, f);
        }
        for &i in &fr.touched {
            let i = i as usize;
            self.touched_flag[i] = 1;
            let f = g.footprint((i / cols) as i32, (i % cols) as i32, (i % cols) as i32);
            mark_tiles(&mut self.tiles, self.tw, g, f);
        }
        self.runs.clear();
        for row in 0..g.rows as usize {
            let flags = &self.touched_flag[row * cols..(row + 1) * cols];
            let mut c = 0;
            while c < cols {
                if flags[c] == 0 {
                    c += 1;
                    continue;
                }
                let c0 = c;
                while c < cols && flags[c] != 0 {
                    c += 1;
                }
                self.runs.push((row as u16, c0 as u16, (c - 1) as u16));
            }
        }
        for &i in &fr.touched {
            self.touched_flag[i as usize] = 0;
        }

        phase!(2, tt);
        // ---- glows: a merge diff of the sorted lists marks what appeared or went away
        self.glows.clear();
        self.glows.extend(fr.glows.iter().cloned());
        self.glows.sort_by(glow_cmp);
        self.glow_rects.clear();
        self.glow_rects.extend(self.glows.iter().map(|gl| glow_rect(g, gl)));
        let (mut a, mut b) = (0, 0);
        while a < self.glows.len() || b < self.prev_glows.len() {
            let ord = match (self.glows.get(a), self.prev_glows.get(b)) {
                (Some(x), Some(y)) => glow_cmp(x, y),
                (Some(_), None) => std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Greater,
            };
            match ord {
                std::cmp::Ordering::Equal => {
                    a += 1;
                    b += 1;
                }
                std::cmp::Ordering::Less => {
                    mark_glow(&mut self.tiles, self.tw, g, &self.glows[a]);
                    a += 1;
                }
                std::cmp::Ordering::Greater => {
                    mark_glow(&mut self.tiles, self.tw, g, &self.prev_glows[b]);
                    b += 1;
                }
            }
        }

        phase!(3, tt);
        // ---- sprites: the frame's, then the caller's; changed by position
        let n_sprites = fr.sprites.len() + extra.len();
        let sprite = |k: usize| {
            if k < fr.sprites.len() {
                &fr.sprites[k]
            } else {
                &extra[k - fr.sprites.len()]
            }
        };
        self.sprite_rects.clear();
        for k in 0..n_sprites {
            let b = sprite_bounds(g, &mut self.atlas, sprite(k)).map(|b| b.intersect(g.window()));
            self.sprite_rects.push(b.filter(|b| !b.is_empty()));
        }
        for k in 0..n_sprites.max(self.prev_sprites.len()) {
            if k < n_sprites && k < self.prev_sprites.len() && *sprite(k) == self.prev_sprites[k] {
                continue;
            }
            for r in [self.sprite_rects.get(k), self.prev_sprite_rects.get(k)]
                .into_iter()
                .flatten()
                .flatten()
            {
                mark_tiles(&mut self.tiles, self.tw, g, *r);
            }
        }

        phase!(4, tt);
        // ---- the damage
        let set = self.tiles.iter().filter(|&&t| t != 0).count();
        if full_static || set * 100 * (TILE * TILE) as usize > FULL_DAMAGE_PERCENT * (g.w * g.h) as usize {
            self.tiles.fill(1);
        }
        self.damage.rects.clear();
        match self.damage_mode {
            DamageMode::Tiles => extract_rects(
                &self.tiles,
                self.tw,
                self.th,
                g,
                &mut self.open,
                &mut self.next_open,
                &mut self.damage.rects,
            ),
            DamageMode::Bounds => {
                if let Some(b) = tile_bounds(&self.tiles, self.tw, g) {
                    self.damage.rects.push(b);
                }
            }
            DamageMode::Bands { height, gap } => {
                band_rects(&self.tiles, self.tw, self.th, g, height, gap, &mut self.damage.rects)
            }
        }

        // ---- redraw the damaged tiles, band by band (the three full-size layers stay cache-warm that way): restore
        // from the static picture, redraw the touched cells from the frame grid, then the glows and the sprites
        // (in list order), each only over the damaged tiles inside its own bounds. Every pixel belongs to one band and
        // to one run, so nothing is drawn twice.
        phase!(5, tt);
        let stride = g.w as usize;
        let mut first_run = 0;
        for y0 in (0..g.h).step_by(BAND as usize) {
            let band = Rect::from_edges(0, y0, g.w, (y0 + BAND).min(g.h));
            let (out, stat) = (&mut self.out, &self.stat);
            tile_runs(&self.tiles, self.tw, band, |r| {
                for y in r.y..r.bottom() {
                    let (lo, hi) = (
                        y as usize * stride + r.x as usize,
                        y as usize * stride + r.right() as usize,
                    );
                    out[lo..hi].copy_from_slice(&stat[lo..hi]);
                }
            });
            phase!(6, tt);
            // touched-cell runs are in row order: skip those entirely above the band, stop at the first below it
            while first_run < self.runs.len() && g.footprint(i32::from(self.runs[first_run].0), 0, 0).bottom() <= y0 {
                first_run += 1;
            }
            for &(row, c0, c1) in &self.runs[first_run..] {
                let q = g.footprint(i32::from(row), i32::from(c0), i32::from(c1));
                if q.y >= band.bottom() {
                    break;
                }
                let q = q.intersect(band);
                if q.is_empty() {
                    continue;
                }
                phase!(7, tt);
                base_region(g, &self.sky, q, &fr.bg, st.bg, &mut self.out, Some(&self.base));
                phase!(10, tt);
                glyphs(g, &mut self.cache, &mut self.atlas, &fr.ch, &fr.fg, q, &mut self.out);
                phase!(11, tt);
            }
            phase!(7, tt);
            for (gl, gr) in self.glows.iter().zip(&self.glow_rects) {
                if let Some(gr) = gr.map(|gr| gr.intersect(band)).filter(|gr| !gr.is_empty()) {
                    let out = &mut self.out;
                    tile_runs(&self.tiles, self.tw, gr, |r| draw_glow(g, gl, r, out));
                }
            }
            phase!(8, tt);
            for k in 0..n_sprites {
                if let Some(sr) = self.sprite_rects[k]
                    .map(|sr| sr.intersect(band))
                    .filter(|sr| !sr.is_empty())
                {
                    let (atlas, sc, out) = (&mut self.atlas, &mut self.shape_scratch, &mut self.out);
                    tile_runs(&self.tiles, self.tw, sr, |r| {
                        draw_sprite(g, atlas, sc, sprite(k), r, out)
                    });
                }
            }
            phase!(9, tt);
        }

        // ---- remember this frame for the next
        self.prev_touched.clear();
        self.prev_touched.extend(fr.touched.iter().map(|&i| i as u32));
        std::mem::swap(&mut self.prev_glows, &mut self.glows);
        self.prev_sprites.clear();
        self.prev_sprites.extend((0..n_sprites).map(|k| sprite(k).clone()));
        std::mem::swap(&mut self.prev_sprite_rects, &mut self.sprite_rects);
        self.damage.clone()
    }
}

/// Call `f` with the parts of `bounds` (a rectangle inside the window) that lie on marked tiles: horizontal runs, one
/// tile row high, that do not overlap.
fn tile_runs(tiles: &[u8], tw: i32, bounds: Rect, mut f: impl FnMut(Rect)) {
    if bounds.is_empty() {
        return;
    }
    for ty in bounds.y / TILE..=(bounds.bottom() - 1) / TILE {
        let row = &tiles[(ty * tw) as usize..((ty + 1) * tw) as usize];
        let (mut tx, tx_end) = (bounds.x / TILE, (bounds.right() - 1) / TILE);
        while tx <= tx_end {
            if row[tx as usize] == 0 {
                tx += 1;
                continue;
            }
            let t0 = tx;
            while tx <= tx_end && row[tx as usize] != 0 {
                tx += 1;
            }
            let r = Rect::from_edges(t0 * TILE, ty * TILE, tx * TILE, (ty + 1) * TILE).intersect(bounds);
            if !r.is_empty() {
                f(r);
            }
        }
    }
}

/// The bounding box of the set tiles, inside the window (`None` when no tile is set).
fn tile_bounds(tiles: &[u8], tw: i32, g: &Geo) -> Option<Rect> {
    let (mut b, tw) = (Rect::default(), tw as usize);
    for (ty, row) in tiles.chunks_exact(tw).enumerate() {
        if let (Some(x0), Some(x1)) = (row.iter().position(|&t| t != 0), row.iter().rposition(|&t| t != 0)) {
            let ty = ty as i32;
            b = b.union(Rect::from_edges(
                x0 as i32 * TILE,
                ty * TILE,
                (x1 as i32 + 1) * TILE,
                (ty + 1) * TILE,
            ));
        }
    }
    let b = b.intersect(g.window());
    (!b.is_empty()).then_some(b)
}

/// [`DamageMode::Bands`]: per band of tile rows, the runs of columns holding a damaged tile (joined across short
/// gaps), each as the bounding box of its tiles, inside the window. Runs of one band never overlap, nor do bands.
fn band_rects(tiles: &[u8], tw: i32, th: i32, g: &Geo, height: i32, gap: i32, out: &mut Vec<Rect>) {
    let band = (height / TILE).max(1);
    let gap = if gap == i32::MAX { tw } else { gap.max(0) / TILE };
    let tw_u = tw as usize;
    let mut emit = |x0: i32, x1: i32, y0: i32, y1: i32| {
        let r = Rect::from_edges(x0 * TILE, y0 * TILE, (x1 + 1) * TILE, (y1 + 1) * TILE).intersect(g.window());
        if !r.is_empty() {
            out.push(r);
        }
    };
    let mut b0 = 0;
    while b0 < th {
        let b1 = (b0 + band).min(th);
        // the open run: (first column, last column, first row, last row)
        let mut run: Option<(i32, i32, i32, i32)> = None;
        for tx in 0..tw {
            let (mut lo, mut hi) = (i32::MAX, -1);
            for ty in b0..b1 {
                if tiles[ty as usize * tw_u + tx as usize] != 0 {
                    lo = lo.min(ty);
                    hi = ty;
                }
            }
            if hi < 0 {
                continue;
            }
            run = match run {
                Some((x0, x1, y0, y1)) if tx - x1 - 1 <= gap => Some((x0, tx, y0.min(lo), y1.max(hi))),
                Some((x0, x1, y0, y1)) => {
                    emit(x0, x1, y0, y1);
                    Some((tx, tx, lo, hi))
                }
                None => Some((tx, tx, lo, hi)),
            };
        }
        if let Some((x0, x1, y0, y1)) = run {
            emit(x0, x1, y0, y1);
        }
        b0 = b1;
    }
}

fn mark_tiles(tiles: &mut [u8], tw: i32, g: &Geo, r: Rect) {
    let r = r.intersect(g.window());
    if r.is_empty() {
        return;
    }
    let (tx0, tx1, ty0, ty1) = (r.x / TILE, (r.right() - 1) / TILE, r.y / TILE, (r.bottom() - 1) / TILE);
    for ty in ty0..=ty1 {
        let row = (ty * tw) as usize;
        tiles[row + tx0 as usize..=row + tx1 as usize].fill(1);
    }
}

/// Merge the set tiles into non-overlapping rectangles: runs along each tile row, joined with the identical run
/// of the row above.
fn extract_rects(
    tiles: &[u8],
    tw: i32,
    th: i32,
    g: &Geo,
    open: &mut Vec<(i32, i32, i32)>,
    next: &mut Vec<(i32, i32, i32)>,
    out: &mut Vec<Rect>,
) {
    let emit = |x0: i32, x1: i32, y0: i32, y1: i32, out: &mut Vec<Rect>| {
        out.push(Rect::from_edges(
            (x0 * TILE).min(g.w),
            (y0 * TILE).min(g.h),
            ((x1 + 1) * TILE).min(g.w),
            (y1 * TILE).min(g.h),
        ));
    };
    open.clear();
    for ty in 0..=th {
        next.clear();
        if ty < th {
            let row = &tiles[(ty * tw) as usize..((ty + 1) * tw) as usize];
            let mut x = 0;
            while x < tw {
                if row[x as usize] == 0 {
                    x += 1;
                    continue;
                }
                let x0 = x;
                while x < tw && row[x as usize] != 0 {
                    x += 1;
                }
                // continue an open rectangle with the same span, else start one
                let start = open
                    .iter()
                    .position(|&(a, b, _)| a == x0 && b == x - 1)
                    .map_or(ty, |p| open[p].2);
                next.push((x0, x - 1, start));
            }
        }
        for &(a, b, y0) in open.iter() {
            if !next.iter().any(|&(c, d, s)| c == a && d == b && s == y0) {
                emit(a, b, y0, ty, out);
            }
        }
        std::mem::swap(open, next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every device row shows cell rows whose weights add up to 3 thirds, and every cell row is the first or second
    /// row of some device rows.
    #[test]
    fn row_weights_tile_the_window() {
        let g = Geo::new(800, 833);
        let mut share = vec![0u32; g.rows as usize];
        for y in 0..g.h as usize {
            let (a, b, wa) = (usize::from(g.row_a[y]), usize::from(g.row_b[y]), u32::from(g.row_wa[y]));
            assert!((1..=3).contains(&wa));
            share[a] += wa;
            if a != b {
                share[b] += 3 - wa;
            }
        }
        // 25 thirds per cell row (the last one is cut by the window: 833 of 833⅓ px)
        assert!(share[..99].iter().all(|&s| s == 25), "{:?}", &share[..99]);
        assert!(share[99] >= 23);
        assert_eq!((g.ya(1), g.ya(2), g.ya(3), g.ya(99)), (8, 16, 25, 825));
        assert_eq!((g.yb(0), g.yb(1), g.yb(2)), (9, 17, 25));
    }

    /// `blend` is exactly the per-channel `round(d (255 - a) / 255 + c a / 255)` (Jim Blinn's div255) for every
    /// channel value and coverage.
    #[test]
    fn blend_is_exact_per_channel() {
        let div255 = |v: u32| {
            let v = v + 128;
            (v + (v >> 8)) >> 8
        };
        for a in 0..=255u32 {
            for dc in 0..=255u32 {
                for cc in 0..=255u32 {
                    let want = (div255(dc * (255 - a) + cc * a) * 0x01_0101) | 0xff00_0000;
                    let got = blend(0xff00_0000 | (dc * 0x01_0101), cc * 0x01_0101, a);
                    assert_eq!(got, want, "a {a} d {dc} c {cc}");
                }
            }
        }
    }

    fn overlaps(rects: &[Rect]) -> bool {
        rects
            .iter()
            .enumerate()
            .any(|(i, a)| rects[i + 1..].iter().any(|b| !a.intersect(*b).is_empty()))
    }

    #[test]
    fn damage_rects_merge_runs_and_do_not_overlap() {
        let g = Geo::new(800, 833);
        let (tw, th) = ((g.w + TILE - 1) / TILE, (g.h + TILE - 1) / TILE);
        let mut tiles = vec![0u8; (tw * th) as usize];
        let (mut open, mut next, mut out) = (Vec::new(), Vec::new(), Vec::new());
        // a 3 x 2 block, an L shape and a lone tile on the right edge / bottom edge
        for (tx, ty) in [
            (1, 1),
            (2, 1),
            (3, 1),
            (1, 2),
            (2, 2),
            (3, 2),
            (10, 5),
            (10, 6),
            (11, 6),
            (tw - 1, th - 1),
        ] {
            tiles[(ty * tw + tx) as usize] = 1;
        }
        extract_rects(&tiles, tw, th, &g, &mut open, &mut next, &mut out);
        assert!(!overlaps(&out));
        assert!(
            out.contains(&Rect {
                x: 4,
                y: 4,
                w: 12,
                h: 8
            }),
            "{out:?}"
        );
        assert!(out.contains(&Rect {
            x: 40,
            y: 20,
            w: 4,
            h: 4
        }));
        assert!(out.contains(&Rect {
            x: 40,
            y: 24,
            w: 8,
            h: 4
        }));
        // the corner tile is cut by the window (833 is not a multiple of 4)
        assert!(
            out.contains(&Rect {
                x: 796,
                y: 832,
                w: 4,
                h: 1
            }),
            "{out:?}"
        );
        let tile_px: i32 = out.iter().map(|r| r.w * r.h).sum();
        assert_eq!(tile_px, 12 * 8 + 16 + 32 + 4);
    }

    #[test]
    fn glyph_sprite_placement_quantises() {
        let g = Geo::new(800, 833);
        let p = place(&g, 10.3, 20.5, 1.0).unwrap();
        assert_eq!((p.x, p.y, p.phase), (52, 171, 0)); // x = 51.5 rounds up; y = 20.5 x 25 / 3 = 170.83 -> 513 thirds
        assert_eq!(place(&g, 10.3, 20.5, 1.0).unwrap().scale, 1.0);
        // sizes in the same 0.1 px of font share a scale (a continuous flake size does not make an atlas entry each)
        let (a, b) = (place(&g, 0.0, 0.0, 1.301).unwrap(), place(&g, 0.0, 0.0, 1.303).unwrap());
        assert_eq!(a.scale, b.scale);
        assert_ne!(a.scale, place(&g, 0.0, 0.0, 1.35).unwrap().scale);
        // negative coordinates floor, they do not truncate towards zero
        let n = place(&g, -0.3, -0.2, 1.0).unwrap(); // y = -5 thirds = -2 rows + 1 third
        assert_eq!((n.x, n.y, n.phase), (-1, -2, 1));
        assert!(place(&g, f64::NAN, 0.0, 1.0).is_none());
    }
}
