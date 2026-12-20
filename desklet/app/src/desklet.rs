//! The desklet window: a borderless 800 x 833 GTK3 window that shows the Rust renderer's picture.
//!
//! Window recipe from `docs/superpowers/specs/2026-12-18-window-spike-results.md` (type hint `Desktop`, so Muffin keeps
//! it below everything, out of the taskbar and alt-tab, on every workspace, and it survives Show Desktop).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use engine::Engine;
use gtk::gdk;
use gtk::prelude::*;
use render::{DamageMode, Renderer};

use crate::xshm::Shm;

/// Window size in pixels (the renderer needs a multiple of 160 wide: 5 px cells).
pub const WIN_W: u32 = 800;
pub const WIN_H: u32 = 833;
/// Radius of the rounded window corners.
const CORNER_RADIUS: i32 = 10;
/// The damage sent to the display each frame: one bounding box. Through MIT-SHM, still tree, AC (tools/measure.sh,
/// 60 s, two interleaved runs each, total = app + Xorg + cinnamon extra): one box (~99.5 % of the window) 7.55 /
/// 7.66 %, a box per 64 px band (14 rects, 95 %) 8.23 / 8.39 %, bands of 32 px merged across 64 px gaps (~60 rects,
/// 72 %) 8.57 / 9.13 %, the raw tile runs (~630 rects, 28 %) 14.96 / 15.06 %: Xorg and the compositor pay per
/// rectangle, not per pixel (snow and stars spread the damage over the whole window). Spinning, the same order.
const DAMAGE_MODE: DamageMode = DamageMode::Bounds;
/// Animation frame length.
pub const FRAME_MS: u64 = 50;

/// Dev knob `XMAS_STATS=1`: print the unix time of the first paint, and once a second the frames drawn and paints done
/// so far, to stderr (`tools/measure.sh` reads them).
struct Stats {
    on: bool,
    frames: Cell<u64>,
    paints: Cell<u64>,
}

thread_local!(static STATS: Stats = Stats {
    on: std::env::var_os("XMAS_STATS").is_some_and(|v| v == "1"),
    frames: Cell::new(0),
    paints: Cell::new(0),
});

fn stats_frame() {
    STATS.with(|s| s.frames.set(s.frames.get() + 1));
}

fn stats_paint() {
    STATS.with(|s| {
        s.paints.set(s.paints.get() + 1);
        if s.on && s.paints.get() == 1 {
            eprintln!("xmas-tree: first paint at unix_ms={}", unix_ms_now());
        }
    });
}

fn stats_start() {
    if !STATS.with(|s| s.on) {
        return;
    }
    glib::timeout_add_seconds_local(1, || {
        STATS.with(|s| {
            eprintln!(
                "xmas-tree: stats unix_ms={} frames={} paints={}",
                unix_ms_now(),
                s.frames.get(),
                s.paints.get()
            )
        });
        glib::ControlFlow::Continue
    });
}

/// The animation frame index of a wall-clock time in unix milliseconds.
pub fn frame_index_at(unix_ms: u64) -> i64 {
    (unix_ms / FRAME_MS) as i64
}

fn unix_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// `unix_ms / 50`: every instance of the widget, and every restart, shows the same frame at the same moment.
pub fn frame_index_now() -> i64 {
    frame_index_at(unix_ms_now())
}

/// Milliseconds from `now_ms` to 1 ms past the next 50 ms wall-clock boundary (a boundary instant itself waits for
/// the following one, so a timer that fires early never repeats a frame).
pub fn next_tick_delay_ms(now_ms: u64) -> u64 {
    FRAME_MS - now_ms % FRAME_MS + 1
}

/// How many pixels row `y` of a `h` px tall window loses on each side to a corner of radius `radius`.
pub fn corner_inset(y: i32, h: i32, radius: i32) -> i32 {
    let edge = y.min(h - 1 - y);
    if edge >= radius {
        return 0;
    }
    let dy = f64::from(radius - edge) - 0.5;
    let r = f64::from(radius);
    (r - (r * r - dy * dy).sqrt()).ceil() as i32
}

