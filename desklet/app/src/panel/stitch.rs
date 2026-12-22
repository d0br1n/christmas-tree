//! The panel's own pictures, drawn with Cairo: stitches on a grid (as the tree is glyphs on a grid) for the drawers'
//! motifs, the knitted band and the pattern on the chest, and the small pictures on the brush and colour keys.

use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::rc::Rc;

use gtk::prelude::*;

pub type Rgb = (f64, f64, f64);

const fn rgb(hex: u32) -> Rgb {
    (
        ((hex >> 16) & 255) as f64 / 255.0,
        ((hex >> 8) & 255) as f64 / 255.0,
        (hex & 255) as f64 / 255.0,
    )
}

/// `@snow` and `@gold_hi` of the style sheet.
const SNOW: Rgb = rgb(0xf6f3ed);
const GOLD: Rgb = rgb(0xf6cb6c);
/// The chest's pattern: `@red_edge` on `@red_lo`, tone on tone.
const WEAVE: Rgb = rgb(0x741318);
const INK: Rgb = rgb(0x1d1918);
const WIRE: Rgb = rgb(0xc3cac6);

/// The size of one stitch, and the thread's gap inside it.
const STITCH: f64 = 3.0;
const GAP: f64 = 0.5;

fn stitch(cr: &cairo::Context, x: i32, y: i32) {
    cr.rectangle(f64::from(x) * STITCH, f64::from(y) * STITCH, STITCH - GAP, STITCH - GAP);
}

fn paint(cr: &cairo::Context, (r, g, b): Rgb, alpha: f64) {
    cr.set_source_rgba(r, g, b, alpha);
    let _ = cr.fill();
}

// ---------------------------------------------------------------------------------------------------- drawer motifs

