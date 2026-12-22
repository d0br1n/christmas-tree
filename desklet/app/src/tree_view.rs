//! The decorator's interactive tree (`xl/page.html:238-470`): a second [`Renderer`] on the shared engine with the
//! editor overlays, and everything the pointer does on it.
//!
//! - **Palette:** a chip pressed and released hangs its ornament somewhere on the front (`placeSomewhere`); dragged, it
//!   carries a ghost of the ornament, and over the tree the snap outline shows where it would hang (`snapPreview`).
//! - **Ornaments:** hovering highlights one; a click selects it (the panel's gift tag: its colours, Remove, Done;
//!   Delete removes it, Esc lets go); dragging lifts it off and carries it like a palette ornament.
//! - **Brushes:** with a tinsel or light-string brush the brush cursor (`Ui.brush`) follows the pointer; pressing paints
//!   a strand while the tree turns under it at *Turn speed*.
//! - **Sky:** dragging turns the tree (`yaw0 + dx / width * 2.2 pi`) and turns *Spin slowly* off (`stopSpin`); a click
//!   lets go of the selection.
//!
//! Ornament drags (from a chip or off the tree) are GTK drag-and-drop inside the window: GTK moves the ghost (the drag
//! icon) with the pointer anywhere, and a drop outside the tree loses a lifted ornament, as the page's does. The logic
//! is in plain methods taking widget pixels ([`TreeView::press`], [`TreeView::dnd_drop`], ...); the signal handlers
//! only translate. The 20 fps decorator tick ([`TreeView::tick`]) turns the tree while painting and draws; any change
//! marks the view dirty, so a paused view still redraws on interaction (the page's `needDraw`).

use std::cell::{Cell, RefCell};
use std::f64::consts::{PI, TAU};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use engine::consts::COLS;
use engine::{
    BrushProfile, Engine, OrnType, Ornament, OrnamentPatch, OrnamentSpec, Sprite, StatePatch, StrandKind, Ui,
};
use gtk::gdk;
use gtk::prelude::*;
use render::{Atlas, DamageMode, Renderer};

use crate::desklet::{WIN_H, WIN_W, frame_index_now, paint_pixels};
use crate::panel::{Brush, PanelHandles};
use crate::persist::Saver;

/// Device pixels per cell: 5 × 25/3 (the 1920 × 2000 canvas shown 800 px wide).
const CELL_W: f64 = WIN_W as f64 / COLS as f64;
const CELL_H: f64 = 25.0 / 3.0;
/// `page.html:410`: a press on the sky turns the tree once it has moved more than 3 px.
const SPIN_DEAD_ZONE: f64 = 3.0;
/// `page.html:416`: a press on an ornament lifts it once it has moved more than 4 px.
const LIFT_DISTANCE: f64 = 4.0;
/// `page.html:412`: a drag across the whole tree turns it 2.2 pi.
const DRAG_TURNS_PI: f64 = 2.2;
/// `page.html:197`: the time step of the painting turn is capped (a late tick does not jump).
const MAX_DT: f64 = 0.12;
/// `page.html:426`: the snap outline's style.
const SNAP_COLOR: u32 = 0xf3c94f;
const SNAP_ALPHA: f64 = 0.9;
const SNAP_WIDTH: f64 = 2.0;
const SNAP_DASH: [f64; 2] = [5.0, 4.0];
/// The band a painted tinsel strand covers at *Tinsel width* 1-5, in rows from the top of the pointer's cell: `(top,
/// height)`. Measured on painted strands (the ink in three of four columns is no taller; `tinsel_outline_fits_the_strand`
/// checks it): `brush_profile`'s cells are taller, because a strand leaves many of their fringe glyphs out.
const TINSEL_BAND: [(f64, f64); 5] = [(0.55, 1.55), (-0.1, 2.9), (-0.55, 3.75), (-0.95, 4.55), (-1.4, 5.4)];
/// How wide the outline is, in columns, centred on the pointer's cell. A strand is as long as it is painted; this is a
/// short piece of it, as wide as a small ornament.
const TINSEL_NIB: f64 = 5.0;
/// A light string's ring reaches this far beyond its cells (a radius-1 bauble's ring is 2.3 x 1.2 cells).
const CURSOR_RING_MARGIN: f64 = 0.7;
/// The cursor outline is redrawn at once when the pointer reaches a new cell, at most this often (about 60 Hz).
const CURSOR_MIN_GAP: Duration = Duration::from_millis(16);
/// The drag-and-drop target of an ornament (in this app only; the data stays in the tree view).
const DND_TARGET: &str = "application/x-xmas-tree-ornament";

/// `cellAt`: widget pixels to fractional cells, `col = x / 5`, `row = y / (25/3)`.
pub fn cell_at(x: f64, y: f64) -> (f64, f64) {
    (x / CELL_W, y / CELL_H)
}

/// The point is on the tree's picture (`page.html:400`: `inside`).
fn inside(x: f64, y: f64) -> bool {
    (0.0..=f64::from(WIN_W)).contains(&x) && (0.0..=f64::from(WIN_H)).contains(&y)
}

/// `nameOf(o)`: the colour for a bauble, then the ornament's name.
pub fn name_of(o: &Ornament) -> String {
    let name = match o.kind {
        OrnType::Bauble => "bauble",
        OrnType::Bell => "bell",
        OrnType::Star => "star",
        OrnType::Flake => "snowflake",
        OrnType::Ginger => "gingerbread",
        OrnType::Cane => "candy cane",
        OrnType::Heart => "heart",
        OrnType::Drum => "drum",
        OrnType::Pine => "pinecone",
    };
    if o.kind == OrnType::Bauble {
        format!("{} {name}", o.color)
    } else {
        name.to_string()
    }
}

/// The name on the selected ornament's tag: [`name_of`] with a capital.
fn tag_name(o: &Ornament) -> String {
    let mut name = name_of(o);
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    name
}

/// The spec that hangs another one like `o` (`page.html:391`).
fn spec_of(o: &Ornament) -> OrnamentSpec {
    OrnamentSpec {
        kind: o.kind,
        color: Some(o.color.clone()),
        r: Some(o.r),
        band: o.band,
        stripes: o.stripes,
        dots: o.dots,
    }
}

/// `snap.map(s => Object.assign({color, alpha, dash, width}, s))`: the outline in the drag style.
fn snap_style(s: Sprite) -> Sprite {
    match s {
        Sprite::Ring { x, y, rx, ry, .. } => Sprite::Ring {
            x,
            y,
            rx,
            ry,
            alpha: Some(SNAP_ALPHA),
            color: Some(SNAP_COLOR),
            width: Some(SNAP_WIDTH),
            dash: SNAP_DASH.to_vec(),
        },
        Sprite::Rect { x, y, w, h, .. } => Sprite::Rect {
            x,
            y,
            w,
            h,
            alpha: Some(SNAP_ALPHA),
            color: Some(SNAP_COLOR),
            width: Some(SNAP_WIDTH),
            dash: SNAP_DASH.to_vec(),
        },
        Sprite::Dot { x, y, r, .. } => Sprite::Dot {
            x,
            y,
            r,
            alpha: Some(SNAP_ALPHA),
            color: Some(SNAP_COLOR),
            width: Some(SNAP_WIDTH),
            dash: SNAP_DASH.to_vec(),
        },
        glyph => glyph,
    }
}

/// The brush cursor (a decorator-only look the user asked for, instead of `page.html`'s glyph cross-section): an outline
/// in the snap ring's style of what the brush paints with the pointer on cell `(col, row)`. Tinsel, a band, gets a
/// rounded rectangle as tall as the painted strand ([`TINSEL_BAND`]); the light string, a bulb, gets a ring like a
/// bauble's around its cells.
pub fn brush_outline(profile: &BrushProfile, col: f64, row: f64) -> Vec<Sprite> {
    let Some(first) = profile.cells.first() else {
        return Vec::new();
    };
    let (bx, by) = (col.floor(), row.floor());
    let sprite = match profile.kind {
        StrandKind::Tinsel => {
            let (top, height) = TINSEL_BAND[usize::from(profile.width.clamp(1, 5)) - 1];
            Sprite::rect(bx + 0.5 - TINSEL_NIB / 2.0, by + top, TINSEL_NIB, height)
        }
        StrandKind::Lights => {
            let (mut x0, mut x1, mut y0, mut y1) = (first.dx, first.dx, first.dy, first.dy);
            for c in &profile.cells {
                (x0, x1, y0, y1) = (x0.min(c.dx), x1.max(c.dx), y0.min(c.dy), y1.max(c.dy));
            }
            let (w, h) = (f64::from(x1 - x0 + 1), f64::from(y1 - y0 + 1));
            Sprite::ring(
                bx + f64::from(x0) + w / 2.0,
                by + f64::from(y0) + h / 2.0,
                w / 2.0 + CURSOR_RING_MARGIN,
                h / 2.0 + CURSOR_RING_MARGIN,
            )
        }
    };
    vec![snap_style(sprite)]
}