/// The rounded-rectangle window shape, built from one span per corner row.
fn rounded_region(w: i32, h: i32, radius: i32) -> cairo::Region {
    let region = cairo::Region::create();
    let mut y = 0;
    while y < h {
        let inset = corner_inset(y, h, radius);
        // runs of rows with the same inset become one rectangle
        let mut y2 = y + 1;
        while y2 < h && corner_inset(y2, h, radius) == inset {
            y2 += 1;
        }
        // Region::union_rectangle only fails on allocation failure
        let _ = region.union_rectangle(&cairo::RectangleInt::new(inset, y, w - 2 * inset, y2 - y));
        y = y2;
    }
    region
}

#[derive(Clone)]
pub struct DeskletWindow {
    window: gtk::ApplicationWindow,
    area: gtk::DrawingArea,
    engine: Rc<RefCell<Engine>>,
    renderer: Rc<RefCell<Renderer>>,
    last_fi: Rc<Cell<Option<i64>>>,
    frozen: Rc<Cell<bool>>,
    /// The frame timer is armed (it is not while frozen).
    armed: Rc<Cell<bool>>,
    /// Frames go straight to the X window through MIT-SHM once it is mapped (see `xshm`); GTK's redraw otherwise.
    shm: Rc<RefCell<Option<Shm>>>,
}

impl DeskletWindow {
    /// Build and show the window. `on_double_click` is called for a double click on it (opens the decorator).
    pub fn new(
        app: &gtk::Application,
        engine: Rc<RefCell<Engine>>,
        renderer: Rc<RefCell<Renderer>>,
        on_double_click: Rc<dyn Fn()>,
    ) -> DeskletWindow {
        let window = gtk::ApplicationWindow::new(app);
        window.set_title("Christmas tree");
        window.set_decorated(false);
        window.set_resizable(false);
        window.set_default_size(WIN_W as i32, WIN_H as i32);
        window.set_type_hint(gdk::WindowTypeHint::Desktop);
        window.set_skip_taskbar_hint(true);
        window.set_skip_pager_hint(true);
        window.stick();
        window.set_keep_below(true);
        window.move_(200, 100);
        // NB: no set_app_paintable(): it makes GTK skip the CSS background and the window renders black.
        // Only button events for now: pointer motion masks come with their handlers (Task 17).
        window.add_events(gdk::EventMask::BUTTON_PRESS_MASK | gdk::EventMask::BUTTON_RELEASE_MASK);

        let area = gtk::DrawingArea::new();
        area.set_size_request(WIN_W as i32, WIN_H as i32);
        window.add(&area);

        let desklet = DeskletWindow {
            window,
            area,
            engine,
            renderer,
            last_fi: Rc::new(Cell::new(None)),
            frozen: Rc::new(Cell::new(false)),
            armed: Rc::new(Cell::new(false)),
            shm: Rc::new(RefCell::new(None)),
        };
        desklet.renderer.borrow_mut().set_damage_mode(damage_mode());

        {
            let renderer = desklet.renderer.clone();
            desklet.area.connect_draw(move |_, cr| {
                paint_pixels(&renderer.borrow(), cr);
                stats_paint();
                glib::Propagation::Stop
            });
        }
        desklet.window.connect_button_press_event(move |_, ev| {
            if ev.event_type() == gdk::EventType::DoubleButtonPress && ev.button() == 1 {
                on_double_click();
            }
            glib::Propagation::Proceed
        });
        desklet.window.connect_realize(|w| {
            w.shape_combine_region(Some(&rounded_region(WIN_W as i32, WIN_H as i32, CORNER_RADIUS)));
        });

        {
            let (shm, renderer) = (desklet.shm.clone(), desklet.renderer.clone());
            desklet.window.connect_map_event(move |w, _| {
                attach_shm(w, &shm, &renderer);
                glib::Propagation::Proceed
            });
            // the X window goes away: take the picture back and stop drawing to it (an X error on a dead window would
            // abort GDK)
            let (shm, renderer) = (desklet.shm.clone(), desklet.renderer.clone());
            desklet.window.connect_unrealize(move |_| detach_shm(&shm, &renderer));
            // the image is in device pixels: only at scale factor 1 (GTK's path scales)
            let (shm, renderer) = (desklet.shm.clone(), desklet.renderer.clone());
            desklet.window.connect_scale_factor_notify(move |w| {
                detach_shm(&shm, &renderer);
                if w.is_mapped() {
                    attach_shm(w, &shm, &renderer);
                }
                w.queue_draw();
            });
        }

        // the first frame is drawn before the window is shown, so it never appears black
        desklet.tick(frame_index_now());
        desklet.window.show_all();
        desklet.schedule();
        stats_start();
        desklet
    }