pub type Grid = [&'static str; 11];

pub const BAUBLE: Grid = [
    "....###....",
    "....#.#....",
    "....###....",
    "..#######..",
    ".#########.",
    ".#.#.#.#.#.",
    ".##.#.#.##.",
    ".#.#.#.#.#.",
    ".#########.",
    "..#######..",
    "....###....",
];
pub const WREATH: Grid = [
    "...#####...",
    "..##.#.##..",
    ".##.....##.",
    "##.......##",
    "#.#.....#.#",
    "##.......##",
    "#.#.....#.#",
    "##.......##",
    ".##.#.#.##.",
    "..##.#.##..",
    "...#.#.#...",
];
pub const BULB: Grid = [
    "....###....",
    "....###....",
    "...........",
    "#..#####..#",
    "...#.###...",
    ".#.#.###.#.",
    "...#####...",
    "#..#####..#",
    "....###....",
    "....###....",
    ".....#.....",
];
pub const TREE: Grid = [
    ".....#.....",
    "....###....",
    "...#.#.#...",
    "....###....",
    "...#####...",
    "..#.#.#.#..",
    "...#####...",
    "..#######..",
    ".#.#.#.#.#.",
    ".#########.",
    ".....#.....",
];
pub const FLAKE: Grid = [
    ".....#.....",
    "...#.#.#...",
    "....###....",
    ".#...#...#.",
    "..#.###.#..",
    "###########",
    "..#.###.#..",
    ".#...#...#.",
    "....###....",
    "...#.#.#...",
    ".....#.....",
];

/// A drawer's stitched motif: snow, or gold while the drawer is out.
#[derive(Clone)]
pub struct Motif {
    pub area: gtk::DrawingArea,
    gold: Rc<Cell<bool>>,
}

impl Motif {
    pub fn new(grid: &'static Grid) -> Motif {
        let area = gtk::DrawingArea::new();
        let side = grid.len() as i32 * STITCH as i32;
        area.set_size_request(side, side);
        area.set_valign(gtk::Align::Center);
        let gold = Rc::new(Cell::new(false));
        let g = gold.clone();
        area.connect_draw(move |_, cr| {
            for (y, row) in grid.iter().enumerate() {
                for (x, _) in row.bytes().enumerate().filter(|(_, c)| *c == b'#') {
                    stitch(cr, x as i32, y as i32);
                }
            }
            paint(cr, if g.get() { GOLD } else { SNOW }, 1.0);
            glib::Propagation::Stop
        });
        Motif { area, gold }
    }

    pub fn set_gold(&self, gold: bool) {
        if self.gold.replace(gold) != gold {
            self.area.queue_draw();
        }
    }
}

// ---------------------------------------------------------------------------------------------------- the band

/// The knitted band's repeat: star, diamond, tree, diamond.
const BAND: [&str; 7] = [
    "#..#..#..........#..........",
    ".#.#.#....#.....###.....#...",
    "..###....#.#.....#.....#.#..",
    "###.###.#...#...###...#...#.",
    "..###....#.#...#####...#.#..",
    ".#.#.#....#...#######...#...",
    "#..#..#..........#..........",
];
/// How long one sweep takes.
const SWEEP_US: i64 = 700_000;
/// How many stitches on each side of the sweep's front are lit, and bare when it undoes.
const LIT: i32 = 14;
const BARE: i32 = 6;

/// The band across the chest's top. [`sweep`](Band::sweep) runs once over it to say that something happened to the
/// whole tree; otherwise it is still.
pub struct Band {
    pub area: gtk::DrawingArea,
    /// The stitch the sweep has reached, and whether it lights the stitches gold or takes them out.
    front: Rc<Cell<Option<(i32, bool)>>>,
    tick: Rc<RefCell<Option<gtk::TickCallbackId>>>,
}

impl Band {
    pub fn new() -> Band {
        let area = gtk::DrawingArea::new();
        area.set_size_request(-1, BAND.len() as i32 * STITCH as i32);
        let front = Rc::new(Cell::new(None));
        let f = front.clone();
        area.connect_draw(move |a, cr| {
            draw_band(cr, a.allocated_width(), f.get());
            glib::Propagation::Stop
        });
        Band {
            area,
            front,
            tick: Rc::default(),
        }
    }

    /// One pass over the band: gold from the left (`gold`), or from the right taking the stitches out. Nothing when
    /// the system's animations are off.
    pub fn sweep(&self, gold: bool) {
        if let Some(id) = self.tick.borrow_mut().take() {
            id.remove();
        }
        self.front.set(None);
        self.area.queue_draw();
        if !animations(&self.area) || !self.area.is_mapped() {
            return;
        }
        let (front, tick, start) = (self.front.clone(), self.tick.clone(), Cell::new(None));
        let id = self.area.add_tick_callback(move |a, clock| {
            let now = clock.frame_time();
            let t0 = start.get().unwrap_or(now);
            start.set(Some(t0));
            let p = (now - t0) as f64 / SWEEP_US as f64;
            a.queue_draw();
            if p >= 1.0 {
                front.set(None);
                tick.borrow_mut().take();
                return glib::ControlFlow::Break;
            }
            let n = f64::from(a.allocated_width()) / STITCH;
            let at = f64::from(-LIT) + p * (n + 2.0 * f64::from(LIT));
            front.set(Some(((if gold { at } else { n - at }) as i32, gold)));
            glib::ControlFlow::Continue
        });
        *self.tick.borrow_mut() = Some(id);
    }

    /// A sweep is running (tests).
    #[cfg(test)]
    pub fn is_sweeping(&self) -> bool {
        self.tick.borrow().is_some()
    }
}

/// The system lets widgets animate (`gtk-enable-animations`).
pub fn animations(w: &impl IsA<gtk::Widget>) -> bool {
    w.settings().is_none_or(|s| s.is_gtk_enable_animations())
}

fn draw_band(cr: &cairo::Context, width: i32, front: Option<(i32, bool)>) {
    let period = BAND[0].len() as i32;
    let n = (f64::from(width) / STITCH).ceil() as i32;
    let off = (n - 1 - period * (n / period)) / 2;
    for x in 0..n {
        let col = (x - off).rem_euclid(period) as usize;
        for (y, row) in BAND.iter().enumerate() {
            if row.as_bytes()[col] == b'#' {
                stitch(cr, x, y as i32);
            }
        }
        let near = front.map(|(at, gold)| ((x - at).abs(), gold));
        match near {
            Some((d, true)) if d < LIT => paint(cr, GOLD, 1.0),
            Some((d, false)) if d < BARE => cr.new_path(),
            Some((d, false)) if d < LIT => paint(cr, SNOW, 0.45),
            _ => paint(cr, SNOW, 1.0),
        }
    }
}

// ---------------------------------------------------------------------------------------------------- the chest

/// Draw the chest's pattern behind the children of `w` (the eight-petalled rose of Nordic mittens, tone on tone). The
/// widget must have no CSS background of its own.
pub fn weave_behind(w: &impl IsA<gtk::Widget>) {
    let tile: RefCell<Option<(i32, cairo::SurfacePattern)>> = RefCell::new(None);
    w.connect_draw(move |w, cr| {
        let scale = w.scale_factor();
        let mut tile = tile.borrow_mut();
        if tile.as_ref().is_none_or(|(s, _)| *s != scale) {
            *tile = weave_tile(scale).map(|t| (scale, t));
        }
        if let Some((_, t)) = tile.as_ref()
            && cr.set_source(t).is_ok()
        {
            let _ = cr.paint();
        }
        glib::Propagation::Proceed
    });
}

/// Stitches in one repeat of the pattern.
const REPEAT: i32 = 24;

fn weave_tile(scale: i32) -> Option<cairo::SurfacePattern> {
    let px = REPEAT * STITCH as i32 * scale;
    let s = cairo::ImageSurface::create(cairo::Format::ARgb32, px, px).ok()?;
    s.set_device_scale(f64::from(scale), f64::from(scale));
    let cr = cairo::Context::new(&s).ok()?;
    // one petal between an axis and a diagonal; mirrored eight ways
    let petal = |x: i32, y: i32| (1..=4).contains(&x) && y > x && y <= x + 4;
    for y in -8i32..=8 {
        for x in -8i32..=8 {
            if petal(x.abs(), y.abs()) || petal(y.abs(), x.abs()) {
                stitch(&cr, x + REPEAT / 2, y + REPEAT / 2);
            }
        }
    }
    for (x, y) in (-2i32..=2).flat_map(|y| (-2i32..=2).map(move |x| (x, y))) {
        if x.abs() + y.abs() == 2 {
            stitch(&cr, x.rem_euclid(REPEAT), y.rem_euclid(REPEAT));
        }
    }
    paint(&cr, WEAVE, 1.0);
    drop(cr);
    let p = cairo::SurfacePattern::create(&s);
    p.set_extend(cairo::Extend::Repeat);
    Some(p)
}

// ---------------------------------------------------------------------------------------------------- key pictures

/// The size of the picture on a key.
pub const PIC_W: i32 = 44;
pub const PIC_H: i32 = 20;

/// Four bulbs on a wire, in the colours of a light scheme.
pub fn bulbs(colors: [u32; 4]) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_size_request(PIC_W, PIC_H);
    area.set_halign(gtk::Align::Center);
    area.connect_draw(move |_, cr| {
        cr.set_line_width(1.2);
        cr.move_to(1.0, 4.0);
        // the wire's sag: a quadratic curve through (22, 11), as a cubic
        cr.curve_to(15.0, 8.7, 29.0, 8.7, 43.0, 4.0);
        cr.set_source_rgb(WIRE.0, WIRE.1, WIRE.2);
        let _ = cr.stroke();
        for (i, c) in colors.iter().enumerate() {
            let i = i as f64;
            let (x, y) = (7.0 + i * 10.0, 12.0 - (i - 1.5).abs() * 1.2);
            let _ = cr.save();
            cr.translate(x, y);
            cr.scale(3.2, 4.4);
            cr.arc(0.0, 0.0, 1.0, 0.0, TAU);
            let _ = cr.restore();
            paint(cr, rgb(*c), 1.0);
            cr.rectangle(x - 1.6, y - 2.6, 1.3, 2.2);
            paint(cr, (1.0, 1.0, 1.0), 0.69);
        }
        glib::Propagation::Stop
    });
    area
}

