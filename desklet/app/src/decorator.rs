//! The decorator window: a normal GTK3 window with the tree on the left and a scrollable control panel on the right,
//! mirroring the prototype's `xl/page.html` (controls at `:84-140`, wiring at `:190-262`).
//!
//! Every control reads and writes the shared engine (`StatePatch`) and calls `Saver::touch`. The panel follows the
//! engine: each 50 ms tick compares the engine's state with what the widgets last showed, so a change made elsewhere
//! (the desklet's *Spin slowly* menu item, a drag on the tree, Task 18's interactions) shows up in the controls.
//!
//! The tree view here is [`PreviewView`], display only: a second [`Renderer`] drawing the shared engine at the
//! desklet's 20 fps clock. Task 18 replaces it with the interactive `TreeView`; the widgets it needs from the panel
//! (palette, bauble size, selection box, brush, turn speed) are in [`PanelHandles`].

use std::cell::{Cell, RefCell};
use std::f64::consts::{PI, TAU};
use std::rc::Rc;
use std::time::Duration;

use engine::{
    Engine, LightColors, LightMode, ORN_COLOR_NAMES, OrnType, OrnamentSpec, SkyRate, State, StatePatch, StrandKind,
};
use gtk::gdk;
use gtk::prelude::*;
use render::{DamageMode, Renderer};

use crate::desklet::{WIN_H, WIN_W, frame_index_now, next_tick_delay_ms, paint_pixels, unix_ms_now};
use crate::persist::Saver;

/// The panel's CSS, loaded for this window only.
const STYLE: &str = include_str!("style.css");
/// The style class of the window; `style.css` only styles what is inside a window with it.
const STYLE_CLASS: &str = "xmas-deco";
/// Width the panel asks for.
const PANEL_W: i32 = 336;
/// `page.html`: `TW_NAMES`.
const TW_NAMES: [&str; 6] = ["", "thin", "light", "full", "thick", "fluffy"];

const LIGHT_MODES: [(&str, &str, LightMode); 6] = [
    ("mixed", "Mixed", LightMode::Mixed),
    ("chase", "Chase", LightMode::Chase),
    ("twinkle", "Twinkle", LightMode::Twinkle),
    ("pulse", "Breathe", LightMode::Pulse),
    ("warm", "Flicker", LightMode::Warm),
    ("steady", "Steady", LightMode::Steady),
];
const LIGHT_COLORS: [(&str, &str, LightColors); 4] = [
    ("multi", "Multicolour", LightColors::Multi),
    ("warm", "Warm white", LightColors::Warm),
    ("ice", "Icy blue", LightColors::Ice),
    ("gold", "Gold", LightColors::Gold),
];
const SKY_RATES: [(&str, &str, SkyRate); 3] = [
    ("rare", "Rare", SkyRate::Rare),
    ("sometimes", "Sometimes", SkyRate::Sometimes),
    ("often", "Often", SkyRate::Often),
];
/// The pre-hung tinsel colour presets; anything else in the state is "Custom colour".
const PREHUNG: [(&str, &str); 5] = [
    ("classic", "Gold & silver"),
    ("gold", "Gold"),
    ("silver", "Silver"),
    ("red", "Red"),
    ("custom", "Custom colour"),
];

/// One chip of the ornament palette (`page.html`: `PAL`).
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // read by Task 18's palette chips
pub struct PaletteItem {
    pub kind: OrnType,
    pub color: Option<&'static str>,
    pub stripes: bool,
    pub band: bool,
    pub label: &'static str,
}

impl PaletteItem {
    const fn plain(kind: OrnType, label: &'static str) -> PaletteItem {
        PaletteItem {
            kind,
            color: None,
            stripes: false,
            band: false,
            label,
        }
    }

    const fn bauble(color: &'static str) -> PaletteItem {
        PaletteItem {
            kind: OrnType::Bauble,
            color: Some(color),
            stripes: false,
            band: false,
            label: color,
        }
    }

    #[allow(dead_code)] // used by Task 18
    /// `specFor(p)`: baubles take the *Bauble size* slider's radius.
    pub fn spec(&self, bauble_size: f64) -> OrnamentSpec {
        OrnamentSpec {
            kind: self.kind,
            color: self.color.map(str::to_string),
            r: (self.kind == OrnType::Bauble).then_some(bauble_size),
            band: self.band,
            stripes: self.stripes,
            dots: false,
        }
    }
}

pub const PALETTE: [PaletteItem; 16] = [
    PaletteItem::bauble("red"),
    PaletteItem::bauble("gold"),
    PaletteItem::bauble("blue"),
    PaletteItem::bauble("silver"),
    PaletteItem::bauble("purple"),
    PaletteItem::bauble("teal"),
    PaletteItem {
        stripes: true,
        ..PaletteItem::bauble("pink")
    },
    PaletteItem {
        band: true,
        ..PaletteItem::bauble("copper")
    },
    PaletteItem::plain(OrnType::Bell, "bell"),
    PaletteItem::plain(OrnType::Star, "star"),
    PaletteItem::plain(OrnType::Flake, "snowflake"),
    PaletteItem::plain(OrnType::Ginger, "gingerbread"),
    PaletteItem::plain(OrnType::Cane, "candy cane"),
    PaletteItem::plain(OrnType::Heart, "heart"),
    PaletteItem::plain(OrnType::Drum, "drum"),
    PaletteItem::plain(OrnType::Pine, "pinecone"),
];

/// A painting brush (`page.html`: the pressed button of `#tools`): tinsel in a colour preset, or a light string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Brush {
    pub kind: StrandKind,
    /// A tinsel preset (`gold`, `silver`, `red`, `custom`), empty for lights.
    pub color: &'static str,
}

const BRUSHES: [(&str, StrandKind, &str); 5] = [
    ("Gold tinsel", StrandKind::Tinsel, "gold"),
    ("Silver tinsel", StrandKind::Tinsel, "silver"),
    ("Red tinsel", StrandKind::Tinsel, "red"),
    ("Custom tinsel", StrandKind::Tinsel, "custom"),
    ("Light string", StrandKind::Lights, ""),
];
/// Index of *Custom tinsel* in [`BRUSHES`].
const CUSTOM_BRUSH: usize = 3;

/// A palette chip: the item and its button (Task 18 draws the preview into it and makes it draggable).
#[derive(Clone)]
#[allow(dead_code)] // read by Task 18
pub struct PaletteChip {
    pub item: PaletteItem,
    pub button: gtk::Button,
}

