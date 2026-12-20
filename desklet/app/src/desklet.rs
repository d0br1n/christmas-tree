//! The desklet window: a borderless 800 x 833 GTK3 window that shows the Rust renderer's picture.
//!
//! Window recipe from `docs/superpowers/specs/2026-12-18-window-spike-results.md` and its Task 16b addendum (type hint
//! `Dock` + keep-below, so Muffin keeps it below every normal window but above `nemo-desktop`, out of the taskbar and
//! alt-tab, on every workspace, and it survives Show Desktop).

use std::cell::{Cell, RefCell};
use std::f64::consts::{PI, TAU};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use engine::{Engine, StatePatch};
use gtk::gdk;
use gtk::prelude::*;
use render::{DamageMode, Renderer};

use crate::persist::{self, Rect, Saver};
use crate::xshm::Shm;

/// Window size in pixels (the renderer needs a multiple of 160 wide: 5 px cells).
pub const WIN_W: u32 = 800;
pub const WIN_H: u32 = 833;
/// Radius of the rounded window corners.
const CORNER_RADIUS: i32 = 10;

/// The window's type hint. `Dock` with `keep_below` puts the window in Muffin's bottom layer, above the `Desktop` layer
/// that `nemo-desktop` (the desktop-icons window) lives in. With the `Desktop` type both windows share a layer and
/// Muffin raises `nemo-desktop` above the desklet whenever the empty desktop is clicked, hiding the tree.
/// No struts are set, so the dock reserves no screen space.
const TYPE_HINT: gdk::WindowTypeHint = gdk::WindowTypeHint::Dock;

/// The damage sent to the display each frame: one bounding box. Through MIT-SHM, still tree, AC (tools/measure.sh,
/// 60 s, two interleaved runs each, total = app + Xorg + cinnamon extra): one box (~99.5 % of the window) 7.55 /
/// 7.66 %, a box per 64 px band (14 rects, 95 %) 8.23 / 8.39 %, bands of 32 px merged across 64 px gaps (~60 rects,
/// 72 %) 8.57 / 9.13 %, the raw tile runs (~630 rects, 28 %) 14.96 / 15.06 %: Xorg and the compositor pay per
/// rectangle, not per pixel (snow and stars spread the damage over the whole window). Spinning, the same order.
const DAMAGE_MODE: DamageMode = DamageMode::Bounds;
/// Animation frame length.
pub const FRAME_MS: u64 = 50;
/// A drag turns the tree by this many half-turns per window width (`page.html:412`: `dx / w * Math.PI * 2.2`).
const DRAG_TURNS_PI: f64 = 2.2;
/// A press moves less than this many px (in x) and it is still a click, not a drag (`page.html:407`).
const DRAG_DEAD_ZONE: f64 = 3.0;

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

/// When `main` started (set by `mark_launch`), for the `XMAS_TREE_TRACE=1` startup line.
static LAUNCH: OnceLock<Instant> = OnceLock::new();

/// Remember "now" as the launch time. Call first thing in `main`.
pub fn mark_launch() {
    LAUNCH.get_or_init(Instant::now);
}

/// Dev knob `XMAS_TREE_TRACE=1`: print one line to stderr when the first frame is on screen, with the milliseconds since
/// `main` started (the budget is login to first frame <= 1 s; the process side of it is this).
fn trace_first_paint() {
    if std::env::var_os("XMAS_TREE_TRACE").is_some_and(|v| v == "1")
        && let Some(t0) = LAUNCH.get()
    {
        eprintln!(
            "xmas-tree: trace: first draw {:.1} ms after launch",
            t0.elapsed().as_secs_f64() * 1000.0
        );
    }
}