/// The pixels of the ghost that are mostly solid, counted from its top left corner.
fn ghost_shape(ghost: &cairo::ImageSurface) -> Option<cairo::Region> {
    use gtk::gdk::prelude::GdkSurfaceExt;
    // GDK counts from the surface's origin, which the device offset has put where the pointer holds it
    let (dx, dy) = ghost.device_offset();
    ghost.set_device_offset(0.0, 0.0);
    let shape = GdkSurfaceExt::create_region(&**ghost);
    ghost.set_device_offset(dx, dy);
    shape
}

/// What a press on the tree started.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Gesture {
    None,
    /// Pressed on an ornament: a click selects it, moving lifts it.
    Ornament {
        id: u32,
        x0: f64,
        y0: f64,
    },
    /// Pressed on the sky: dragging turns the tree, a click lets go of the selection.
    Spin {
        x0: f64,
        yaw0: f64,
        moved: bool,
    },
    /// Painting strand `id` at the pointer's cell.
    Paint {
        id: u32,
        col: f64,
        row: f64,
    },
}

/// An ornament being carried by drag-and-drop: what it hangs, and the one lifted off the tree (restored if the drag is
/// cancelled).
struct Carried {
    spec: OrnamentSpec,
    from: Option<Ornament>,
}

/// The pointer shapes of `page.html` (`cursor: grab | grabbing | pointer | crosshair | none`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pointer {
    Grab,
    Grabbing,
    Hand,
    Crosshair,
    Hidden,
}

/// The decorator's tree view. Build it with [`TreeView::new`] and put [`TreeView::widget`] in the window.
pub struct TreeView {
    area: gtk::DrawingArea,
    engine: Rc<RefCell<Engine>>,
    saver: Rc<Saver>,
    handles: PanelHandles,
    /// `None` once the window is closed: the buffers go with the window, not with the last reference to the view.
    renderer: RefCell<Option<Renderer>>,
    /// Glyphs for the drag ghost, at the tree's cell size (built on the first drag, dropped on close).
    ghost_atlas: RefCell<Option<Atlas>>,
    last_fi: Cell<Option<i64>>,
    dirty: Cell<bool>,
    last_tick: Cell<Option<Instant>>,
    hover: Cell<u32>,
    selected: Cell<u32>,
    /// The pointer's cell (whole numbers) while a brush is pressed and the pointer is on the tree (`brushAt`).
    brush_at: Cell<Option<(f64, f64)>>,
    /// When the cursor outline was last drawn at once, and the timer that draws a move that came sooner.
    cursor_drawn: Cell<Option<Instant>>,
    cursor_timer: RefCell<Option<glib::SourceId>>,
    /// The snap outline while an ornament is carried over the tree (`extra`).
    snap: RefCell<Vec<Sprite>>,
    gesture: Cell<Gesture>,
    carried: RefCell<Option<Carried>>,
    /// The time stamp of the last press (a press repeated under injected input is ignored, as in `desklet.rs`).
    last_press: Cell<Option<u32>>,
    pointer: Cell<Option<Pointer>>,
    /// The selection box is being set from the selection: its handlers must not write back.
    syncing: Cell<bool>,
    closed: Cell<bool>,
    /// A chip drag has begun: the click that may follow it places nothing (`dragMoved`).
    chip_dragged: Cell<bool>,
    /// The palette chip the carried ornament came from.
    from_chip: Cell<Option<usize>>,
}

/// A weak-capturing handler (as `panel.rs`'s): no reference cycle between the widgets and the view. Once the view is
/// gone it returns `Default::default()`, or the value after `or`.
macro_rules! weak {
    ($view:expr, |$v:ident $(, $a:ident $(: $t:ty)?)*| $body:expr) => {
        weak!($view, or Default::default(), |$v $(, $a $(: $t)?)*| $body)
    };
    ($view:expr, or $gone:expr, |$v:ident $(, $a:ident $(: $t:ty)?)*| $body:expr) => {{
        let w: Weak<TreeView> = Rc::downgrade($view);
        move |$($a $(: $t)?),*| match w.upgrade() {
            Some($v) => $body,
            None => $gone,
        }
    }};
}

impl TreeView {
    /// The view on `engine`, wired to the panel's palette, selection box, brushes and *Turn speed* (`handles`). Every
    /// change it makes to the engine calls `saver.touch()`. The first frame is drawn by the first
    /// [`tick`](Self::tick), which is told whether Pause is off.
    pub fn new(engine: Rc<RefCell<Engine>>, saver: Rc<Saver>, handles: &PanelHandles) -> Rc<TreeView> {
        let mut renderer = Renderer::new(WIN_W, WIN_H);
        renderer.set_damage_mode(DamageMode::Bounds);
        let area = gtk::DrawingArea::new();
        area.set_size_request(WIN_W as i32, WIN_H as i32);
        area.set_halign(gtk::Align::Center);
        area.set_valign(gtk::Align::Start);
        // a press takes the keyboard focus from a slider or a list, so Delete and Esc then reach the tree
        area.set_can_focus(true);
        area.add_events(
            gdk::EventMask::BUTTON_PRESS_MASK
                | gdk::EventMask::BUTTON_RELEASE_MASK
                | gdk::EventMask::POINTER_MOTION_MASK
                | gdk::EventMask::LEAVE_NOTIFY_MASK,
        );
        let view = Rc::new(TreeView {
            area,
            engine,
            saver,
            handles: handles.clone(),
            renderer: RefCell::new(Some(renderer)),
            ghost_atlas: RefCell::new(None),
            last_fi: Cell::new(None),
            dirty: Cell::new(true),
            last_tick: Cell::new(None),
            hover: Cell::new(0),
            selected: Cell::new(0),
            brush_at: Cell::new(None),
            cursor_drawn: Cell::new(None),
            cursor_timer: RefCell::new(None),
            snap: RefCell::new(Vec::new()),
            gesture: Cell::new(Gesture::None),
            carried: RefCell::new(None),
            last_press: Cell::new(None),
            pointer: Cell::new(None),
            syncing: Cell::new(false),
            closed: Cell::new(false),
            chip_dragged: Cell::new(false),
            from_chip: Cell::new(None),
        });
        view.connect_area();
        view.connect_panel();
        view
    }

    pub fn widget(&self) -> &gtk::DrawingArea {
        &self.area
    }

    /// The frame on screen (the clock's, before the first one is drawn). Still answers after [`release`](Self::release).
    pub fn shown_fi(&self) -> i64 {
        self.last_fi.get().unwrap_or_else(frame_index_now)
    }

    /// Something changed: draw again at the next tick, even when paused.
    pub fn invalidate(&self) {
        self.dirty.set(true);
    }

    /// The selected ornament's id (0 = none).
    #[cfg(test)]
    pub fn selected(&self) -> u32 {
        self.selected.get()
    }

    /// The decorator's 20 fps tick: turn the tree under a strand being painted, then draw the frame if it is new
    /// (playing) or something changed.
    pub fn tick(&self, playing: bool) {
        if self.closed.get() {
            return;
        }
        let now = Instant::now();
        let dt = self
            .last_tick
            .replace(Some(now))
            .map_or(0.0, |t| now.duration_since(t).as_secs_f64());
        self.paint_step(dt.min(MAX_DT));
        // an ornament removed elsewhere is no longer selected or hovered
        let (sel, hov) = (self.selected.get(), self.hover.get());
        if sel != 0 || hov != 0 {
            let (has_sel, has_hov) = {
                let e = self.engine.borrow();
                let has = |id| e.ornaments().iter().any(|o| o.id == id);
                (sel == 0 || has(sel), hov == 0 || has(hov))
            };
            if !has_sel {
                self.select(0);
            }
            if !has_hov {
                self.hover.set(0);
                self.dirty.set(true);
            }
        }
        self.draw(playing);
    }

    fn draw(&self, playing: bool) {
        self.draw_at(if playing { frame_index_now() } else { self.shown_fi() });
    }