/// The sign on *Pause* / *Play*: two bars, or a triangle.
#[derive(Clone)]
pub struct PlayIcon {
    pub area: gtk::DrawingArea,
    playing: Rc<Cell<bool>>,
}

impl PlayIcon {
    pub fn new() -> PlayIcon {
        let area = gtk::DrawingArea::new();
        area.set_size_request(11, 12);
        area.set_valign(gtk::Align::Center);
        let playing = Rc::new(Cell::new(true));
        let p = playing.clone();
        area.connect_draw(move |_, cr| {
            if p.get() {
                cr.rectangle(1.0, 1.0, 3.0, 10.0);
                cr.rectangle(7.0, 1.0, 3.0, 10.0);
            } else {
                cr.move_to(1.0, 0.5);
                cr.line_to(10.5, 6.0);
                cr.line_to(1.0, 11.5);
                cr.close_path();
            }
            paint(cr, INK, 1.0);
            glib::Propagation::Stop
        });
        PlayIcon { area, playing }
    }

    pub fn set_playing(&self, playing: bool) {
        self.playing.set(playing);
        self.area.queue_draw();
    }
}

/// A square of one colour with a lit top edge and a shaded bottom one. Its frame is the button's CSS border.
#[derive(Clone)]
pub struct Swatch {
    pub area: gtk::DrawingArea,
    rgb: Rc<Cell<Rgb>>,
}