/// The panel's widgets and values the tree view (Task 18) needs.
#[derive(Clone)]
#[allow(dead_code)] // read by Task 18's TreeView
pub struct PanelHandles {
    pub palette: Vec<PaletteChip>,
    /// *Bauble size* 0.8-4 (UI only, not saved).
    pub bauble_size: gtk::Scale,
    /// The *Selected* box, hidden until an ornament is selected.
    pub selbox: gtk::Box,
    pub selname: gtk::Label,
    pub selcol: gtk::ComboBoxText,
    pub selrm: gtk::Button,
    pub seldone: gtk::Button,
    /// *Turn speed* 0.2-2 (UI only): how fast the tree turns while painting a strand.
    pub turn_speed: gtk::Scale,
    /// The brush that is pressed, if any (UI only).
    pub brush: Rc<RefCell<Option<Brush>>>,
}

/// A slider with its value label; the label follows the slider whoever moves it.
struct Slider {
    scale: gtk::Scale,
    value: gtk::Label,
    fmt: fn(f64) -> String,
}

impl Slider {
    fn new(min: f64, max: f64, step: f64, digits: i32, fmt: fn(f64) -> String) -> Slider {
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
        scale.set_draw_value(false);
        scale.set_digits(digits);
        scale.set_hexpand(true);
        let value = gtk::Label::new(None);
        value.set_xalign(1.0);
        value.set_width_chars(7);
        value.style_context().add_class("value");
        value.set_text(&fmt(scale.value()));
        {
            let (s, label) = (scale.clone(), value.clone());
            scale.connect_value_changed(move |_| label.set_text(&fmt(s.value())));
        }
        Slider { scale, value, fmt }
    }

    /// Set the value (rounded to the slider's digits); the label shows it even when it did not change.
    fn set(&self, v: f64) {
        self.scale.set_value(v);
        self.value.set_text(&(self.fmt)(self.scale.value()));
    }
}

/// Everything the panel is made of, except what is in [`PanelHandles`].
struct Controls {
    play: gtk::Button,
    snow: Slider,
    bright: Slider,
    yaw: Slider,
    messy: Slider,
    twidth: Slider,
    spin: gtk::ToggleButton,
    lights: gtk::ToggleButton,
    strung: gtk::ToggleButton,
    tinsel: gtk::ToggleButton,
    icicles: gtk::ToggleButton,
    sky_events: gtk::ToggleButton,
    sky_rate: gtk::ComboBoxText,
    light_mode: gtk::ComboBoxText,
    light_colors: gtk::ComboBoxText,
    prehung: gtk::ComboBoxText,
    color: gtk::ColorButton,
    brushes: Vec<gtk::ToggleButton>,
    auto: gtk::Button,
    clear: gtk::Button,
    undo: gtk::Button,
    clear_strands: gtk::Button,
}

/// A weak-capturing signal handler: it does nothing once the decorator is gone, and (unlike a strong capture) it
/// makes no reference cycle between the window's widgets and its state.
macro_rules! cb {
    ($inner:expr, |$i:ident| $body:expr) => {{
        let w = Rc::downgrade($inner);
        move |_| {
            if let Some($i) = w.upgrade() {
                $body
            }
        }
    }};
    ($inner:expr, |$i:ident, $a:ident| $body:expr) => {{
        let w = Rc::downgrade($inner);
        move |$a| {
            if let Some($i) = w.upgrade() {
                $body
            }
        }
    }};
}

/// The display-only tree view: a second renderer on the shared engine, at the desklet's wall-clock frame index.
/// (Task 18 replaces it with `TreeView`.)
struct PreviewView {
    area: gtk::DrawingArea,
    /// `None` once the window is closed: its buffers are freed with the window, not with the last reference to it.
    renderer: Rc<RefCell<Option<Renderer>>>,
    engine: Rc<RefCell<Engine>>,
    last_fi: Cell<Option<i64>>,
    dirty: Cell<bool>,
}

impl PreviewView {
    fn new(engine: Rc<RefCell<Engine>>) -> PreviewView {
        let mut renderer = Renderer::new(WIN_W, WIN_H);
        renderer.set_damage_mode(DamageMode::Bounds);
        let renderer = Rc::new(RefCell::new(Some(renderer)));
        let area = gtk::DrawingArea::new();
        area.set_size_request(WIN_W as i32, WIN_H as i32);
        area.set_halign(gtk::Align::Center);
        area.set_valign(gtk::Align::Start);
        let r = renderer.clone();
        area.connect_draw(move |_, cr| {
            if let Some(renderer) = r.borrow().as_ref() {
                paint_pixels(renderer, cr);
            }
            glib::Propagation::Stop
        });
        PreviewView {
            area,
            renderer,
            engine,
            last_fi: Cell::new(None),
            dirty: Cell::new(true),
        }
    }

    /// The frame on screen (the clock's, before the first one is drawn).
    fn shown_fi(&self) -> i64 {
        self.last_fi.get().unwrap_or_else(frame_index_now)
    }

    /// A setting changed: draw again at the next tick, even when paused.
    fn invalidate(&self) {
        self.dirty.set(true);
    }

    /// Draw the current frame if it is new (playing) or something changed.
    fn tick(&self, playing: bool) {
        let fi = if playing { frame_index_now() } else { self.shown_fi() };
        if self.last_fi.get() == Some(fi) && !self.dirty.get() {
            return;
        }
        let mut renderer = self.renderer.borrow_mut();
        let Some(renderer) = renderer.as_mut() else { return };
        self.last_fi.set(Some(fi));
        self.dirty.set(false);
        let damage = renderer.draw(&mut self.engine.borrow_mut(), fi, None, &[]);
        for r in &damage.rects {
            self.area.queue_draw_area(r.x, r.y, r.w, r.h);
        }
    }

    /// Free the renderer's buffers.
    fn release(&self) {
        self.renderer.borrow_mut().take();
    }
}

struct Inner {
    window: gtk::Window,
    engine: Rc<RefCell<Engine>>,
    saver: Rc<Saver>,
    view: PreviewView,
    ui: Controls,
    handles: PanelHandles,
    /// Play / Pause of the tree view (not saved: the desklet always starts animated).
    playing: Cell<bool>,
    /// The widgets are being set from the state: their handlers must not write back.
    syncing: Cell<bool>,
    /// *Tidy ↔ wild* is being dragged: it applies on release.
    messy_drag: Cell<bool>,
    /// The state the widgets last showed.
    last_state: RefCell<Option<State>>,
    /// The stylesheet added for the screen, removed on close.
    css: Option<gtk::CssProvider>,
    closed: Cell<bool>,
    on_closed: RefCell<Vec<Box<dyn Fn()>>>,
}

/// The decorator window. Cheap to clone; the app keeps one while it is open.
#[derive(Clone)]
pub struct DecoratorWindow {
    inner: Rc<Inner>,
}

fn heading(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.style_context().add_class("heading");
    l
}