    fn draw_at(&self, fi: i64) {
        if self.last_fi.get() == Some(fi) && !self.dirty.get() {
            return;
        }
        let mut renderer = self.renderer.borrow_mut();
        let Some(renderer) = renderer.as_mut() else { return };
        self.last_fi.set(Some(fi));
        self.dirty.set(false);
        let ui = self.ui();
        let mut extra = self.snap.borrow().clone();
        extra.extend(self.cursor_outline());
        let damage = renderer.draw(&mut self.engine.borrow_mut(), fi, Some(&ui), &extra);
        for r in &damage.rects {
            self.area.queue_draw_area(r.x, r.y, r.w, r.h);
        }
    }

    /// The engine's overlays: hover and selection. The brush cursor is not one of them (no `Ui.brush` cross-section):
    /// it is [`cursor_outline`](Self::cursor_outline), drawn over the frame.
    fn ui(&self) -> Ui {
        Ui {
            selected: self.selected.get(),
            hover: self.hover.get(),
            ..Ui::default()
        }
    }

    /// The brush cursor's outline at the pointer's cell, for the brush and the current *Tinsel width* (empty when no
    /// brush is pressed or the pointer is off the tree).
    pub fn cursor_outline(&self) -> Vec<Sprite> {
        let (Some(b), Some((col, row))) = (self.handles.brush.get(), self.brush_at.get()) else {
            return Vec::new();
        };
        let profile = {
            let e = self.engine.borrow();
            e.brush_profile(b.kind, b.color, e.state().tinsel_width)
        };
        brush_outline(&profile, col, row)
    }

    /// The cursor outline moved (or went): draw it now, on the frame on screen, unless it was drawn less than
    /// [`CURSOR_MIN_GAP`] ago; then a one-shot timer draws it when the gap is over.
    fn cursor_moved(self: &Rc<Self>) {
        self.dirty.set(true);
        if self.closed.get() || self.cursor_timer.borrow().is_some() {
            return;
        }
        let since = self.cursor_drawn.get().map(|t| t.elapsed());
        match since {
            Some(d) if d < CURSOR_MIN_GAP => {
                let w = Rc::downgrade(self);
                let id = glib::timeout_add_local_once(CURSOR_MIN_GAP - d, move || {
                    if let Some(v) = w.upgrade() {
                        v.cursor_timer.borrow_mut().take();
                        v.cursor_draw_now();
                    }
                });
                *self.cursor_timer.borrow_mut() = Some(id);
            }
            _ => self.cursor_draw_now(),
        }
    }

    fn cursor_draw_now(&self) {
        if self.closed.get() {
            return;
        }
        self.draw_at(self.shown_fi());
        // the gap is counted from the end of a draw, so a slow draw cannot make them back to back
        self.cursor_drawn.set(Some(Instant::now()));
    }

    /// An engine change by the user: save it and draw it.
    fn changed(&self) {
        self.saver.touch();
        self.dirty.set(true);
    }