impl Swatch {
    pub fn new(w: i32, h: i32) -> Swatch {
        let area = gtk::DrawingArea::new();
        area.set_size_request(w, h);
        let color = Rc::new(Cell::new(rgb(0x4fc3ff)));
        let c = color.clone();
        area.connect_draw(move |a, cr| {
            let (w, h) = (f64::from(a.allocated_width()), f64::from(a.allocated_height()));
            rounded(cr, 0.0, 0.0, w, h, 3.0);
            cr.clip();
            cr.rectangle(0.0, 0.0, w, h);
            paint(cr, c.get(), 1.0);
            cr.rectangle(0.0, 0.0, w, 2.0);
            paint(cr, (1.0, 1.0, 1.0), 0.4);
            cr.rectangle(0.0, h - 3.0, w, 3.0);
            paint(cr, (0.0, 0.0, 0.0), 0.3);
            glib::Propagation::Stop
        });
        Swatch { area, rgb: color }
    }

    pub fn set(&self, c: Rgb) {
        self.rgb.set(c);
        self.area.queue_draw();
    }

    pub fn set_hex(&self, hex: &str) {
        if let Ok(c) = gtk::gdk::RGBA::parse(hex) {
            self.set((c.red(), c.green(), c.blue()));
        }
    }

    /// The colour shown (tests).
    #[cfg(test)]
    pub fn color(&self) -> Rgb {
        self.rgb.get()
    }
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * FRAC_PI_2);
    cr.close_path();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grids_are_rectangles() {
        for g in [&BAUBLE, &WREATH, &BULB, &TREE, &FLAKE] {
            assert!(
                g.iter()
                    .all(|r| r.len() == 11 && r.bytes().all(|c| c == b'#' || c == b'.'))
            );
        }
        assert!(BAND.iter().all(|r| r.len() == BAND[0].len()));
    }
}