fn section(title: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.style_context().add_class("section");
    b.add(&heading(title));
    b
}

/// `label | widget | value`.
fn row(label: &str, widget: &impl IsA<gtk::Widget>, value: Option<&gtk::Label>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let l = gtk::Label::new(Some(label));
    l.set_xalign(0.0);
    l.set_width_chars(10);
    l.style_context().add_class("muted");
    b.pack_start(&l, false, false, 0);
    b.pack_start(widget, true, true, 0);
    if let Some(v) = value {
        b.pack_start(v, false, false, 0);
    }
    b
}

fn slider_row(label: &str, s: &Slider) -> gtk::Box {
    row(label, &s.scale, Some(&s.value))
}

/// Buttons in `per_line` equal columns.
fn grid(widgets: &[&gtk::Widget], per_line: usize) -> gtk::Grid {
    let g = gtk::Grid::new();
    g.set_column_homogeneous(true);
    g.set_row_spacing(6);
    g.set_column_spacing(6);
    for (i, w) in widgets.iter().enumerate() {
        g.attach(*w, (i % per_line) as i32, (i / per_line) as i32, 1, 1);
    }
    g
}

fn combo(items: &[(&str, &str)]) -> gtk::ComboBoxText {
    let c = gtk::ComboBoxText::new();
    for (id, label) in items {
        c.append(Some(id), label);
    }
    c.set_hexpand(true);
    c
}

fn toggle(label: &str) -> gtk::ToggleButton {
    gtk::ToggleButton::with_label(label)
}

/// `#rrggbb` of a colour button's colour.
fn hex_of(c: &gdk::RGBA) -> String {
    let ch = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", ch(c.red()), ch(c.green()), ch(c.blue()))
}

/// The tree's yaw as the *Turn* slider's whole degrees, 0..359 (`syncYaw`).
fn yaw_degrees(yaw: f64) -> f64 {
    (yaw.rem_euclid(TAU) * 180.0 / PI).round() % 360.0
}

fn fmt_percent(v: f64) -> String {
    format!("{}%", v.round())
}

fn fmt_degrees(v: f64) -> String {
    format!("{}°", v.round())
}

fn fmt_width(v: f64) -> String {
    let w = (v.round() as usize).min(5);
    format!("{w} {}", TW_NAMES[w])
}

fn fmt_brightness(v: f64) -> String {
    format!("{}%", (v * 100.0).round())
}

fn fmt_size(v: f64) -> String {
    format!("{v:.1}")
}

fn fmt_speed(v: f64) -> String {
    // `v.toFixed(2).replace(/0$/, '')`
    let s = format!("{v:.2}");
    s.strip_suffix('0').map_or(s.clone(), str::to_string)
}

impl DecoratorWindow {
    /// Build the window (not shown yet: see [`present`](Self::present)) and start its 20 fps tree view.
    pub fn new(engine: Rc<RefCell<Engine>>, saver: Rc<Saver>) -> DecoratorWindow {
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title("Christmas tree \u{2014} decorate");
        window.set_role("xmas-tree-decorator");
        window.style_context().add_class(STYLE_CLASS);
        let css = install_style();

        let view = PreviewView::new(engine.clone());
        let (ui, handles, panel) = build_panel();

        // the tree on the left (scrolls on a screen too small for it), the panel on the right
        let stage = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stage.style_context().add_class("stage");
        stage.pack_start(&view.area, false, false, 0);
        let left = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        left.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        left.set_shadow_type(gtk::ShadowType::None);
        left.set_min_content_width(320);
        left.set_min_content_height(320);
        left.set_propagate_natural_width(true);
        left.set_propagate_natural_height(true);
        left.set_margin_start(8);
        left.set_margin_end(8);
        left.set_margin_top(8);
        left.set_margin_bottom(8);
        left.add(&stage);

        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.pack_start(&left, true, true, 0);
        root.pack_start(&panel, false, false, 0);
        window.add(&root);
        window.set_default_size(default_width(), default_height());

        let inner = Rc::new(Inner {
            window,
            engine,
            saver,
            view,
            ui,
            handles,
            playing: Cell::new(true),
            syncing: Cell::new(false),
            messy_drag: Cell::new(false),
            last_state: RefCell::new(None),
            css,
            closed: Cell::new(false),
            on_closed: RefCell::new(Vec::new()),
        });
        inner.connect();
        inner.sync_if_changed();
        // the first frame is drawn before the window is shown
        inner.view.tick(true);
        inner.schedule();
        DecoratorWindow { inner }
    }

    /// Show the window if it is not shown, and bring it to the front.
    pub fn present(&self) {
        self.inner.window.show_all();
        self.inner.window.present();
    }

    /// `f` runs once when the window is closed (destroyed), after its tree view has let go of its renderer.
    pub fn connect_closed(&self, f: impl Fn() + 'static) {
        self.inner.on_closed.borrow_mut().push(Box::new(f));
    }

    /// Close the window as its close button does (tests).
    #[cfg(test)]
    pub fn close(&self) {
        // SAFETY: the window is not used after this, except through the checks the tests make
        unsafe { self.inner.window.destroy() };
    }

    /// The widgets Task 18's tree view works with.
    #[allow(dead_code)] // used by Task 18's TreeView
    pub fn panel_handles(&self) -> PanelHandles {
        self.inner.handles.clone()
    }
}

fn default_width() -> i32 {
    WIN_W as i32 + 16 + 16 + 2 + PANEL_W + 8
}

/// Tall enough for the tree and its frame, but not taller than the screen (the tree then scrolls).
fn default_height() -> i32 {
    let want = WIN_H as i32 + 16 + 16 + 2 + 8;
    let screen = gdk::Display::default()
        .and_then(|d| d.primary_monitor().or_else(|| d.monitor(0)))
        .map(|m| m.geometry().height());
    screen.map_or(want, |h| want.min((h - 90).max(480)))
}