    /// `stopSpin`: freeze the tree where it is.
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
            drop(e);
            self.changed();
        }
    }

    // ------------------------------------------------------------------------------------------------ selection

    /// `select(id)`: highlight the ornament and show it on the panel's gift tag (0, or an id that is gone, lets go).
    pub fn select(&self, id: u32) {
        let it = self.engine.borrow().ornaments().iter().find(|o| o.id == id).cloned();
        self.selected.set(it.as_ref().map_or(0, |o| o.id));
        let h = &self.handles;
        match it {
            Some(o) => {
                h.selname.set_text(&tag_name(&o));
                let was = self.syncing.replace(true);
                h.selcol.set_active_id(Some(&o.color));
                self.syncing.set(was);
                h.selbox.set_reveal_child(true);
            }
            None => h.selbox.set_reveal_child(false),
        }
        self.dirty.set(true);
    }

    /// The selection box's *Colour* (`page.html:299`).
    fn recolour(&self) {
        if self.syncing.get() {
            return;
        }
        let (id, Some(color)) = (self.selected.get(), self.handles.selcol.active_id()) else {
            return;
        };
        let ok = self.engine.borrow_mut().set_ornament(
            id,
            OrnamentPatch {
                color: Some(color.to_string()),
                ..OrnamentPatch::default()
            },
        );
        if ok {
            if let Some(o) = self.engine.borrow().ornaments().iter().find(|o| o.id == id) {
                self.handles.selname.set_text(&tag_name(o));
            }
            self.changed();
        }
    }

    /// *Remove* and *Done* put the tag away with the focus in it: the tree takes it, and with it Delete and Esc.
    fn focus_tree(&self) {
        self.area.grab_focus();
    }

    /// *Remove*, Delete: take the selected ornament off.
    fn remove_selected(&self) {
        let id = self.selected.get();
        if id != 0 {
            self.engine.borrow_mut().remove_ornament(id);
            self.changed();
        }
        self.select(0);
    }

    /// A key in the window (`page.html:303-308`): Delete / Backspace remove the selected ornament, Esc lets go of it
    /// and of the brush. True when the key was used. The window does not pass keys meant for a slider, a list or a text
    /// field.
    pub fn key(&self, key: gdk::keys::Key) -> bool {
        use gdk::keys::constants as k;
        if (key == k::Delete || key == k::BackSpace || key == k::KP_Delete) && self.selected.get() != 0 {
            self.remove_selected();
            return true;
        }
        if key == k::Escape {
            self.select(0);
            self.handles.brush.set(None);
        }
        false
    }

    // ------------------------------------------------------------------------------------------------ palette

    /// `placeSomewhere(spec)`: hang it at the first of 60 pseudo-random spots on the front of the tree that shows
    /// foliage above and no ornament, and select it.
    pub fn place_somewhere(&self, spec: &OrnamentSpec) -> bool {
        let mut seed = (self.engine.borrow().ornaments().len() as u32)
            .wrapping_mul(7919)
            .wrapping_add(17);
        let mut rnd = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(seed) / 4_294_967_296.0
        };
        for _ in 0..60 {
            let row = 22.0 + rnd() * 54.0;
            let col = 80.0 + (rnd() - 0.5) * (row - 12.0) * 1.25;
            let id = {
                let mut e = self.engine.borrow_mut();
                if !e.is_tree(col, row - 3.0) || e.pick(col, row).is_some() {
                    continue;
                }
                e.add_ornament(spec, col, row)
            };
            if let Some(id) = id {
                self.changed();
                self.select(id);
                return true;
            }
        }
        false
    }

    /// The *Bauble size* slider's value.
    fn bauble_size(&self) -> f64 {
        self.handles.bauble_size.value()
    }

    // ------------------------------------------------------------------------------------------------ drag and drop

    /// A chip is being dragged: carry its ornament (`startDrag(e, specFor(p), null)`).
    pub fn begin_palette_drag(&self, spec: OrnamentSpec) {
        self.carry(Carried { spec, from: None });
    }

    fn carry(&self, c: Carried) {
        *self.carried.borrow_mut() = Some(c);
        self.hover.set(0);
        self.brush_at.set(None);
        self.dirty.set(true);
    }

    /// The carried ornament is over the tree at `(x, y)`: show where it would hang. False when nothing is carried.
    pub fn dnd_motion(&self, x: f64, y: f64) -> bool {
        let carried = self.carried.borrow();
        let Some(c) = carried.as_ref() else { return false };
        let (col, row) = cell_at(x, y);
        let snap = if inside(x, y) {
            self.engine.borrow_mut().snap_preview(&c.spec, col, row)
        } else {
            None
        };
        *self.snap.borrow_mut() = snap.unwrap_or_default().into_iter().map(snap_style).collect();
        self.dirty.set(true);
        true
    }

    /// The carried ornament left the tree: no outline.
    pub fn dnd_leave(&self) {
        if !self.snap.borrow().is_empty() {
            self.snap.borrow_mut().clear();
            self.dirty.set(true);
        }
    }

    /// The carried ornament is dropped at `(x, y)`: hang it there and select it. True when it was hung (a drop on no
    /// foliage hangs nothing, and an ornament lifted off the tree is then gone, as on the page).
    pub fn dnd_drop(&self, x: f64, y: f64) -> bool {
        let Some(c) = self.carried.borrow_mut().take() else {
            return false;
        };
        self.snap.borrow_mut().clear();
        self.dirty.set(true);
        let (col, row) = cell_at(x, y);
        let id = if inside(x, y) {
            self.engine.borrow_mut().add_ornament(&c.spec, col, row)
        } else {
            None
        };
        if c.from.is_some() || id.is_some() {
            self.changed();
        }
        if let Some(id) = id {
            self.select(id);
            if let Some(k) = self.from_chip.take() {
                self.handles.palette[k].hung();
            }
        }
        id.is_some()
    }

    /// The drag failed: `cancelled` (Esc, a broken grab) puts a lifted ornament back where it was (`pointercancel`);
    /// otherwise (dropped where nothing takes it) it stays off the tree.
    pub fn dnd_failed(&self, cancelled: bool) {
        let Some(c) = self.carried.borrow_mut().take() else {
            return;
        };
        if let (true, Some(o)) = (cancelled, c.from) {
            self.engine.borrow_mut().restore_ornament(o);
            self.changed();
        }
        self.dnd_leave();
    }

    /// The drag is over, however it ended.
    pub fn dnd_end(&self) {
        self.from_chip.set(None);
        self.dnd_failed(false);
        self.update_pointer();
    }

    /// A chip drag has begun (`dragMoved = true`).
    pub fn chip_drag_began(&self) {
        self.chip_dragged.set(true);
    }

    /// The ghost: the carried ornament at the tree's cell size, held at its anchor cell's centre.
    fn ghost(&self) -> Option<cairo::ImageSurface> {
        let carried = self.carried.borrow();
        let c = carried.as_ref()?;
        let cells = self.engine.borrow().preview_ornament(&c.spec);
        let mut atlas = self.ghost_atlas.borrow_mut();
        let atlas = atlas.get_or_insert_with(|| Atlas::new(CELL_W, CELL_H));
        let pic = crate::preview::paint(&cells, atlas, CELL_W as u32, CELL_H, false);
        let surface = pic.surface()?;
        surface.set_device_offset(-pic.hot.0, -pic.hot.1);
        Some(surface)
    }

    fn set_drag_icon(&self, ctx: &gdk::DragContext) {
        let Some(s) = self.ghost() else { return };
        ctx.drag_set_icon_surface(&s);
        // without a compositor (plain Openbox, i3) a window has no see-through pixels, and the ghost would be in a box:
        // cut its window to the ornament's shape
        if self.area.screen().is_some_and(|s| !s.is_composited())
            && let Some(w) = ctx.drag_window()
        {
            w.shape_combine_region(ghost_shape(&s).as_ref(), 0, 0);
        }
    }

    // ------------------------------------------------------------------------------------------------ pointer

    /// Button 1 pressed at `(x, y)` (`page.html:381-400`): paint with the brush, press an ornament, or press the sky.
    pub fn press(self: &Rc<Self>, x: f64, y: f64, time: u32) {
        if self.last_press.replace(Some(time)) == Some(time) || self.carried.borrow().is_some() {
            return;
        }
        if self.gesture.get() != Gesture::None {
            self.cancel_gesture();
        }
        let (col, row) = cell_at(x, y);
        if let Some(brush) = self.handles.brush.get() {
            self.stop_spin();
            let id = {
                let mut e = self.engine.borrow_mut();
                let id = e.begin_strand(brush.kind, brush.color, None);
                e.extend_strand(id, col, row);
                id
            };
            if brush.color == "custom" {
                let hex = self.engine.borrow().state().tinsel_color.clone();
                self.handles.recent.add(&hex);
            }
            self.gesture.set(Gesture::Paint { id, col, row });
            self.set_brush_at(x, y);
            self.changed();
            return;
        }
        let picked = self.engine.borrow().pick(col, row);
        if let Some(id) = picked {
            self.gesture.set(Gesture::Ornament { id, x0: x, y0: y });
            return;
        }
        let e = self.engine.borrow();
        let yaw0 = if e.state().spin {
            e.yaw_at(self.shown_fi())
        } else {
            e.state().yaw
        };
        drop(e);
        self.gesture.set(Gesture::Spin {
            x0: x,
            yaw0,
            moved: false,
        });
        self.set_pointer(Pointer::Grabbing);
    }

    /// The pointer moved to `(x, y)` (`page.html:402-428`); `button_down`: button 1 is held. True when an ornament has
    /// just been lifted off the tree: the caller starts the drag-and-drop that carries it.
    pub fn motion(self: &Rc<Self>, x: f64, y: f64, button_down: bool) -> bool {
        let g = self.gesture.get();
        if g != Gesture::None && !button_down {
            self.cancel_gesture(); // the release was lost
        }
        match self.gesture.get() {
            Gesture::None => {
                if self.carried.borrow().is_some() {
                    return false;
                }
                if self.handles.brush.get().is_some() {
                    self.set_brush_at(x, y);
                    return false;
                }
                let id = if inside(x, y) {
                    let (col, row) = cell_at(x, y);
                    self.engine.borrow().pick(col, row).unwrap_or(0)
                } else {
                    0
                };
                if id != self.hover.get() {
                    self.hover.set(id);
                    self.dirty.set(true);
                }
                self.update_pointer();
                false
            }
            Gesture::Paint { id, .. } => {
                let (col, row) = cell_at(x, y);
                self.gesture.set(Gesture::Paint { id, col, row });
                self.set_brush_at(x, y);
                false
            }
            Gesture::Spin { x0, yaw0, moved } => {
                if !moved && (x - x0).abs() <= SPIN_DEAD_ZONE {
                    return false;
                }
                self.gesture.set(Gesture::Spin { x0, yaw0, moved: true });
                self.stop_spin();
                let yaw = yaw0 + (x - x0) / f64::from(WIN_W) * PI * DRAG_TURNS_PI;
                self.engine.borrow_mut().set(StatePatch {
                    yaw: Some(yaw.rem_euclid(TAU)),
                    ..StatePatch::default()
                });
                self.changed();
                false
            }
            Gesture::Ornament { id, x0, y0 } => {
                if (x - x0).hypot(y - y0) <= LIFT_DISTANCE {
                    return false;
                }
                self.gesture.set(Gesture::None);
                let Some(o) = self.engine.borrow().ornaments().iter().find(|o| o.id == id).cloned() else {
                    return false;
                };
                if self.selected.get() == id {
                    self.select(0);
                }
                self.engine.borrow_mut().remove_ornament(id);
                self.changed();
                self.carry(Carried {
                    spec: spec_of(&o),
                    from: Some(o),
                });
                true
            }
        }
    }

    /// Button 1 released (`endDrag`): finish the strand, or a click selects the ornament / lets go on the sky.
    pub fn release(&self, _x: f64, _y: f64) {
        match self.gesture.replace(Gesture::None) {
            Gesture::Paint { id, .. } => {
                self.engine.borrow_mut().end_strand(id);
                self.changed();
            }
            Gesture::Ornament { id, .. } => self.select(id),
            Gesture::Spin { moved: false, .. } => self.select(0),
            Gesture::Spin { moved: true, .. } | Gesture::None => {}
        }
        self.update_pointer();
    }

    /// The pointer left the tree (`pointerleave`).
    pub fn leave(self: &Rc<Self>) {
        if self.brush_at.get().is_some() && !matches!(self.gesture.get(), Gesture::Paint { .. }) {
            self.brush_at.set(None);
            self.cursor_moved();
        }
        if self.hover.get() != 0 && self.gesture.get() == Gesture::None {
            self.hover.set(0);
            self.dirty.set(true);
        }
    }

    /// The pointer was taken away mid-gesture (`pointercancel`: a broken grab, the window losing the focus or being
    /// unmapped): the gesture ends as if released nowhere. A strand is finished; the tree stops turning.
    pub fn pointer_lost(&self) {
        if self.gesture.get() != Gesture::None {
            self.cancel_gesture();
        }
    }

    /// A gesture ends without its release (lost, or the window closes): a strand is finished, nothing is selected.
    fn cancel_gesture(&self) {
        if let Gesture::Paint { id, .. } = self.gesture.replace(Gesture::None) {
            self.engine.borrow_mut().end_strand(id);
            self.changed();
        }
        self.update_pointer();
    }

    /// One step of the painting loop (`page.html:198-201`): the tree turns `dt × Turn speed` under the pointer and the
    /// strand grows to the pointer's cell.
    pub fn paint_step(&self, dt: f64) {
        let Gesture::Paint { id, col, row } = self.gesture.get() else {
            return;
        };
        let speed = self.handles.turn_speed.value();
        {
            let mut e = self.engine.borrow_mut();
            let yaw = (e.state().yaw + dt * speed) % TAU;
            e.set(StatePatch {
                yaw: Some(yaw),
                ..StatePatch::default()
            });
            e.extend_strand(id, col, row);
        }
        self.changed();
    }

    /// `setBrush`: the brush cursor follows the pointer's cell while it is on the tree.
    fn set_brush_at(self: &Rc<Self>, x: f64, y: f64) {
        let at = (self.handles.brush.get().is_some() && inside(x, y)).then(|| {
            let (col, row) = cell_at(x, y);
            (col.floor(), row.floor())
        });
        if at != self.brush_at.get() {
            self.brush_at.set(at);
            self.cursor_moved();
        }
        self.update_pointer();
    }

    /// The brush changed (a panel button, or Esc here): `setTool`.
    fn brush_changed(self: &Rc<Self>, _b: Option<&Brush>) {
        let had = self.brush_at.replace(None).is_some();
        self.hover.set(0);
        self.dirty.set(true);
        if had {
            self.cursor_moved();
        }
        self.update_pointer();
    }

    /// The pointer shape for the current state.
    fn update_pointer(&self) {
        let p = if self.brush_at.get().is_some() {
            Pointer::Hidden
        } else if self.handles.brush.get().is_some() {
            Pointer::Crosshair
        } else if matches!(self.gesture.get(), Gesture::Spin { .. }) {
            Pointer::Grabbing
        } else if self.hover.get() != 0 {
            Pointer::Hand
        } else {
            Pointer::Grab
        };
        self.set_pointer(p);
    }

    fn set_pointer(&self, p: Pointer) {
        if self.pointer.get() == Some(p) {
            return;
        }
        let Some(win) = self.area.window() else { return };
        self.pointer.set(Some(p));
        let name = match p {
            Pointer::Grab => "grab",
            Pointer::Grabbing => "grabbing",
            Pointer::Hand => "pointer",
            Pointer::Crosshair => "crosshair",
            Pointer::Hidden => "none",
        };
        let display = win.display();
        let cursor = gdk::Cursor::from_name(&display, name).or_else(|| match p {
            Pointer::Hidden => gdk::Cursor::for_display(&display, gdk::CursorType::BlankCursor),
            _ => None,
        });
        win.set_cursor(cursor.as_ref());
    }

    // ------------------------------------------------------------------------------------------------ lifecycle

    /// The window is closing: finish what the pointer was doing (a lifted ornament goes back, a strand is ended) and
    /// free the renderer's and the ghost's buffers.
    pub fn release_buffers(&self) {
        self.closed.set(true);
        if let Some(id) = self.cursor_timer.borrow_mut().take() {
            id.remove();
        }
        self.cancel_gesture();
        self.dnd_failed(true);
        self.renderer.borrow_mut().take();
        self.ghost_atlas.borrow_mut().take();
        self.snap.borrow_mut().clear();
    }

    /// The renderer is still there (tests).
    #[cfg(test)]
    pub fn has_renderer(&self) -> bool {
        self.renderer.borrow().is_some()
    }

    /// The picture last drawn (tests).
    #[cfg(test)]
    pub fn pixels(&self) -> Vec<u32> {
        self.renderer
            .borrow()
            .as_ref()
            .map(|r| r.pixels().to_vec())
            .unwrap_or_default()
    }

    /// Hold the view on frame `fi` (tests).
    #[cfg(test)]
    pub fn hold(&self, fi: i64) {
        self.last_fi.set(Some(fi));
        self.dirty.set(true);
    }

    fn connect_area(self: &Rc<Self>) {
        let area = &self.area;
        area.connect_draw(weak!(self, or glib::Propagation::Proceed, |v, _a, cr| {
            if let Some(r) = v.renderer.borrow().as_ref() {
                paint_pixels(r, cr);
            }
            glib::Propagation::Stop
        }));
        area.connect_button_press_event(
            weak!(self, or glib::Propagation::Proceed, |v, a, ev: &gdk::EventButton| {
                if ev.event_type() == gdk::EventType::ButtonPress && ev.button() == 1 {
                    a.grab_focus();
                    let (x, y) = ev.position();
                    v.press(x, y, ev.time());
                }
                glib::Propagation::Stop
            }),
        );
        area.connect_button_release_event(
            weak!(self, or glib::Propagation::Proceed, |v, _a, ev: &gdk::EventButton| {
                if ev.button() == 1 {
                    let (x, y) = ev.position();
                    v.release(x, y);
                }
                glib::Propagation::Stop
            }),
        );
        area.connect_motion_notify_event(
            weak!(self, or glib::Propagation::Proceed, |v, a, ev: &gdk::EventMotion| {
                let (x, y) = ev.position();
                let down = ev.state().contains(gdk::ModifierType::BUTTON1_MASK);
                if v.motion(x, y, down) {
                    v.start_lift_drag(a, ev, x, y);
                }
                glib::Propagation::Stop
            }),
        );
        area.connect_grab_broken_event(
            weak!(self, or glib::Propagation::Proceed, |v, _a, _ev: &gdk::EventGrabBroken| {
                v.pointer_lost();
                glib::Propagation::Proceed
            }),
        );
        area.connect_leave_notify_event(
            weak!(self, or glib::Propagation::Proceed, |v, _a, _ev: &gdk::EventCrossing| {
                v.leave();
                glib::Propagation::Proceed
            }),
        );
        // the tree takes the carried ornaments
        let targets = [gtk::TargetEntry::new(DND_TARGET, gtk::TargetFlags::SAME_APP, 0)];
        area.drag_dest_set(
            gtk::DestDefaults::empty(),
            &targets,
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        area.connect_drag_motion(weak!(self, |v, _a, ctx: &gdk::DragContext, x, y, time| {
            let ok = v.dnd_motion(f64::from(x), f64::from(y));
            ctx.drag_status(
                if ok {
                    ctx.suggested_action()
                } else {
                    gdk::DragAction::empty()
                },
                time,
            );
            ok
        }));
        area.connect_drag_leave(weak!(self, |v, _a, _ctx, _time| v.dnd_leave()));
        area.connect_drag_drop(weak!(self, |v, _a, ctx: &gdk::DragContext, x, y, time| {
            let ok = v.dnd_drop(f64::from(x), f64::from(y));
            ctx.drag_finish(ok, false, time);
            true
        }));
        // the tree is the drag source of a lifted ornament
        area.connect_drag_begin(weak!(self, |v, _a, ctx: &gdk::DragContext| v.set_drag_icon(ctx)));
        area.connect_drag_failed(
            weak!(self, or glib::Propagation::Proceed, |v, _a, _ctx, r: gtk::DragResult| v.on_drag_failed(r)),
        );
        area.connect_drag_end(weak!(self, |v, _a, _ctx| v.dnd_end()));
    }

    /// Start the drag-and-drop that carries the ornament just lifted at `(x, y)`; if GTK cannot, it goes back.
    fn start_lift_drag(&self, area: &gtk::DrawingArea, ev: &gdk::EventMotion, x: f64, y: f64) {
        let targets = gtk::TargetList::new(&[gtk::TargetEntry::new(DND_TARGET, gtk::TargetFlags::SAME_APP, 0)]);
        let event: &gdk::Event = ev;
        let ctx = area.drag_begin_with_coordinates(&targets, gdk::DragAction::MOVE, 1, Some(event), x as i32, y as i32);
        if ctx.is_none() {
            self.dnd_failed(true);
        }
    }

    /// GTK's `drag-failed`: Esc or a broken grab puts a lifted ornament back. Handled here, so GTK does not slide the
    /// ghost back.
    fn on_drag_failed(&self, r: gtk::DragResult) -> glib::Propagation {
        self.dnd_failed(!matches!(r, gtk::DragResult::NoTarget | gtk::DragResult::Success));
        glib::Propagation::Stop
    }

    fn connect_panel(self: &Rc<Self>) {
        let h = &self.handles;
        let targets = [gtk::TargetEntry::new(DND_TARGET, gtk::TargetFlags::SAME_APP, 0)];
        for (k, chip) in h.palette.iter().enumerate() {
            let item = chip.item;
            let b = &chip.button;
            b.drag_source_set(gdk::ModifierType::BUTTON1_MASK, &targets, gdk::DragAction::COPY);
            b.connect_clicked(weak!(self, |v, _b| {
                if !v.chip_dragged.replace(false) && v.place_somewhere(&item.spec(v.bauble_size())) {
                    v.handles.palette[k].hung();
                }
            }));
            b.connect_drag_begin(weak!(self, |v, _b, ctx: &gdk::DragContext| {
                v.chip_drag_began();
                v.begin_palette_drag(item.spec(v.bauble_size()));
                v.from_chip.set(Some(k));
                v.set_drag_icon(ctx);
            }));
            b.connect_drag_failed(
                weak!(self, or glib::Propagation::Proceed, |v, _b, _ctx, r: gtk::DragResult| v.on_drag_failed(r)),
            );
            b.connect_drag_end(weak!(self, |v, _b, _ctx| {
                v.dnd_end();
                // `setTimeout(() => { dragMoved = false; }, 0)`: a click that ends the drag comes before this runs
                let w = Rc::downgrade(&v);
                glib::idle_add_local_once(move || {
                    if let Some(v) = w.upgrade() {
                        v.chip_dragged.set(false);
                    }
                });
            }));
        }
        h.selcol.connect_changed(weak!(self, |v, _c: &str| v.recolour()));
        h.selrm.connect_clicked(weak!(self, |v, _b| {
            v.remove_selected();
            v.focus_tree();
        }));
        h.seldone.connect_clicked(weak!(self, |v, _b| {
            v.select(0);
            v.focus_tree();
        }));
        // connected after the panel's own handlers, so these run once the tree has changed
        h.auto.connect_clicked(weak!(self, |v, _b| v.select(0)));
        h.clear.connect_clicked(weak!(self, |v, _b| v.select(0)));
        let w = Rc::downgrade(self);
        h.brush.connect_changed(move |b| {
            if let Some(v) = w.upgrade() {
                v.brush_changed(b);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gtk_test::{Fixture, on_gtk_thread};
    use crate::panel::{PALETTE, Panel, PanelEnv};
    use engine::{EngineOptions, StatePatch};
    use render::Renderer;

    /// A panel and a tree view on the fixture's engine, as the decorator builds them (paused, so the frame is held).
    struct Harness {
        panel: Rc<Panel>,
        view: Rc<TreeView>,
    }

    impl Harness {
        fn new(fx: &Fixture) -> Harness {
            let paused = Rc::new(Cell::new(true));
            let panel = Panel::new(PanelEnv {
                engine: fx.engine.clone(),
                saver: fx.saver.clone(),
                shown_fi: Box::new(|| 17),
                invalidate: Box::new(|| {}),
                paused: paused.clone(),
            });
            let view = TreeView::new(fx.engine.clone(), fx.saver.clone(), &panel.handles());
            Harness { panel, view }
        }
    }

    /// The default tree of the `decorated_yaws` golden fixture: 64 ornaments, yaw 0, no sky events.
    fn decorated(fx: &Fixture) {
        *fx.engine.borrow_mut() = Engine::new(EngineOptions::default());
        fx.engine.borrow_mut().set(StatePatch {
            sky_events: Some(false),
            yaw: Some(0.0),
            ..StatePatch::default()
        });
    }

    /// Frame `fi` as a fresh renderer draws it without any editor overlay.
    fn picture(engine: &Rc<RefCell<Engine>>, fi: i64) -> Vec<u32> {
        let mut r = Renderer::new(crate::desklet::WIN_W, crate::desklet::WIN_H);
        r.draw(&mut engine.borrow_mut(), fi, None, &[]);
        r.pixels().to_vec()
    }

    #[test]
    fn cell_at_maps_corners() {
        assert_eq!(cell_at(0.0, 0.0), (0.0, 0.0));
        let (c, r) = cell_at(799.9, 833.0);
        assert!((c - 159.98).abs() < 1e-9, "col {c}");
        assert!((r - 99.96).abs() < 1e-9, "row {r}");
    }

    /// A palette drop at an anchor the fixture snaps to (`tools/make_golden_scenarios.js`, `snapPts`: a radius 2 bauble
    /// at cell (80, 34) of the yaw-0 view has a snap ring) hangs exactly one ornament, and selects it.
    #[test]
    fn drop_on_tree_adds_one_ornament() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-drop");
            decorated(&fx);
            let h = Harness::new(&fx);
            h.view.tick(false); // compose the view the drop is measured on
            let before = fx.engine.borrow().ornaments().len();
            assert_eq!(before, 64);
            let (x, y) = (80.0 * 5.0, 34.0 * 25.0 / 3.0);
            h.view.begin_palette_drag(PALETTE[0].spec(2.0));
            assert!(h.view.dnd_motion(x, y));
            assert!(h.view.dnd_drop(x, y), "the drop hangs it");
            h.view.dnd_end();
            assert_eq!(fx.engine.borrow().ornaments().len(), before + 1);
            assert!(fx.saver.is_dirty());
            let _ = &h.panel;
        });
    }

    /// Painting a strand and then *Undo strand* gives back frame 17 exactly (painted with the tree held still).
    #[test]
    fn paint_then_undo_restores_frame() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-paint");
            decorated(&fx);
            let h = Harness::new(&fx);
            h.view.tick(false);
            let before = picture(&fx.engine, 17);
            h.panel.ui.brushes[0].set_active(true); // gold tinsel
            h.view.press(400.0, 400.0, 1);
            for (x, y) in [(430.0, 420.0), (460.0, 440.0), (490.0, 455.0)] {
                h.view.motion(x, y, true);
                h.view.paint_step(0.0);
            }
            h.view.release(490.0, 455.0);
            assert_eq!(fx.engine.borrow().strands().len(), 1, "a strand is painted");
            assert!(picture(&fx.engine, 17) != before, "and it shows");
            h.panel.ui.undo.clicked();
            assert!(fx.engine.borrow().strands().is_empty());
            assert!(picture(&fx.engine, 17) == before, "Undo strand gives the frame back");
        });
    }

    /// A click on an ornament selects it; the box shows its name and colour; *Colour* recolours it, *Remove* takes it off.
    #[test]
    fn select_recolour_and_remove() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-select");
            decorated(&fx);
            let h = Harness::new(&fx);
            h.view.tick(false);
            let hd = h.panel.handles();
            // a cell the fixture's pick finds an ornament on
            let (x, y) = (74.5 * 5.0, 48.5 * 25.0 / 3.0);
            let id = fx.engine.borrow().pick(74.5, 48.5).expect("an ornament there");
            h.view.motion(x, y, false);
            assert_eq!(h.view.hover.get(), id, "hovering highlights it");
            h.view.press(x, y, 10);
            h.view.release(x, y);
            assert_eq!(h.view.selected(), id);
            assert!(hd.selbox.reveals_child(), "the tag shows");
            let o = fx
                .engine
                .borrow()
                .ornaments()
                .iter()
                .find(|o| o.id == id)
                .cloned()
                .expect("it");
            assert_eq!(hd.selname.text().to_lowercase(), name_of(&o));
            assert_eq!(hd.selcol.active_id().as_deref(), Some(o.color.as_str()));
            assert!(!fx.saver.is_dirty(), "selecting is not a change");
            let other = if o.color == "teal" { "ice" } else { "teal" };
            hd.selcol.set_active_id(Some(other));
            let now = fx
                .engine
                .borrow()
                .ornaments()
                .iter()
                .find(|o| o.id == id)
                .map(|o| o.color.clone());
            assert_eq!(now.as_deref(), Some(other));
            assert!(fx.saver.is_dirty());
            hd.selrm.clicked();
            assert!(fx.engine.borrow().ornaments().iter().all(|o| o.id != id));
            assert_eq!(h.view.selected(), 0);
            assert!(!hd.selbox.reveals_child());
        });
    }

    /// Delete removes the selected ornament; Esc lets go of the selection and of the brush (un-pressing its button);
    /// a click on the sky lets go too; *Decorate for me* and *Take all down* let go (`page.html:235-236`).
    #[test]
    fn keys_sky_click_and_tree_buttons_let_go() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-keys");
            decorated(&fx);
            let h = Harness::new(&fx);
            h.view.tick(false);
            let first = fx.engine.borrow().ornaments()[0].id;
            h.view.select(first);
            assert!(h.view.key(gdk::keys::constants::Delete));
            assert!(fx.engine.borrow().ornaments().iter().all(|o| o.id != first));
            assert_eq!(h.view.selected(), 0);

            let id = fx.engine.borrow().ornaments()[0].id;
            h.view.select(id);
            h.panel.ui.brushes[1].set_active(true);
            assert!(h.panel.handles().brush.get().is_some());
            h.view.key(gdk::keys::constants::Escape);
            assert_eq!(h.view.selected(), 0);
            assert!(h.panel.handles().brush.get().is_none());
            assert!(!h.panel.ui.brushes[1].is_active(), "the brush button is let go");

            // a click on the sky (cell 10, 10) lets go
            h.view.select(id);
            h.view.press(50.0, 83.0, 20);
            h.view.release(50.0, 83.0);
            assert_eq!(h.view.selected(), 0);

            for button in [&h.panel.ui.auto, &h.panel.ui.clear] {
                let id = fx.engine.borrow().ornaments().first().map(|o| o.id);
                if let Some(id) = id {
                    h.view.select(id);
                }
                button.clicked();
                assert_eq!(h.view.selected(), 0);
                assert!(!h.panel.handles().selbox.reveals_child());
            }
        });
    }

    /// The extent `(x, y, w, h)` in cells of the cursor outline (its one rect or ring), if it shows.
    fn outline_box(v: &TreeView) -> Option<(f64, f64, f64, f64, bool)> {
        match v.cursor_outline().first()? {
            Sprite::Rect {
                x,
                y,
                w,
                h,
                dash,
                color,
                ..
            } => {
                assert_eq!(
                    (dash.as_slice(), *color),
                    (&SNAP_DASH[..], Some(SNAP_COLOR)),
                    "the decoration style"
                );
                Some((*x, *y, *w, *h, true))
            }
            Sprite::Ring { x, y, rx, ry, dash, .. } => {
                assert_eq!(dash.as_slice(), &SNAP_DASH[..]);
                Some((x - rx, y - ry, 2.0 * rx, 2.0 * ry, false))
            }
            s => panic!("unexpected outline {s:?}"),
        }
    }

    /// The brush cursor is an outline around the brush's footprint: it follows the panel's brush buttons and the
    /// pointer's cell, and a light string's differs from tinsel's.
    #[test]
    fn brush_cursor_follows_the_brush() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-brush");
            decorated(&fx);
            let h = Harness::new(&fx);
            h.view.tick(false);
            h.view.motion(400.0, 400.0, false);
            assert!(h.view.cursor_outline().is_empty(), "no brush, no cursor");
            h.panel.ui.brushes[2].set_active(true); // red tinsel
            assert!(h.view.cursor_outline().is_empty(), "a new brush waits for the pointer");
            h.view.motion(402.0, 401.0, false); // cell (80, 48)
            let (x, y, w, bh, rect) = outline_box(&h.view).expect("the cursor shows");
            assert!(rect, "tinsel: a rounded rectangle");
            assert!(
                x < 80.0 && x + w > 81.0 && y < 49.0 && y + bh > 49.0,
                "it is on the pointer's cell: {x} {y} {w} {bh}"
            );
            h.view.leave();
            assert!(h.view.cursor_outline().is_empty(), "it leaves with the pointer");
            h.view.motion(400.0, 400.0, false);
            h.panel.ui.brushes[4].set_active(true); // light string
            assert!(
                h.view.cursor_outline().is_empty(),
                "changing the brush clears it until the pointer moves"
            );
            h.view.motion(401.0, 400.0, false);
            let (.., lights_rect) = outline_box(&h.view).expect("shows");
            assert!(!lights_rect, "a light string: a ring");
            h.panel.ui.brushes[4].set_active(false);
            h.view.motion(402.0, 400.0, false);
            assert!(h.view.cursor_outline().is_empty());
        });
    }

    /// The outline grows with *Tinsel width* 1-5.
    #[test]
    fn brush_outline_grows_with_the_width() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-width");
            decorated(&fx);
            let h = Harness::new(&fx);
            h.view.tick(false);
            h.panel.ui.brushes[0].set_active(true);
            h.view.motion(400.0, 400.0, false);
            let mut sizes = Vec::new();
            for w in 1..=5 {
                h.panel.ui.twidth.scale.set_value(f64::from(w));
                let (_, _, bw, bh, _) = outline_box(&h.view).expect("shows");
                sizes.push(bw * bh);
            }
            assert!(
                sizes.windows(2).all(|p| p[1] > p[0]),
                "grows with every step: {sizes:?}"
            );
        });
    }

    /// The outline is as tall as the tinsel it paints: at every width, the ink of painted strands (three quarters of
    /// their columns, `TINSEL_BAND`'s measure) is within half a row of the outline's height.
    #[test]
    fn tinsel_outline_fits_the_strand() {
        let mut r = Renderer::new(crate::desklet::WIN_W, crate::desklet::WIN_H);
        let w = crate::desklet::WIN_W as usize;
        for width in 1..=5u8 {
            let mut heights = Vec::new();
            for yaw in [0.0, 3.9] {
                let mut e = Engine::new(EngineOptions {
                    seed: 2026,
                    ornaments: 0,
                });
                e.set(StatePatch {
                    sky_events: Some(false),
                    snow: Some(0.0),
                    lights: Some(false),
                    icicles: Some(false),
                    tinsel: Some(false),
                    yaw: Some(yaw),
                    tinsel_width: Some(f64::from(width)),
                    ..StatePatch::default()
                });
                r.draw(&mut e, 17, None, &[]);
                let bare = r.pixels().to_vec();
                for row in [35.5, 44.5, 50.5, 57.5, 63.5, 70.5, 76.5] {
                    let id = e.begin_strand(StrandKind::Tinsel, "gold", None);
                    for k in 0..12 {
                        e.extend_strand(id, 71.0 + f64::from(k) * 1.5, row);
                    }
                    e.end_strand(id);
                    r.draw(&mut e, 17, None, &[]);
                    let px = r.pixels();
                    let gold = |x: usize, y: usize| {
                        let sum = |p: u32| ((p >> 16) & 255) + ((p >> 8) & 255);
                        sum(px[y * w + x]) >= sum(bare[y * w + x]) + 60
                    };
                    for col in 73..87 {
                        let mut ink =
                            (0..crate::desklet::WIN_H as usize).filter(|&y| (col * 5..col * 5 + 5).any(|x| gold(x, y)));
                        if let Some(top) = ink.next() {
                            heights.push(ink.next_back().unwrap_or(top) + 1 - top);
                        }
                    }
                    e.undo_strand();
                }
            }
            heights.sort_unstable();
            assert!(heights.len() > 100, "strands show: {}", heights.len());
            let painted = heights[heights.len() * 3 / 4] as f64 / CELL_H;
            let outline = TINSEL_BAND[usize::from(width) - 1].1;
            assert!(
                (outline - painted).abs() <= 0.5,
                "width {width}: outline {outline} rows, painted {painted:.2}"
            );
        }
    }

    /// While the outline shows, no `Ui.brush` cross-section goes into the engine's frame: its cells are those of the
    /// frame without a brush.
    #[test]
    fn brush_cursor_paints_no_cross_section() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-nocross");
            decorated(&fx);
            let h = Harness::new(&fx);
            h.view.tick(false);
            h.panel.ui.brushes[0].set_active(true);
            h.panel.ui.twidth.scale.set_value(5.0);
            h.view.motion(400.0, 400.0, false);
            assert!(!h.view.cursor_outline().is_empty(), "the outline shows");
            let ui = h.view.ui();
            assert!(ui.brush.is_none(), "no Ui.brush");
            let mut e = fx.engine.borrow_mut();
            let with = e.frame(17, Some(&ui)).clone();
            let without = e.frame(17, None).clone();
            assert!(with.ch == without.ch && with.fg == without.fg && with.bg == without.bg);
        });
    }

    /// A new cell redraws the outline at once, at most about 60 times a second: a second move within that waits for
    /// a short timer, not for the 50 ms tick.
    #[test]
    fn brush_outline_redraws_at_once_rate_limited() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-rate");
            decorated(&fx);
            let h = Harness::new(&fx);
            h.view.hold(4242);
            h.view.tick(false);
            h.panel.ui.brushes[0].set_active(true);
            let before = h.view.pixels();
            h.view.motion(400.0, 400.0, false);
            let first = h.view.pixels();
            assert!(first != before, "drawn at once, no tick");
            // the first draw counts as just done, however slow this machine is
            let just_drawn = || h.view.cursor_drawn.set(Some(Instant::now() + Duration::from_secs(60)));
            just_drawn();
            h.view.motion(450.0, 400.0, false);
            assert!(h.view.pixels() == first, "a second move within 16 ms waits");
            assert!(h.view.cursor_timer.borrow().is_some(), "for a timer");
            crate::gtk_test::pump(Duration::from_millis(60));
            assert!(h.view.pixels() != first, "and is drawn by it");
            assert!(h.view.cursor_timer.borrow().is_none());
            // closing takes a waiting timer with it
            just_drawn();
            h.view.motion(500.0, 400.0, false);
            assert!(h.view.cursor_timer.borrow().is_some());
            h.view.release_buffers();
            assert!(h.view.cursor_timer.borrow().is_none());
        });
    }

    /// While a strand is painted the tree turns `dt x Turn speed`, the strand grows, and *Spin slowly* stops first;
    /// painting with the custom brush keeps its colour with the recent ones.
    #[test]
    fn painting_turns_the_tree_at_turn_speed() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-turn");
            decorated(&fx);
            fx.engine.borrow_mut().set(StatePatch {
                spin: Some(true),
                tinsel_color: Some("#ff8800".into()),
                ..StatePatch::default()
            });
            let h = Harness::new(&fx);
            h.view.tick(false);
            h.panel.handles().turn_speed.set_value(1.5);
            h.panel.ui.brushes[3].set_active(true); // custom tinsel
            h.view.press(400.0, 400.0, 30);
            assert!(!fx.engine.borrow().state().spin, "painting stops the spin");
            let yaw0 = fx.engine.borrow().state().yaw;
            h.view.motion(430.0, 420.0, true);
            h.view.paint_step(0.1);
            let yaw1 = fx.engine.borrow().state().yaw;
            assert!((yaw1 - (yaw0 + 0.15) % TAU).abs() < 1e-12, "{yaw0} -> {yaw1}");
            h.view.release(430.0, 420.0);
            assert_eq!(fx.engine.borrow().strands().len(), 1);
            assert_eq!(h.panel.handles().recent.colors(), vec!["#ff8800".to_string()]);
            // a lost release ends the strand too
            h.view.press(400.0, 400.0, 31);
            h.view.motion(440.0, 430.0, true);
            h.view.paint_step(0.0);
            h.view.motion(480.0, 450.0, false);
            assert_eq!(h.view.gesture.get(), Gesture::None);
        });
    }

    /// Dragging the sky turns the tree by `dx / 800 x 2.2 pi` and turns the spin off; a lifted ornament is put back when
    /// the drag is cancelled, and is moved when it is dropped on the tree.
    #[test]
    fn drag_turns_the_tree_and_moves_ornaments() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-drag");
            decorated(&fx);
            let h = Harness::new(&fx);
            h.view.tick(false);
            h.view.press(50.0, 83.0, 40);
            h.view.motion(52.0, 83.0, true);
            assert_eq!(fx.engine.borrow().state().yaw, 0.0, "3 px do not turn it");
            h.view.motion(150.0, 83.0, true);
            let want = (100.0 / 800.0 * PI * 2.2f64).rem_euclid(TAU);
            assert!((fx.engine.borrow().state().yaw - want).abs() < 1e-12);
            h.view.release(150.0, 83.0);
            fx.engine.borrow_mut().set(StatePatch {
                yaw: Some(0.0),
                ..StatePatch::default()
            });
            h.view.tick(false);

            let n = fx.engine.borrow().ornaments().len();
            let id = fx.engine.borrow().pick(74.5, 48.5).expect("an ornament");
            let (x, y) = (74.5 * 5.0, 48.5 * 25.0 / 3.0);
            h.view.press(x, y, 41);
            assert!(!h.view.motion(x + 3.0, y, true), "4 px do not lift it");
            assert!(h.view.motion(x + 6.0, y, true), "more do: the drag starts");
            assert_eq!(
                fx.engine.borrow().ornaments().len(),
                n - 1,
                "it is off the tree while carried"
            );
            h.view.dnd_failed(true);
            h.view.dnd_end();
            assert_eq!(fx.engine.borrow().ornaments().len(), n, "a cancelled drag puts it back");
            assert!(fx.engine.borrow().ornaments().iter().any(|o| o.id == id));

            h.view.tick(false);
            h.view.press(x, y, 42);
            assert!(h.view.motion(x + 10.0, y, true));
            assert!(h.view.dnd_motion(400.0, 283.0));
            assert!(!h.view.snap.borrow().is_empty(), "the snap outline shows");
            assert!(h.view.dnd_drop(400.0, 283.3));
            h.view.dnd_end();
            assert_eq!(fx.engine.borrow().ornaments().len(), n, "moved, not copied");
            assert!(h.view.snap.borrow().is_empty());
            assert_ne!(h.view.selected(), 0, "the moved ornament is selected");
        });
    }

    /// Without a compositor the ghost's window is cut to the ornament's shape: solid where the pointer holds it, nothing
    /// in the corners.
    #[test]
    fn the_ghost_has_the_ornaments_shape() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-ghost");
            let h = Harness::new(&fx);
            for k in [0, 8, 10] {
                h.view.begin_palette_drag(PALETTE[k].spec(2.2));
                let ghost = h.view.ghost().expect("a ghost");
                let (dx, dy) = ghost.device_offset();
                let shape = ghost_shape(&ghost).expect("a shape");
                let solid = |x, y| shape.contains_point(x, y);
                let (gw, gh) = (ghost.width(), ghost.height());
                let inside = (0..gh).flat_map(|y| (0..gw).map(move |x| (x, y)));
                assert!(inside.filter(|&(x, y)| solid(x, y)).count() > 20, "{k}: it shows");
                assert!((0..gh).all(|y| !solid(-1, y) && !solid(gw, y)), "{k}: in its window");
                assert!(!shape.contains_point(0, 0), "{k}: nothing in the corner");
                if k == 0 {
                    assert!(shape.contains_point(-dx as i32, -dy as i32), "solid where it is held");
                }
                h.view.dnd_end();
            }
        });
    }

    /// Pressing a chip without dragging hangs its ornament somewhere on the front, at the bauble size, and selects it.
    #[test]
    fn chip_click_places_somewhere() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-place");
            let h = Harness::new(&fx);
            h.view.tick(false);
            let hd = h.panel.handles();
            hd.bauble_size.set_value(3.0);
            hd.palette[1].button.clicked(); // gold bauble
            let e = fx.engine.borrow();
            assert_eq!(e.ornaments().len(), 1);
            let o = &e.ornaments()[0];
            assert_eq!((o.kind, o.color.as_str(), o.r), (OrnType::Bauble, "gold", 3.0));
            assert_eq!(h.view.selected(), o.id);
        });
    }

    #[test]
    fn names_follow_the_page() {
        let mut o = Engine::new(EngineOptions::default()).ornaments()[0].clone();
        o.kind = OrnType::Bauble;
        o.color = "teal".into();
        assert_eq!(name_of(&o), "teal bauble");
        o.kind = OrnType::Cane;
        assert_eq!(name_of(&o), "candy cane");
    }

    /// A broken pointer grab mid-stroke (a workspace switch, an unmap, another grab: the page's `pointercancel`) ends
    /// the strand: it is kept, and the tree stops turning and the strand stops growing.
    #[test]
    fn broken_grab_ends_the_stroke() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-grab");
            decorated(&fx);
            let h = Harness::new(&fx);
            h.view.tick(false);
            h.panel.ui.brushes[0].set_active(true);
            h.view.press(400.0, 400.0, 50);
            h.view.motion(440.0, 420.0, true);
            h.view.paint_step(0.05);
            let _: bool = h
                .view
                .widget()
                .emit_by_name("grab-broken-event", &[&gdk::Event::new(gdk::EventType::GrabBroken)]);
            assert_eq!(h.view.gesture.get(), Gesture::None, "the stroke is over");
            let (strands, pts) = {
                let e = fx.engine.borrow();
                (
                    e.strands().len(),
                    e.strands().iter().map(|s| s.pts.len()).sum::<usize>(),
                )
            };
            assert_eq!(strands, 1, "the strand painted so far is kept");
            let yaw = fx.engine.borrow().state().yaw;
            h.view.paint_step(0.1);
            h.view.tick(false);
            h.view.paint_step(0.1);
            assert_eq!(fx.engine.borrow().state().yaw, yaw, "the tree no longer turns");
            let after: usize = fx.engine.borrow().strands().iter().map(|s| s.pts.len()).sum();
            assert_eq!(after, pts, "the strand no longer grows");
        });
    }

    /// The page guards a chip's click with `dragMoved`: a click that ends a drag does not also place an ornament.
    #[test]
    fn chip_click_after_a_drag_places_nothing() {
        on_gtk_thread(|| {
            let fx = Fixture::new("tv-chipdrag");
            let h = Harness::new(&fx);
            h.view.tick(false);
            let chip = h.panel.handles().palette[0].button.clone();
            h.view.chip_drag_began();
            chip.clicked();
            assert!(fx.engine.borrow().ornaments().is_empty(), "the drag's click is ignored");
            chip.clicked();
            assert_eq!(fx.engine.borrow().ornaments().len(), 1, "the next click places one");
        });
    }
}