    /// Draw frame `fi` and ask GTK to repaint what changed. Does nothing while frozen or when `fi` was drawn already.
    pub fn tick(&self, fi: i64) {
        if self.frozen.get() || self.last_fi.get() == Some(fi) {
            return;
        }
        self.last_fi.set(Some(fi));
        stats_frame();
        let damage = self
            .renderer
            .borrow_mut()
            .draw(&mut self.engine.borrow_mut(), fi, None, &[]);
        let shown = match self.shm.borrow_mut().as_mut() {
            Some(shm) => shm.put(&damage.rects),
            None => {
                for r in &damage.rects {
                    self.area.queue_draw_area(r.x, r.y, r.w, r.h);
                }
                true
            }
        };
        if !shown {
            // the X server refused the image: fall back to GTK's path for good
            detach_shm(&self.shm, &self.renderer);
            self.area.queue_draw();
        }
    }

    /// While frozen the animation stops (the last picture stays on screen) and the frame timer is not armed, so the
    /// widget does not wake up at all.
    #[allow(dead_code)] // used by the menu (Task 17+)
    pub fn set_frozen(&self, frozen: bool) {
        self.frozen.set(frozen);
        if !frozen && !self.armed.get() {
            self.schedule();
        }
    }

    /// One-shot timer for the next 50 ms wall-clock boundary; re-armed by every tick, so it never drifts against the
    /// clock the way a fixed 50 ms repeating timer does. Not re-armed while frozen.
    fn schedule(&self) {
        let delay = next_tick_delay_ms(unix_ms_now());
        let me = self.clone();
        self.armed.set(true);
        glib::timeout_add_local_once(Duration::from_millis(delay), move || {
            me.armed.set(false);
            if me.frozen.get() {
                return;
            }
            me.tick(frame_index_now());
            me.schedule();
        });
    }
}

/// Paint the renderer's picture (premultiplied ARGB32, stride = width: Cairo's native `ARGB32` layout) onto `cr`
/// without copying it. Cairo only touches the clip GTK set up for the exposed region. Every pixel is opaque, so the
/// surface is declared `RGB24` (same layout, alpha byte ignored): the opaque window then takes no alpha path.
/// How the frames' damage is cut into rectangles for the display. `XMAS_DAMAGE=tiles|bounds|bands:H:G` overrides it
/// (for measurements; see [`DamageMode`]).
fn damage_mode() -> DamageMode {
    let default = DAMAGE_MODE;
    let Ok(v) = std::env::var("XMAS_DAMAGE") else {
        return default;
    };
    match v.as_str() {
        "tiles" => DamageMode::Tiles,
        "bounds" => DamageMode::Bounds,
        _ => v
            .strip_prefix("bands:")
            .and_then(|hg| hg.split_once(':'))
            .and_then(|(h, g)| {
                let gap = if g == "max" { Some(i32::MAX) } else { g.parse().ok() };
                Some(DamageMode::Bands {
                    height: h.parse().ok()?,
                    gap: gap?,
                })
            })
            .unwrap_or(default),
    }
}