/// Load `style.css`. GTK 3 applies a provider added to one widget's style context to that widget alone, not to its
/// children, so it is added for the screen; every selector in it starts with `window.xmas-deco`, so it styles this
/// window only, and the provider is removed when the window is closed.
fn install_style() -> Option<gtk::CssProvider> {
    let css = gtk::CssProvider::new();
    if let Err(e) = css.load_from_data(STYLE.as_bytes()) {
        eprintln!("xmas-tree: decorator style: {e}");
        return None;
    }
    let screen = gdk::Screen::default()?;
    gtk::StyleContext::add_provider_for_screen(&screen, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    Some(css)
}

/// Build the right-hand side: the header and the scrolled panel with all sections of `page.html`'s `<aside>`.
fn build_panel() -> (Controls, PanelHandles, gtk::Box) {
    // ---- Decorate
    let bauble_size = Slider::new(0.8, 4.0, 0.1, 1, fmt_size);
    bauble_size.set(2.2);
    let palette: Vec<PaletteChip> = PALETTE
        .iter()
        .map(|item| {
            let button = gtk::Button::with_label(item.label);
            button.style_context().add_class("chip");
            PaletteChip { item: *item, button }
        })
        .collect();
    let chips: Vec<&gtk::Widget> = palette.iter().map(|c| c.button.upcast_ref()).collect();
    let auto = gtk::Button::with_label("Decorate for me");
    let clear = gtk::Button::with_label("Take all down");

    let selbox = gtk::Box::new(gtk::Orientation::Vertical, 6);
    selbox.style_context().add_class("section");
    selbox.add(&heading("Selected"));
    let selname = gtk::Label::new(None);
    selname.set_xalign(0.0);
    let selcol = gtk::ComboBoxText::new();
    for c in ORN_COLOR_NAMES {
        selcol.append(Some(c), c);
    }
    selcol.set_hexpand(true);
    let selrm = gtk::Button::with_label("Remove");
    let seldone = gtk::Button::with_label("Done");
    selbox.add(&selname);
    selbox.add(&row("Colour", &selcol, None));
    selbox.add(&grid(&[selrm.upcast_ref(), seldone.upcast_ref()], 2));
    selbox.set_no_show_all(true);
    selbox.hide();

    let decorate = section("Decorate");
    decorate.add(&slider_row("Bauble size", &bauble_size));
    decorate.add(&grid(&chips, 4));
    decorate.add(&grid(&[auto.upcast_ref(), clear.upcast_ref()], 2));

    // ---- Tinsel & lights brushes
    let brushes: Vec<gtk::ToggleButton> = BRUSHES.iter().map(|(label, ..)| toggle(label)).collect();
    let color = gtk::ColorButton::with_rgba(&gdk::RGBA::parse("#4fc3ff").unwrap_or(gdk::RGBA::WHITE));
    color.style_context().add_class("colorbtn");
    color.set_halign(gtk::Align::Start);
    let twidth = Slider::new(1.0, 5.0, 1.0, 0, fmt_width);
    let turn_speed = Slider::new(0.2, 2.0, 0.05, 2, fmt_speed);
    turn_speed.set(0.8);
    let undo = gtk::Button::with_label("Undo strand");
    let clear_strands = gtk::Button::with_label("Remove painted");
    let brush_section = section("Tinsel & lights brushes");
    let brush_widgets: Vec<&gtk::Widget> = brushes.iter().map(|b| b.upcast_ref()).collect();
    brush_section.add(&grid(&brush_widgets, 3));
    brush_section.add(&row("Custom colour", &color, None));
    brush_section.add(&slider_row("Tinsel width", &twidth));
    brush_section.add(&slider_row("Turn speed", &turn_speed));
    brush_section.add(&grid(&[undo.upcast_ref(), clear_strands.upcast_ref()], 2));

    // ---- Turn
    let yaw = Slider::new(0.0, 360.0, 1.0, 0, fmt_degrees);
    let spin = toggle("Spin slowly");
    let turn = section("Turn");
    turn.add(&slider_row("Turn", &yaw));
    turn.add(&grid(&[spin.upcast_ref()], 1));

    // ---- Sky
    let snow = Slider::new(0.0, 100.0, 1.0, 0, fmt_percent);
    let sky_events = toggle("Auto sky events");
    let sky_rate = combo(&SKY_RATES.map(|(id, label, _)| (id, label)));
    let sky = section("Sky");
    sky.add(&slider_row("Snowfall", &snow));
    sky.add(&grid(&[sky_events.upcast_ref()], 1));
    sky.add(&row("How often", &sky_rate, None));

    // ---- Lights
    let lights = toggle("Lights on");
    let strung = toggle("Pre-strung lights");
    let light_mode = combo(&LIGHT_MODES.map(|(id, label, _)| (id, label)));
    let light_colors = combo(&LIGHT_COLORS.map(|(id, label, _)| (id, label)));
    let bright = Slider::new(0.2, 1.6, 0.05, 2, fmt_brightness);
    let lights_section = section("Lights");
    lights_section.add(&grid(&[lights.upcast_ref(), strung.upcast_ref()], 2));
    lights_section.add(&row("Pattern", &light_mode, None));
    lights_section.add(&row("Colours", &light_colors, None));
    lights_section.add(&slider_row("Brightness", &bright));

    // ---- Tree
    let messy = Slider::new(0.0, 100.0, 1.0, 0, fmt_percent);
    let prehung = combo(&PREHUNG);
    let tinsel = toggle("Pre-hung tinsel");
    let icicles = toggle("Icicles");
    let tree = section("Tree");
    tree.add(&slider_row("Tidy \u{2194} wild", &messy));
    tree.add(&row("Pre-hung colour", &prehung, None));
    tree.add(&grid(&[tinsel.upcast_ref(), icicles.upcast_ref()], 2));

    let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    body.style_context().add_class("panel-body");
    body.add(&selbox);
    for s in [&decorate, &brush_section, &turn, &sky, &lights_section, &tree] {
        body.add(s);
    }
    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_shadow_type(gtk::ShadowType::None);
    scroller.style_context().add_class("panel");
    scroller.add(&body);

    // ---- header: the title and Play / Pause stay in view above the scrolling sections
    let title = gtk::Label::new(None);
    title.set_markup("Christmas tree <span foreground=\"#f3c94f\">decorator</span>");
    title.set_xalign(0.0);
    title.style_context().add_class("title");
    let play = gtk::Button::with_label("Pause");
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header.set_margin_start(8);
    header.set_margin_end(12);
    header.set_margin_top(10);
    header.set_margin_bottom(6);
    header.pack_start(&title, true, true, 0);
    header.pack_start(&play, false, false, 0);

    let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    panel.set_size_request(PANEL_W, -1);
    panel.pack_start(&header, false, false, 0);
    panel.pack_start(&scroller, true, true, 0);

    let handles = PanelHandles {
        palette,
        bauble_size: bauble_size.scale.clone(),
        selbox,
        selname,
        selcol,
        selrm,
        seldone,
        turn_speed: turn_speed.scale.clone(),
        brush: Rc::new(RefCell::new(None)),
    };
    let ui = Controls {
        play,
        snow,
        bright,
        yaw,
        messy,
        twidth,
        spin,
        lights,
        strung,
        tinsel,
        icicles,
        sky_events,
        sky_rate,
        light_mode,
        light_colors,
        prehung,
        color,
        brushes,
        auto,
        clear,
        undo,
        clear_strands,
    };
    (ui, handles, panel)
}

/// The state-backed toggle buttons.
#[derive(Clone, Copy)]
enum Flag {
    Lights,
    Strung,
    Tinsel,
    Icicles,
    SkyEvents,
}

impl Flag {
    fn patch(self, on: bool) -> StatePatch {
        let mut p = StatePatch::default();
        match self {
            Flag::Lights => p.lights = Some(on),
            Flag::Strung => p.strung = Some(on),
            Flag::Tinsel => p.tinsel = Some(on),
            Flag::Icicles => p.icicles = Some(on),
            Flag::SkyEvents => p.sky_events = Some(on),
        }
        p
    }
}

impl Inner {
    /// Wire every control to the engine.
    fn connect(self: &Rc<Self>) {
        let ui = &self.ui;
        // ---- sliders that write the state as they move
        ui.snow
            .scale
            .connect_value_changed(cb!(self, |i, s| i.apply_if_user(|| StatePatch {
                snow: Some(s.value() / 100.0),
                ..StatePatch::default()
            })));
        ui.bright
            .scale
            .connect_value_changed(cb!(self, |i, s| i.apply_if_user(|| StatePatch {
                brightness: Some(s.value()),
                ..StatePatch::default()
            })));
        ui.yaw
            .scale
            .connect_value_changed(cb!(self, |i, s| i.apply_if_user(|| StatePatch {
                yaw: Some(s.value() * PI / 180.0),
                ..StatePatch::default()
            })));
        ui.twidth
            .scale
            .connect_value_changed(cb!(self, |i, s| i.apply_if_user(|| StatePatch {
                tinsel_width: Some(s.value()),
                ..StatePatch::default()
            })));
        // ---- Tidy <-> wild rebuilds the tree: applied on release, as page.html:202 does on `change`
        {
            let messy = &ui.messy.scale;
            messy.connect_button_press_event(cb_press(self));
            messy.connect_button_release_event(cb_release(self));
            messy.connect_value_changed(cb!(self, |i, _s| {
                // keyboard, wheel: no drag, so apply now
                if !i.messy_drag.get() {
                    i.apply_messy();
                }
            }));
        }
        // ---- toggles
        for (button, flag) in [
            (&ui.lights, Flag::Lights),
            (&ui.strung, Flag::Strung),
            (&ui.tinsel, Flag::Tinsel),
            (&ui.icicles, Flag::Icicles),
            (&ui.sky_events, Flag::SkyEvents),
        ] {
            button.connect_toggled(cb!(self, |i, b| {
                if matches!(flag, Flag::Lights) {
                    b.set_label(if b.is_active() { "Lights on" } else { "Lights off" });
                }
                i.apply_if_user(|| flag.patch(b.is_active()));
            }));
        }
        ui.spin.connect_toggled(cb!(self, |i, b| i.on_spin(b.is_active())));
        // ---- choices
        ui.sky_rate.connect_changed(cb!(self, |i, c| {
            let rate = c
                .active_id()
                .and_then(|id| SKY_RATES.iter().find(|r| r.0 == id))
                .map(|r| r.2);
            i.apply_if_user(|| StatePatch {
                sky_rate: rate,
                ..StatePatch::default()
            });
        }));
        ui.light_mode.connect_changed(cb!(self, |i, c| {
            let mode = c
                .active_id()
                .and_then(|id| LIGHT_MODES.iter().find(|r| r.0 == id))
                .map(|r| r.2);
            i.apply_if_user(|| StatePatch {
                light_mode: mode,
                ..StatePatch::default()
            });
        }));
        ui.light_colors.connect_changed(cb!(self, |i, c| {
            let col = c
                .active_id()
                .and_then(|id| LIGHT_COLORS.iter().find(|r| r.0 == id))
                .map(|r| r.2);
            i.apply_if_user(|| StatePatch {
                light_colors: col,
                ..StatePatch::default()
            });
        }));
        ui.prehung.connect_changed(cb!(self, |i, c| {
            let Some(id) = c.active_id() else { return };
            // "Custom colour" hangs the custom tinsel colour (`page.html:351`)
            let value = if id == "custom" {
                i.engine.borrow().state().tinsel_color.clone()
            } else {
                id.to_string()
            };
            i.apply_if_user(|| StatePatch {
                prehung_color: Some(value),
                ..StatePatch::default()
            });
        }));
        ui.color
            .connect_color_set(cb!(self, |i, b| i.on_custom_color(&hex_of(&b.rgba()))));
        // ---- brushes: one at a time, pressing the pressed one lets go (`setTool`)
        for (idx, button) in ui.brushes.iter().enumerate() {
            button.connect_toggled(cb!(self, |i, b| i.on_brush(idx, b)));
        }
        // ---- buttons
        ui.auto.connect_clicked(cb!(self, |i| {
            i.engine.borrow_mut().auto_decorate(0);
            i.changed();
        }));
        ui.clear.connect_clicked(cb!(self, |i| {
            i.engine.borrow_mut().clear_ornaments();
            i.changed();
        }));
        ui.undo.connect_clicked(cb!(self, |i| {
            i.engine.borrow_mut().undo_strand();
            i.changed();
        }));
        ui.clear_strands.connect_clicked(cb!(self, |i| {
            i.engine.borrow_mut().clear_strands();
            i.changed();
        }));
        ui.play.connect_clicked(cb!(self, |i| i.set_playing(!i.playing.get())));
        self.window.connect_destroy(cb!(self, |i, _w| i.on_destroy()));
    }

    /// A setting was changed by the user (or the engine): save it and draw it.
    fn changed(&self) {
        self.saver.touch();
        self.view.invalidate();
    }

    /// Apply a control's patch, unless the control is being set from the state.
    fn apply_if_user(&self, patch: impl FnOnce() -> StatePatch) {
        if self.syncing.get() {
            return;
        }
        self.engine.borrow_mut().set(patch());
        self.changed();
    }

    fn apply_messy(&self) {
        if self.syncing.get() {
            return;
        }
        let v = self.ui.messy.scale.value() / 100.0;
        self.apply_if_user(|| StatePatch {
            messy: Some(v),
            ..StatePatch::default()
        });
    }

    fn set_playing(&self, playing: bool) {
        self.playing.set(playing);
        self.ui.play.set_label(if playing { "Pause" } else { "Play" });
        self.view.invalidate();
    }

    /// *Spin slowly* (`page.html:230-234`): on starts it (and plays); off is `stopSpin`.
    fn on_spin(&self, on: bool) {
        if self.syncing.get() {
            return;
        }
        if on {
            self.engine.borrow_mut().set(StatePatch {
                spin: Some(true),
                ..StatePatch::default()
            });
            if !self.playing.get() {
                self.set_playing(true);
            }
        } else {
            self.stop_spin();
        }
        self.changed();
    }

    /// `stopSpin`: freeze the tree where it is (`yaw = yawAt(fi) mod 2 pi`, `spin = false`).
    fn stop_spin(&self) {
        let fi = self.view.shown_fi();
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

    /// `setCustom`: the tinsel colour, and the pre-hung tinsel when that is "Custom colour"; picking also selects the
    /// custom brush.
    fn on_custom_color(&self, hex: &str) {
        if self.syncing.get() {
            return;
        }
        let prehung_custom = self.ui.prehung.active_id().is_some_and(|id| id == "custom");
        self.engine.borrow_mut().set(StatePatch {
            tinsel_color: Some(hex.to_string()),
            prehung_color: prehung_custom.then(|| hex.to_string()),
            ..StatePatch::default()
        });
        self.changed();
        self.ui.brushes[CUSTOM_BRUSH].set_active(true);
    }

    fn on_brush(&self, idx: usize, button: &gtk::ToggleButton) {
        if self.syncing.get() {
            return;
        }
        let mut brush = self.handles.brush.borrow_mut();
        if button.is_active() {
            *brush = Some(Brush {
                kind: BRUSHES[idx].1,
                color: BRUSHES[idx].2,
            });
            drop(brush);
            self.syncing.set(true);
            for (k, b) in self.ui.brushes.iter().enumerate() {
                if k != idx {
                    b.set_active(false);
                }
            }
            self.syncing.set(false);
        } else if brush
            .as_ref()
            .is_some_and(|b| b.color == BRUSHES[idx].2 && b.kind == BRUSHES[idx].1)
        {
            *brush = None;
        }
    }

    fn on_destroy(&self) {
        self.closed.set(true);
        self.view.release();
        if let (Some(css), Some(screen)) = (&self.css, gdk::Screen::default()) {
            gtk::StyleContext::remove_provider_for_screen(&screen, css);
        }
        let callbacks = std::mem::take(&mut *self.on_closed.borrow_mut());
        for f in callbacks {
            f();
        }
    }

    /// Set every widget from `s`.
    fn sync(&self, s: &State) {
        let ui = &self.ui;
        self.syncing.set(true);
        ui.snow.set((s.snow * 100.0).round());
        ui.bright.set(s.brightness);
        ui.yaw.set(yaw_degrees(s.yaw));
        if !self.messy_drag.get() {
            ui.messy.set((s.messy * 100.0).round());
        }
        ui.twidth.set(f64::from(s.tinsel_width));
        for (button, on) in [
            (&ui.spin, s.spin),
            (&ui.lights, s.lights),
            (&ui.strung, s.strung),
            (&ui.tinsel, s.tinsel),
            (&ui.icicles, s.icicles),
            (&ui.sky_events, s.sky_events),
        ] {
            button.set_active(on);
        }
        ui.lights.set_label(if s.lights { "Lights on" } else { "Lights off" });
        ui.sky_rate
            .set_active_id(SKY_RATES.iter().find(|r| r.2 == s.sky_rate).map(|r| r.0));
        ui.light_mode
            .set_active_id(LIGHT_MODES.iter().find(|r| r.2 == s.light_mode).map(|r| r.0));
        ui.light_colors
            .set_active_id(LIGHT_COLORS.iter().find(|r| r.2 == s.light_colors).map(|r| r.0));
        // `page.html:226`: a preset, else "Custom colour"
        let prehung = PREHUNG
            .iter()
            .map(|r| r.0)
            .find(|id| *id != "custom" && *id == s.prehung_color)
            .unwrap_or("custom");
        ui.prehung.set_active_id(Some(prehung));
        if let Ok(c) = gdk::RGBA::parse(s.tinsel_color.as_str()) {
            ui.color.set_rgba(&c);
        }
        self.syncing.set(false);
    }

    /// Follow the engine when its state is not what the widgets showed last.
    fn sync_if_changed(&self) {
        let now = self.engine.borrow().state().clone();
        if self.last_state.borrow().as_ref() != Some(&now) {
            self.sync(&now);
            *self.last_state.borrow_mut() = Some(now);
        }
    }

    fn tick(&self) {
        self.sync_if_changed();
        self.view.tick(self.playing.get());
    }

    /// One-shot timer for the next 50 ms wall-clock boundary (as the desklet's), re-armed by every tick.
    fn schedule(self: &Rc<Self>) {
        let delay = next_tick_delay_ms(unix_ms_now());
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(delay), move || {
            let Some(me) = weak.upgrade() else { return };
            if me.closed.get() {
                return;
            }
            me.tick();
            me.schedule();
        });
    }
}

/// *Tidy <-> wild* press: the drag has started.
fn cb_press(inner: &Rc<Inner>) -> impl Fn(&gtk::Scale, &gdk::EventButton) -> glib::Propagation + use<> {
    let w = Rc::downgrade(inner);
    move |_, _| {
        if let Some(i) = w.upgrade() {
            i.messy_drag.set(true);
        }
        glib::Propagation::Proceed
    }
}

/// *Tidy <-> wild* release: apply the value (`change` event).
fn cb_release(inner: &Rc<Inner>) -> impl Fn(&gtk::Scale, &gdk::EventButton) -> glib::Propagation + use<> {
    let w = Rc::downgrade(inner);
    move |_, _| {
        if let Some(i) = w.upgrade() {
            i.messy_drag.set(false);
            i.apply_messy();
        }
        glib::Propagation::Proceed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gtk_test::on_gtk_thread;
    use crate::persist::AppPrefs;
    use engine::EngineOptions;

    /// An undecorated engine and a saver that writes under a scratch directory. On drop whatever the saver still
    /// has is written (so its debounce timer finds nothing left to do) and the directory is removed.
    struct Fixture {
        engine: Rc<RefCell<Engine>>,
        saver: Rc<Saver>,
        dir: std::path::PathBuf,
    }

    impl Fixture {
        fn new(tag: &str) -> Fixture {
            let dir = std::env::temp_dir().join(format!("xmas-tree-decorator-test-{}-{tag}", std::process::id()));
            let engine = Rc::new(RefCell::new(Engine::new(EngineOptions {
                seed: 2026,
                ornaments: 0,
            })));
            let saver = Saver::new(dir.join("tree.json"), engine.clone(), AppPrefs::default());
            Fixture { engine, saver, dir }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.saver.flush();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn pick(c: &gtk::ComboBoxText, id: Option<&str>) {
        c.set_active_id(id);
    }

    fn patch(engine: &Rc<RefCell<Engine>>, p: StatePatch) {
        engine.borrow_mut().set(p);
    }

    #[test]
    fn controls_reflect_state() {
        on_gtk_thread(|| {
            let fx = Fixture::new("reflect");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            patch(
                &engine,
                StatePatch {
                    snow: Some(0.2),
                    messy: Some(0.8),
                    light_mode: Some(LightMode::Chase),
                    tinsel_width: Some(4.0),
                    sky_rate: Some(SkyRate::Often),
                    brightness: Some(1.25),
                    light_colors: Some(LightColors::Ice),
                    prehung_color: Some("silver".into()),
                    icicles: Some(true),
                    lights: Some(false),
                    ..StatePatch::default()
                },
            );
            let d = DecoratorWindow::new(engine.clone(), saver.clone());
            let ui = &d.inner.ui;
            assert_eq!(ui.snow.scale.value(), 20.0);
            assert_eq!(ui.snow.value.text(), "20%");
            assert_eq!(ui.messy.scale.value(), 80.0);
            assert_eq!(ui.messy.value.text(), "80%");
            assert_eq!(ui.light_mode.active_id().as_deref(), Some("chase"));
            assert_eq!(ui.twidth.scale.value(), 4.0);
            assert_eq!(ui.twidth.value.text(), "4 thick");
            assert_eq!(ui.sky_rate.active_id().as_deref(), Some("often"));
            assert_eq!(ui.bright.scale.value(), 1.25);
            assert_eq!(ui.bright.value.text(), "125%");
            assert_eq!(ui.light_colors.active_id().as_deref(), Some("ice"));
            assert_eq!(ui.prehung.active_id().as_deref(), Some("silver"));
            assert!(ui.icicles.is_active());
            assert!(!ui.lights.is_active());
            assert_eq!(ui.lights.label().as_deref(), Some("Lights off"));
            assert!(!saver.is_dirty(), "showing the state is not a change");

            // toggling Icicles changes the engine and marks the saver dirty
            ui.icicles.set_active(false);
            assert!(!engine.borrow().state().icicles);
            assert!(saver.is_dirty());
        });
    }

    #[test]
    fn controls_write_the_state() {
        on_gtk_thread(|| {
            let fx = Fixture::new("write");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            let d = DecoratorWindow::new(engine.clone(), saver.clone());
            let ui = &d.inner.ui;
            ui.snow.scale.set_value(35.0);
            assert_eq!(engine.borrow().state().snow, 0.35);
            ui.bright.scale.set_value(0.6);
            assert_eq!(engine.borrow().state().brightness, 0.6);
            ui.yaw.scale.set_value(90.0);
            assert_eq!(engine.borrow().state().yaw, 90.0 * PI / 180.0);
            ui.twidth.scale.set_value(5.0);
            assert_eq!(engine.borrow().state().tinsel_width, 5);
            assert_eq!(ui.twidth.value.text(), "5 fluffy");
            ui.light_mode.set_active_id(Some("pulse"));
            assert_eq!(engine.borrow().state().light_mode, LightMode::Pulse);
            ui.light_colors.set_active_id(Some("gold"));
            assert_eq!(engine.borrow().state().light_colors, LightColors::Gold);
            ui.sky_rate.set_active_id(Some("sometimes"));
            assert_eq!(engine.borrow().state().sky_rate, SkyRate::Sometimes);
            ui.prehung.set_active_id(Some("red"));
            assert_eq!(engine.borrow().state().prehung_color, "red");
            for (button, get) in [
                (&ui.lights, (|s: &State| s.lights) as fn(&State) -> bool),
                (&ui.strung, |s| s.strung),
                (&ui.tinsel, |s| s.tinsel),
                (&ui.icicles, |s| s.icicles),
                (&ui.sky_events, |s| s.sky_events),
            ] {
                let before = get(engine.borrow().state());
                button.set_active(!before);
                assert_eq!(get(engine.borrow().state()), !before);
            }
            assert_eq!(ui.lights.label().as_deref(), Some("Lights off"));

            // Custom colour: the tinsel colour, and the pre-hung tinsel when it is "Custom colour"
            ui.prehung.set_active_id(Some("custom"));
            assert_eq!(engine.borrow().state().prehung_color, "#4fc3ff");
            d.inner.on_custom_color("#ff8800");
            assert_eq!(engine.borrow().state().tinsel_color, "#ff8800");
            assert_eq!(engine.borrow().state().prehung_color, "#ff8800");
            assert!(
                ui.brushes[CUSTOM_BRUSH].is_active(),
                "picking a colour selects the custom brush"
            );
            // the state keeps a custom pre-hung colour, and the combo shows it as "Custom colour"
            d.inner.sync_if_changed();
            assert_eq!(ui.prehung.active_id().as_deref(), Some("custom"));
            assert!(saver.is_dirty());
        });
    }

    /// Every control that shows on the tree changes the picture the view draws (paused on one frame, so only the
    /// control can be the reason).
    #[test]
    fn controls_change_the_picture() {
        on_gtk_thread(|| {
            let fx = Fixture::new("picture");
            let engine = fx.engine.clone();
            engine.borrow_mut().auto_decorate(0);
            let d = DecoratorWindow::new(engine.clone(), fx.saver.clone());
            let i = &d.inner;
            i.set_playing(false);
            i.view.last_fi.set(Some(4242));
            let picture = |i: &Inner| {
                i.view.tick(false);
                i.view.renderer.borrow().as_ref().expect("renderer").pixels().to_vec()
            };
            let seen = RefCell::new(picture(i));
            let check = |name: &str, act: &dyn Fn(&Controls)| {
                act(&i.ui);
                let now = picture(i);
                assert!(now != *seen.borrow(), "{name} did not change the picture");
                *seen.borrow_mut() = now;
            };
            check("snow", &|u| u.snow.scale.set_value(0.0));
            check("brightness", &|u| u.bright.scale.set_value(0.4));
            check("turn", &|u| u.yaw.scale.set_value(120.0));
            check("tidy-wild", &|u| u.messy.scale.set_value(95.0));
            check("tinsel width", &|u| u.twidth.scale.set_value(5.0));
            check("lights", &|u| u.lights.set_active(false));
            check("lights", &|u| u.lights.set_active(true));
            check("pattern", &|u| pick(&u.light_mode, Some("chase")));
            check("light colours", &|u| pick(&u.light_colors, Some("ice")));
            check("pre-strung lights", &|u| u.strung.set_active(false));
            check("pre-hung colour", &|u| pick(&u.prehung, Some("red")));
            check("pre-hung tinsel", &|u| u.tinsel.set_active(false));
            check("icicles", &|u| u.icicles.set_active(false));
            check("spin", &|u| u.spin.set_active(true));
            check("decorate for me", &|u| u.auto.clicked());
            check("take all down", &|u| u.clear.clicked());
            // painted strands: *Undo strand* takes the last one off, *Remove painted* all of them
            let paint = |kind| {
                let mut e = engine.borrow_mut();
                let id = e.begin_strand(kind, "gold", None);
                for (col, row) in [(70.0, 60.0), (80.0, 62.0), (90.0, 60.0), (95.0, 64.0)] {
                    e.extend_strand(id, col, row);
                }
                e.end_strand(id);
            };
            paint(StrandKind::Tinsel);
            paint(StrandKind::Lights);
            assert_eq!(engine.borrow().strands().len(), 2, "the test strands are painted");
            i.view.invalidate();
            *seen.borrow_mut() = picture(i);
            check("undo strand", &|u| u.undo.clicked());
            assert_eq!(engine.borrow().strands().len(), 1);
            check("remove painted", &|u| u.clear_strands.clicked());
            assert!(engine.borrow().strands().is_empty());
            // Pause holds the frame: nothing changes without a control
            let held = picture(i);
            assert!(picture(i) == held);
        });
    }

    #[test]
    fn tidy_wild_applies_on_release() {
        on_gtk_thread(|| {
            let fx = Fixture::new("messy");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            let d = DecoratorWindow::new(engine.clone(), saver);
            let i = &d.inner;
            let before = engine.borrow().state().messy;
            i.messy_drag.set(true); // the press
            i.ui.messy.scale.set_value(90.0);
            assert_eq!(i.ui.messy.value.text(), "90%", "the label follows the drag");
            assert_eq!(
                engine.borrow().state().messy,
                before,
                "the tree is not rebuilt while dragging"
            );
            // an unrelated change while dragging does not pull the slider back
            patch(
                &engine,
                StatePatch {
                    snow: Some(0.1),
                    ..StatePatch::default()
                },
            );
            i.sync_if_changed();
            assert_eq!(i.ui.messy.scale.value(), 90.0);
            // the release
            i.messy_drag.set(false);
            i.apply_messy();
            assert_eq!(engine.borrow().state().messy, 0.9);
            // keyboard / wheel (no drag): applied at once
            i.ui.messy.scale.set_value(10.0);
            assert_eq!(engine.borrow().state().messy, 0.1);
        });
    }

    /// *Spin slowly* in the panel and the desklet's menu item are the same engine state.
    #[test]
    fn spin_agrees_with_the_engine() {
        on_gtk_thread(|| {
            let fx = Fixture::new("spin");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            let d = DecoratorWindow::new(engine.clone(), saver.clone());
            let ui = &d.inner.ui;
            assert!(!ui.spin.is_active());
            // the desklet's menu turns it on while the decorator is open
            patch(
                &engine,
                StatePatch {
                    spin: Some(true),
                    ..StatePatch::default()
                },
            );
            d.inner.sync_if_changed();
            assert!(ui.spin.is_active());
            // the panel turns it off: stopSpin keeps the view where it is
            let fi = d.inner.view.shown_fi();
            let at = engine.borrow().yaw_at(fi).rem_euclid(TAU);
            ui.spin.set_active(false);
            let s = engine.borrow().state().clone();
            assert!(!s.spin);
            assert!((s.yaw - at).abs() < 1e-12, "yaw {} vs {}", s.yaw, at);
            assert!(saver.is_dirty());
            // and on again (a paused view starts playing, as page.html does)
            d.inner.set_playing(false);
            ui.spin.set_active(true);
            assert!(engine.borrow().state().spin);
            assert!(d.inner.playing.get());
        });
    }

    #[test]
    fn brushes_are_exclusive() {
        on_gtk_thread(|| {
            let fx = Fixture::new("brush");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            let d = DecoratorWindow::new(engine, saver);
            let b = &d.inner.ui.brushes;
            let current = || d.inner.handles.brush.borrow().clone();
            assert_eq!(current(), None);
            b[0].set_active(true);
            assert_eq!(
                current(),
                Some(Brush {
                    kind: StrandKind::Tinsel,
                    color: "gold"
                })
            );
            b[4].set_active(true);
            assert!(!b[0].is_active(), "pressing another lets the first go");
            assert_eq!(current().map(|x| x.kind), Some(StrandKind::Lights));
            b[4].set_active(false);
            assert_eq!(current(), None, "pressing the pressed one lets go");
        });
    }

    #[test]
    fn buttons_edit_the_tree() {
        on_gtk_thread(|| {
            let fx = Fixture::new("buttons");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            let d = DecoratorWindow::new(engine.clone(), saver.clone());
            let ui = &d.inner.ui;
            ui.auto.clicked();
            assert_eq!(engine.borrow().ornaments().len(), 64);
            ui.clear.clicked();
            assert!(engine.borrow().ornaments().is_empty());
            assert!(saver.is_dirty());
            // Play / Pause is the view's, not the engine's
            ui.play.clicked();
            assert!(!d.inner.playing.get());
            assert_eq!(ui.play.label().as_deref(), Some("Play"));
            ui.play.clicked();
            assert!(d.inner.playing.get());
        });
    }

    /// Closing runs the callback once, and frees the view's renderer even while the window object lives on.
    #[test]
    fn closing_runs_the_callback_and_frees_the_renderer() {
        on_gtk_thread(|| {
            let fx = Fixture::new("close");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            let d = DecoratorWindow::new(engine, saver);
            let closed = Rc::new(Cell::new(0));
            let c = closed.clone();
            d.connect_closed(move || c.set(c.get() + 1));
            assert!(d.inner.view.renderer.borrow().is_some());
            d.close();
            assert_eq!(closed.get(), 1);
            assert!(d.inner.view.renderer.borrow().is_none());
            d.inner.tick(); // a late tick draws nothing and does not panic
        });
    }

    #[test]
    fn palette_specs_follow_the_bauble_size() {
        assert_eq!(PALETTE.len(), 16);
        let red = PALETTE[0].spec(3.0);
        assert_eq!(
            (red.kind, red.color.as_deref(), red.r),
            (OrnType::Bauble, Some("red"), Some(3.0))
        );
        let bell = PALETTE[8].spec(3.0);
        assert_eq!((bell.kind, bell.r), (OrnType::Bell, None));
        assert!(PALETTE[6].spec(2.0).stripes && PALETTE[7].spec(2.0).band);
    }

    #[test]
    fn formatting_follows_the_page() {
        assert_eq!(fmt_speed(0.8), "0.8");
        assert_eq!(fmt_speed(0.25), "0.25");
        assert_eq!(fmt_speed(2.0), "2.0");
        assert_eq!(fmt_width(1.0), "1 thin");
        assert_eq!(fmt_brightness(1.0), "100%");
        assert_eq!(yaw_degrees(-PI / 2.0), 270.0);
        assert_eq!(yaw_degrees(TAU), 0.0);
        assert_eq!(hex_of(&gdk::RGBA::new(1.0, 0.5, 0.0, 1.0)), "#ff8000");
    }
}