fn stats_paint() {
    STATS.with(|s| {
        s.paints.set(s.paints.get() + 1);
        if s.paints.get() == 1 {
            trace_first_paint();
        }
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

pub fn unix_ms_now() -> u64 {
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

/// Dev knob `XMAS_FPS_DIV=N` (N in 1..=8, default 1): draw only every Nth frame, so the widget wakes up `20 / N` times a
/// second. Returns the divisor and, for an invalid value (which gives 1), the warning to print.
pub fn parse_fps_div(var: Option<&str>) -> (u64, Option<String>) {
    match var {
        None => (1, None),
        Some(v) => match v.parse::<u64>() {
            Ok(n) if (1..=8).contains(&n) => (n, None),
            _ => (
                1,
                Some(format!("XMAS_FPS_DIV={v:?} is not a whole number from 1 to 8; using 1")),
            ),
        },
    }
}

/// The divisor from the environment, read (and a bad value reported) once.
fn fps_div() -> u64 {
    static DIV: OnceLock<u64> = OnceLock::new();
    *DIV.get_or_init(|| {
        let var = std::env::var("XMAS_FPS_DIV").ok();
        let (n, warning) = parse_fps_div(var.as_deref());
        if let Some(w) = warning {
            eprintln!("xmas-tree: {w}");
        }
        n
    })
}

/// [`next_tick_delay_ms`] for a widget that draws every `n`th frame: to 1 ms past the next multiple of `n` x 50 ms.
pub fn next_tick_delay_div_ms(now_ms: u64, n: u64) -> u64 {
    let period = FRAME_MS * n;
    period - now_ms % period + 1
}

/// Frame `fi` rounded down to a multiple of `n` (the timer lands on one; a wake-up that is late by whole frames still
/// shows a frame of the every-`n`th grid).
pub fn snap_frame(fi: i64, n: u64) -> i64 {
    fi - fi.rem_euclid(n as i64)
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

/// What the desklet asks of the app.
pub struct Hooks {
    /// Double click, or *Decorate…*: open (or raise) the decorator.
    pub decorate: Rc<dyn Fn()>,
    /// *Quit*.
    pub quit: Rc<dyn Fn()>,
}

/// A button-1 press, and what dragging it does.
#[derive(Clone, Copy)]
enum Drag {
    /// Turns the tree.
    Rotate {
        /// Pointer x at the press, window coordinates.
        x0: f64,
        /// The tree's yaw at the press (including what spinning had added).
        yaw0: f64,
        /// The pointer went past the dead zone: the drag rotates the tree.
        moved: bool,
    },
    /// Moves the window (*Move* was chosen). Muffin does not move a desklet window on request
    /// (`begin_move_drag` is ignored), so the window follows the pointer by `move_`, in root coordinates.
    Move { root0: (f64, f64), win0: (i32, i32) },
}

#[derive(Clone)]
pub struct DeskletWindow {
    window: gtk::ApplicationWindow,
    area: gtk::DrawingArea,
    engine: Rc<RefCell<Engine>>,
    renderer: Rc<RefCell<Renderer>>,
    last_fi: Rc<Cell<Option<i64>>>,
    /// The decorator is open: nothing is drawn at all.
    frozen: Rc<Cell<bool>>,
    /// *Pause* is on: the tree does not animate (no frame timer, no wake-ups) but stays at this frame, and is drawn
    /// again at it whenever something changes (a drag, the menu's *Spin slowly*, the decorator closing).
    held: Rc<Cell<Option<i64>>>,
    /// The frame timer is armed (it is not while frozen or held).
    armed: Rc<Cell<bool>>,
    /// Frames go straight to the X window through MIT-SHM once it is mapped (see `xshm`); GTK's redraw otherwise.
    shm: Rc<RefCell<Option<Shm>>>,
    saver: Rc<Saver>,
    hooks: Rc<Hooks>,
    drag: Rc<Cell<Option<Drag>>>,
    /// *Move* was chosen: the next button-1 press moves the window instead of turning the tree.
    move_next: Rc<Cell<bool>>,
    /// The user has moved the window: from now on its position is saved (not the one reported while mapping it).
    user_moved: Rc<Cell<bool>>,
    /// (type, button, time) of the last press handled: see `on_press`.
    last_press: Rc<Cell<Option<(gdk::EventType, u32, u32)>>>,
    /// The context menu, kept alive while it is shown.
    menu: Rc<RefCell<Option<gtk::Menu>>>,
}

impl DeskletWindow {
    /// Build and show the window at the saved position (kept on a monitor), or on the right of the primary monitor.
    pub fn new(
        app: &gtk::Application,
        engine: Rc<RefCell<Engine>>,
        renderer: Rc<RefCell<Renderer>>,
        saver: Rc<Saver>,
        hooks: Hooks,
    ) -> DeskletWindow {
        let desklet = DeskletWindow::build(app, engine, renderer, saver, hooks);
        desklet.window.show_all();
        desklet.schedule();
        stats_start();
        desklet
    }

    /// The window, with its first frame drawn, not shown yet (tests use it as is).
    pub(crate) fn build(
        app: &gtk::Application,
        engine: Rc<RefCell<Engine>>,
        renderer: Rc<RefCell<Renderer>>,
        saver: Rc<Saver>,
        hooks: Hooks,
    ) -> DeskletWindow {
        let window = gtk::ApplicationWindow::new(app);
        window.set_title("Christmas tree");
        window.set_decorated(false);
        window.set_resizable(false);
        window.set_default_size(WIN_W as i32, WIN_H as i32);
        window.set_type_hint(TYPE_HINT);
        window.set_skip_taskbar_hint(true);
        window.set_skip_pager_hint(true);
        window.stick();
        window.set_keep_below(true);
        let (x, y) = start_position(saver.position());
        window.move_(x, y);
        // NB: no set_app_paintable(): it makes GTK skip the CSS background and the window renders black.
        // Motion only while button 1 is down (a drag): hovering sends no events.
        window.add_events(
            gdk::EventMask::BUTTON_PRESS_MASK
                | gdk::EventMask::BUTTON_RELEASE_MASK
                | gdk::EventMask::BUTTON1_MOTION_MASK,
        );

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
            held: Rc::new(Cell::new(None)),
            armed: Rc::new(Cell::new(false)),
            shm: Rc::new(RefCell::new(None)),
            saver,
            hooks: Rc::new(hooks),
            drag: Rc::new(Cell::new(None)),
            move_next: Rc::new(Cell::new(false)),
            user_moved: Rc::new(Cell::new(false)),
            last_press: Rc::new(Cell::new(None)),
            menu: Rc::new(RefCell::new(None)),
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
        {
            let d = desklet.clone();
            desklet.window.connect_button_press_event(move |_, ev| {
                d.on_press(ev);
                glib::Propagation::Proceed
            });
            let d = desklet.clone();
            desklet.window.connect_motion_notify_event(move |_, ev| {
                d.on_motion(ev);
                glib::Propagation::Proceed
            });
            let d = desklet.clone();
            desklet.window.connect_button_release_event(move |_, ev| {
                if ev.button() == 1 {
                    d.on_release();
                }
                glib::Propagation::Proceed
            });
            let d = desklet.clone();
            desklet.window.connect_configure_event(move |_, ev| {
                if d.user_moved.get() {
                    let (x, y) = ev.position();
                    d.saver.set_position(x, y);
                }
                false
            });
        }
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
        desklet
    }

    /// Draw frame `fi` and ask GTK to repaint what changed. Does nothing while frozen or when `fi` was drawn already.
    pub fn tick(&self, fi: i64) {
        if self.frozen.get() || self.last_fi.get() == Some(fi) {
            return;
        }
        self.draw_frame(fi);
    }

    /// Draw frame `fi` (even if it is the one on screen: the engine may have changed) and show what changed.
    fn draw_frame(&self, fi: i64) {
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

    /// The frame on screen (the clock's, before the first one is drawn).
    pub(crate) fn shown_fi(&self) -> i64 {
        self.last_fi.get().unwrap_or_else(frame_index_now)
    }

    fn on_press(&self, ev: &gdk::EventButton) {
        // Under injected (XTEST) input on this machine GTK delivers every press twice, with the same time stamp (a bare
        // GTK3 window does too). A second menu popup would leave a pointer grab behind, so a repeat is ignored. Two real
        // presses never share a time stamp.
        let key = (ev.event_type(), ev.button(), ev.time());
        if self.last_press.replace(Some(key)) == Some(key) {
            return;
        }
        match (ev.event_type(), ev.button()) {
            (gdk::EventType::ButtonPress, 1) if self.move_next.replace(false) => {
                self.user_moved.set(true);
                self.drag.set(Some(Drag::Move {
                    root0: ev.root(),
                    win0: self.window.position(),
                }));
            }
            (gdk::EventType::ButtonPress, 1) => {
                // Not stopped here: a double click must not turn the spin off, only a real drag does.
                let e = self.engine.borrow();
                let yaw0 = if e.state().spin {
                    e.yaw_at(self.shown_fi())
                } else {
                    e.state().yaw
                };
                self.drag.set(Some(Drag::Rotate {
                    x0: ev.position().0,
                    yaw0,
                    moved: false,
                }));
            }
            (gdk::EventType::DoubleButtonPress, 1) => (self.hooks.decorate)(),
            (gdk::EventType::ButtonPress, 3) => self.popup_menu(ev),
            _ => {}
        }
    }

    /// `yaw = yaw0 + dx / widget_width * 2.2 pi` (the next 50 ms tick draws it).
    fn on_motion(&self, ev: &gdk::EventMotion) {
        let Some(drag) = self.drag.get() else { return };
        if !ev.state().contains(gdk::ModifierType::BUTTON1_MASK) {
            self.drag.set(None); // the release was lost
            self.end_move_mode();
            return;
        }
        let (x0, yaw0, mut moved) = match drag {
            Drag::Rotate { x0, yaw0, moved } => (x0, yaw0, moved),
            Drag::Move { root0, win0 } => {
                let (rx, ry) = ev.root();
                self.window.move_(
                    win0.0 + (rx - root0.0).round() as i32,
                    win0.1 + (ry - root0.1).round() as i32,
                );
                return;
            }
        };
        let dx = ev.position().0 - x0;
        if !moved {
            if dx.abs() <= DRAG_DEAD_ZONE {
                return;
            }
            moved = true;
            self.drag.set(Some(Drag::Rotate { x0, yaw0, moved }));
            self.stop_spin();
        }
        self.rotate_to(yaw0 + dx / f64::from(WIN_W) * PI * DRAG_TURNS_PI);
    }

    /// Turn the tree to `yaw`, save it, and show it (at once when the tree is held; the next tick draws it otherwise).
    pub(crate) fn rotate_to(&self, yaw: f64) {
        self.engine.borrow_mut().set(StatePatch {
            yaw: Some(yaw.rem_euclid(TAU)),
            ..StatePatch::default()
        });
        self.saver.touch();
        self.redraw_held();
    }

    fn on_release(&self) {
        match self.drag.take() {
            Some(Drag::Rotate { moved: true, .. }) => {
                // dragging rebuilt the point cloud; the still tree does not need it
                self.engine.borrow_mut().trim_memory();
            }
            Some(Drag::Move { .. }) => self.end_move_mode(),
            _ => {}
        }
    }

    /// *Move* ends with the drag it was for: the pointer is an arrow again.
    fn end_move_mode(&self) {
        if let Some(w) = self.window.window() {
            w.set_cursor(None);
        }
    }

    /// `stopSpin`: freeze the tree where it is (`yaw = yawAt(fi) mod 2 pi`, `spin = false`). Nothing when not spinning.
    fn stop_spin(&self) {
        let fi = self.shown_fi();
        let mut e = self.engine.borrow_mut();
        if e.state().spin {
            let yaw = e.yaw_at(fi).rem_euclid(TAU);
            e.set(StatePatch {
                yaw: Some(yaw),
                spin: Some(false),
                ..StatePatch::default()
            });
        }
    }

    /// *Spin slowly*.
    fn set_spin(&self, on: bool) {
        if on {
            self.engine.borrow_mut().set(StatePatch {
                spin: Some(true),
                ..StatePatch::default()
            });
            self.saver.touch();
            self.redraw_held();
        } else {
            self.stop_spin();
            self.saver.touch();
            self.redraw_held();
            self.engine.borrow_mut().trim_memory();
        }
    }

    fn popup_menu(&self, ev: &gdk::EventButton) {
        let menu = gtk::Menu::new();
        let decorate = gtk::MenuItem::with_label("Decorate\u{2026}");
        let hooks = self.hooks.clone();
        decorate.connect_activate(move |_| (hooks.decorate)());
        let spin = gtk::CheckMenuItem::with_label("Spin slowly");
        spin.set_active(self.engine.borrow().state().spin); // before `toggled` is connected
        let me = self.clone();
        spin.connect_toggled(move |i| me.set_spin(i.is_active()));
        let mv = gtk::MenuItem::with_label("Move");
        let me = self.clone();
        mv.connect_activate(move |_| {
            me.move_next.set(true);
            // the pointer says the next drag moves the window
            if let Some(w) = me.window.window() {
                w.set_cursor(gdk::Cursor::for_display(&w.display(), gdk::CursorType::Fleur).as_ref());
            }
        });
        let quit = gtk::MenuItem::with_label("Quit");
        let hooks = self.hooks.clone();
        quit.connect_activate(move |_| (hooks.quit)());
        menu.append(&decorate);
        menu.append(&spin);
        menu.append(&mv);
        menu.append(&gtk::SeparatorMenuItem::new());
        menu.append(&quit);
        menu.show_all();
        menu.popup_at_pointer(Some(ev));
        *self.menu.borrow_mut() = Some(menu);
    }

    /// While frozen (the decorator is open) nothing is drawn: the last picture stays on screen and the frame timer is
    /// not armed, so the widget does not wake up at all. Unfreezing resumes what it was doing: animating, or holding.
    pub fn set_frozen(&self, frozen: bool) {
        self.frozen.set(frozen);
        if !frozen && self.held.get().is_none() && !self.armed.get() {
            self.schedule();
        }
    }

    /// *Pause*: stop animating (the frame timer ends, so the widget does not wake up) and show frame `fi`, which is
    /// drawn now even if it is on screen already (the settings may have changed). From here on [`redraw_held`] draws
    /// it again whenever something changes. Also unfreezes.
    ///
    /// [`redraw_held`]: DeskletWindow::redraw_held
    pub fn hold(&self, fi: i64) {
        self.held.set(Some(fi));
        self.frozen.set(false);
        self.draw_frame(fi);
    }

    /// Animate again (after *Pause*): unfreezes and restarts the frame timer.
    pub fn play(&self) {
        self.held.set(None);
        self.set_frozen(false);
    }

    /// The renderer's picture (tests).
    #[cfg(test)]
    pub fn pixels(&self) -> Vec<u32> {
        self.renderer.borrow().pixels().to_vec()
    }

    /// *Pause* is on (tests).
    #[cfg(test)]
    pub fn is_held(&self) -> bool {
        self.held.get().is_some()
    }

    /// While held: draw the held frame again, for a change that is not an animation tick. Nothing otherwise.
    fn redraw_held(&self) {
        if self.frozen.get() {
            return;
        }
        if let Some(fi) = self.held.get() {
            self.draw_frame(fi);
        }
    }

    /// One-shot timer for the next 50 ms wall-clock boundary (`XMAS_FPS_DIV=N`: the next multiple of N x 50 ms); re-armed by every tick, so it never drifts against the
    /// clock the way a fixed 50 ms repeating timer does. Not re-armed while frozen or held.
    fn schedule(&self) {
        let div = fps_div();
        let delay = next_tick_delay_div_ms(unix_ms_now(), div);
        let me = self.clone();
        self.armed.set(true);
        glib::timeout_add_local_once(Duration::from_millis(delay), move || {
            me.armed.set(false);
            if me.frozen.get() || me.held.get().is_some() {
                return;
            }
            me.tick(snap_frame(frame_index_now(), div));
            me.schedule();
        });
    }
}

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

/// Where the window goes at start: the saved position pulled back fully onto a monitor, else the right side of the
/// primary monitor, vertically centred.
fn start_position(saved: Option<(i32, i32)>) -> (i32, i32) {
    let monitors = monitors();
    let primary = primary_monitor().or_else(|| monitors.first().copied());
    let (w, h) = (WIN_W as i32, WIN_H as i32);
    match (saved, primary) {
        (Some((x, y)), _) => persist::clamp_to_monitors(x, y, w, h, &monitors),
        (None, Some(p)) => persist::default_position(w, h, &p),
        (None, None) => (0, 0),
    }
}

fn rect_of(m: &gdk::Monitor) -> Rect {
    let g = m.geometry();
    Rect::new(g.x(), g.y(), g.width(), g.height())
}

fn monitors() -> Vec<Rect> {
    let Some(display) = gdk::Display::default() else {
        return Vec::new();
    };
    (0..display.n_monitors())
        .filter_map(|i| display.monitor(i))
        .map(|m| rect_of(&m))
        .collect()
}

fn primary_monitor() -> Option<Rect> {
    gdk::Display::default()?.primary_monitor().map(|m| rect_of(&m))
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

/// Paint the renderer's picture (premultiplied ARGB32, stride = width: Cairo's native `ARGB32` layout) onto `cr`
/// without copying it. Cairo only touches the clip GTK set up for the exposed region. Every pixel is opaque, so the
/// surface is declared `RGB24` (same layout, alpha byte ignored): the opaque window then takes no alpha path.
pub fn paint_pixels(renderer: &Renderer, cr: &cairo::Context) {
    let (w, h) = (renderer.width() as i32, renderer.height() as i32);
    let pixels = renderer.pixels();
    assert_eq!(pixels.len(), (w * h) as usize);
    let stride = cairo::Format::Rgb24.stride_for_width(w as u32).unwrap_or(w * 4);
    assert_eq!(stride, w * 4);
    // SAFETY: the pointer addresses `h * stride` readable bytes (asserted above) that live in the renderer, which the
    // caller keeps borrowed for the whole call. The surface (and the source pattern that holds it) is dropped before
    // returning: `save`/`restore` resets the context's source, so Cairo keeps no reference to the buffer afterwards.
    // The surface is only ever read from (painted with operator Source), never written through.
    // Never cache the ImageSurface: Cairo would keep reading a buffer that changes underneath it. If one is ever kept
    // across frames, call `mark_dirty` on it before each paint.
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
    fn window_type_is_dock_not_desktop() {
        // `Desktop` shares Muffin's layer with nemo-desktop, which then covers the tree after a click on the desktop.
        assert_eq!(TYPE_HINT, gdk::WindowTypeHint::Dock);
    }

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
    fn next_tick_delay_div_hits_the_next_multiple() {
        // N = 1 is the plain 50 ms boundary
        for now in [1000, 1001, 1049, 1050, 1234] {
            assert_eq!(next_tick_delay_div_ms(now, 1), next_tick_delay_ms(now));
        }
        // N = 2: boundaries every 100 ms
        assert_eq!(next_tick_delay_div_ms(1000, 2), 101);
        assert_eq!(next_tick_delay_div_ms(1050, 2), 51);
        assert_eq!(next_tick_delay_div_ms(1099, 2), 2);
        assert_eq!(next_tick_delay_div_ms(1100, 2), 101);
        // N = 4: boundaries every 200 ms
        assert_eq!(next_tick_delay_div_ms(1000, 4), 201);
        assert_eq!(next_tick_delay_div_ms(1000 + 123, 4), 78);
        assert_eq!(next_tick_delay_div_ms(1199, 4), 2);
        assert_eq!(next_tick_delay_div_ms(1200, 4), 201);
        // the timer, re-armed at each landing, wakes exactly every N frames and always on a frame with fi % N == 0
        for n in 1..=8u64 {
            let mut now = 1_700_000_000_017u64;
            let mut last = None;
            for _ in 0..40 {
                now += next_tick_delay_div_ms(now, n);
                let fi = snap_frame(frame_index_at(now), n);
                assert_eq!(fi % n as i64, 0, "n={n}");
                assert_eq!(fi, frame_index_at(now), "on time, nothing to snap: n={n}");
                if let Some(l) = last {
                    assert_eq!(fi - l, n as i64, "n={n}");
                }
                last = Some(fi);
            }
        }
    }

    #[test]
    fn snap_frame_rounds_a_late_wakeup_down_to_a_multiple() {
        assert_eq!(snap_frame(41, 1), 41);
        assert_eq!(snap_frame(41, 2), 40);
        assert_eq!(snap_frame(42, 2), 42);
        assert_eq!(snap_frame(43, 4), 40);
        assert_eq!(snap_frame(44, 4), 44);
    }

    #[test]
    fn fps_div_parses_1_to_8_and_falls_back_to_1() {
        assert_eq!(parse_fps_div(None), (1, None));
        assert_eq!(parse_fps_div(Some("1")).0, 1);
        assert_eq!(parse_fps_div(Some("2")), (2, None));
        assert_eq!(parse_fps_div(Some("8")), (8, None));
        for bad in ["0", "9", "-1", "", "x", "2.5", " 2", "100"] {
            let (n, warn) = parse_fps_div(Some(bad));
            assert_eq!(n, 1, "{bad:?}");
            assert!(warn.is_some_and(|w| w.contains("XMAS_FPS_DIV")), "{bad:?}");
        }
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