/// Draw the frames into a shared-memory image shown with MIT-SHM, if the window's display can take one (see
/// [`Shm::new`]); otherwise frames keep going through GTK's redraw. `XMAS_NO_SHM=1` keeps GTK's path.
fn attach_shm(w: &impl IsA<gtk::Widget>, shm: &RefCell<Option<Shm>>, renderer: &RefCell<Renderer>) {
    if shm.borrow().is_some() || std::env::var_os("XMAS_NO_SHM").is_some() {
        return;
    }
    if let Some(made) = w.window().and_then(|gw| Shm::new(&gw, WIN_W as usize, WIN_H as usize)) {
        // SAFETY: the segment holds WIN_W x WIN_H u32s and lives in `shm` until `detach_shm` takes the buffer back
        // first; only the renderer writes to it, and the X server reads it only inside `Shm::put` (which waits for
        // it), between draws.
        unsafe { renderer.borrow_mut().lend_output(made.pixels()) };
        *shm.borrow_mut() = Some(made);
    }
}

/// Take the picture back into the renderer's own buffer and drop the shared-memory image (if any).
fn detach_shm(shm: &RefCell<Option<Shm>>, renderer: &RefCell<Renderer>) {
    if shm.borrow().is_some() {
        renderer.borrow_mut().reclaim_output();
        shm.borrow_mut().take();
    }
}

fn paint_pixels(renderer: &Renderer, cr: &cairo::Context) {
    let (w, h) = (renderer.width() as i32, renderer.height() as i32);
    let pixels = renderer.pixels();
    assert_eq!(pixels.len(), (w * h) as usize);
    let stride = cairo::Format::Rgb24.stride_for_width(w as u32).unwrap_or(w * 4);
    assert_eq!(stride, w * 4);
    // SAFETY: the pointer addresses `h * stride` readable bytes (asserted above) that live in the renderer, which the
    // caller keeps borrowed for the whole call. The surface (and the source pattern that holds it) is dropped before
    // returning: `save`/`restore` resets the context's source, so Cairo keeps no reference to the buffer afterwards.
    // The surface is only ever read from (painted with operator Source), never written through.
    let surface = unsafe {
        cairo::ImageSurface::create_for_data_unsafe(pixels.as_ptr() as *mut u8, cairo::Format::Rgb24, w, h, stride)
    };
    let Ok(surface) = surface else { return };
    let _ = cr.save();
    let _ = cr.set_source_surface(&surface, 0.0, 0.0);
    cr.set_operator(cairo::Operator::Source);
    let _ = cr.paint();
    let _ = cr.restore();
    surface.flush();
    drop(surface);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn frame_index_is_wall_clock() {
        let a = frame_index_now();
        std::thread::sleep(Duration::from_millis(120));
        let b = frame_index_now();
        assert!((2..=3).contains(&(b - a)), "a={a} b={b}");
        assert_eq!(frame_index_at(1_700_000_000_000), 34_000_000_000);
    }

    #[test]
    fn next_tick_delay_hits_boundary() {
        assert_eq!(next_tick_delay_ms(1000), 51);
        assert_eq!(next_tick_delay_ms(1049), 2);
        assert_eq!(next_tick_delay_ms(1050), 51);
    }

    #[test]
    fn corner_inset_rounds_the_corners() {
        // radius 10 on an 833 px tall window: the top and bottom rows lose most, the middle rows nothing.
        assert!(corner_inset(0, 833, 10) >= 6);
        assert!(corner_inset(832, 833, 10) >= 6);
        assert_eq!(corner_inset(10, 833, 10), 0);
        assert_eq!(corner_inset(400, 833, 10), 0);
        // monotone: the inset never grows towards the middle
        for y in 0..10 {
            assert!(corner_inset(y, 833, 10) >= corner_inset(y + 1, 833, 10));
        }
    }
}
