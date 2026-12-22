//! The decorator's control panel: the header (Play / Pause) and the scrolled sections of `xl/page.html`'s `<aside>`
//! (controls at `:84-140`, wiring at `:190-262`), and the bindings between the controls and the shared engine.
//!
//! Every control reads and writes the engine (`StatePatch`) and calls `Saver::touch`. The panel follows the engine:
//! [`Panel::sync_if_changed`] (called every tick) compares the engine's state with what the widgets last showed, so a
//! change made elsewhere (the desklet's *Spin slowly* menu item, a drag on the tree, Task 18's interactions) shows up
//! in the controls. The widgets Task 18's tree view needs (palette, bauble size, selection box, brush, turn speed) are
//! in [`PanelHandles`].

pub(crate) mod font;

use std::cell::{Cell, RefCell};
use std::f64::consts::{PI, TAU};
use std::rc::Rc;
use std::time::Duration;

use engine::{
    Engine, LightColors, LightMode, ORN_COLOR_NAMES, OrnType, OrnamentSpec, SkyRate, State, StatePatch, StrandKind,
};
use gtk::gdk;
use gtk::prelude::*;

use crate::persist::Saver;

/// *Tidy <-> wild* rebuilds the tree: changes that arrive without a press (the wheel, the keyboard) apply once the
/// slider has been still this long. (Dragging applies on release, as `page.html:202` does on `change`.)
const MESSY_DEBOUNCE: Duration = Duration::from_millis(300);

/// Width the panel asks for.
pub(crate) const PANEL_W: i32 = 336;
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

/// A palette chip: the item and its button, which shows the ornament's preview (the tree view makes it draggable).
#[derive(Clone)]
pub struct PaletteChip {
    pub item: PaletteItem,
    pub button: gtk::Button,
}

/// A [`BrushSlot`] listener.
type BrushListener = Rc<dyn Fn(Option<&Brush>)>;
/// What pressing a recent colour does (set by the panel).
type PickColor = Rc<dyn Fn(&str)>;

/// The pressed brush, with change notification: the panel's brush buttons and the tree view (its cursor, and Esc
/// letting go of the brush) both set it, and both follow it.
#[derive(Default)]
pub struct BrushSlot {
    current: RefCell<Option<Brush>>,
    listeners: RefCell<Vec<BrushListener>>,
}

impl BrushSlot {
    pub fn get(&self) -> Option<Brush> {
        self.current.borrow().clone()
    }

    /// Set the brush and, when it changed, tell every listener (the panel's presses the matching button, or none).
    pub fn set(&self, brush: Option<Brush>) {
        if *self.current.borrow() == brush {
            return;
        }
        self.current.replace(brush.clone());
        let listeners: Vec<_> = self.listeners.borrow().clone();
        for f in listeners {
            f(brush.as_ref());
        }
    }

    /// `f` runs after every change. It must not keep a strong reference to what owns the slot.
    pub fn connect_changed(&self, f: impl Fn(Option<&Brush>) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }
}

/// The recent custom tinsel colours (`page.html:325-336`, `#trecent`): up to 8 swatches, newest first, kept in memory
/// for this window only. Pressing one uses that colour with the custom brush.
pub struct RecentColors {
    pub widget: gtk::Box,
    list: RefCell<Vec<String>>,
    on_pick: RefCell<Option<PickColor>>,
}

/// `page.html`: `recent.length = Math.min(recent.length, 8)`.
const RECENT_MAX: usize = 8;

impl RecentColors {
    fn new() -> Rc<RecentColors> {
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        widget.style_context().add_class("recent");
        Rc::new(RecentColors {
            widget,
            list: RefCell::new(Vec::new()),
            on_pick: RefCell::new(None),
        })
    }

    /// The colours shown, newest first.
    pub fn colors(&self) -> Vec<String> {
        self.list.borrow().clone()
    }

    /// `addRecent(h)`: put `hex` (a normalised `#rrggbb`) first; anything else is ignored.
    pub fn add(self: &Rc<Self>, hex: &str) {
        if !is_hex(hex) {
            return;
        }
        {
            let mut list = self.list.borrow_mut();
            list.retain(|c| c != hex);
            list.insert(0, hex.to_string());
            list.truncate(RECENT_MAX);
        }
        for child in self.widget.children() {
            self.widget.remove(&child);
        }
        for c in self.colors() {
            let b = gtk::Button::new();
            b.style_context().add_class("swatch-btn");
            b.set_tooltip_text(Some(&c));
            let sw = Swatch::new(16);
            sw.set_hex(&c);
            b.add(&sw.area);
            let w = Rc::downgrade(self);
            let hex = c.clone();
            b.connect_clicked(move |_| {
                let pick = w.upgrade().and_then(|r| r.on_pick.borrow().clone());
                if let Some(f) = pick {
                    f(&hex);
                }
            });
            b.show_all();
            self.widget.add(&b);
        }
    }

    /// The swatch buttons (tests).
    #[cfg(test)]
    pub fn buttons(&self) -> Vec<gtk::Button> {
        self.widget
            .children()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Button>().ok())
            .collect()
    }
}

/// `#rrggbb`.
fn is_hex(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// A small rounded square of one colour (`.swatch`), drawn by Cairo so no per-widget style sheet is needed.
#[derive(Clone)]
pub(crate) struct Swatch {
    pub(crate) area: gtk::DrawingArea,
    rgb: Rc<Cell<(f64, f64, f64)>>,
}

impl Swatch {
    fn new(size: i32) -> Swatch {
        let area = gtk::DrawingArea::new();
        area.set_size_request(size, size);
        area.set_valign(gtk::Align::Center);
        let rgb = Rc::new(Cell::new((0.31, 0.76, 1.0)));
        let c = rgb.clone();
        area.connect_draw(move |a, cr| {
            let (w, h) = (f64::from(a.allocated_width()), f64::from(a.allocated_height()));
            let (r, g, b) = c.get();
            rounded(cr, 0.5, 0.5, w - 1.0, h - 1.0, 3.0);
            cr.set_source_rgb(r, g, b);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.33);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            glib::Propagation::Stop
        });
        Swatch { area, rgb }
    }

    fn set_hex(&self, hex: &str) {
        if let Ok(c) = gdk::RGBA::parse(hex) {
            self.rgb.set((c.red(), c.green(), c.blue()));
            self.area.queue_draw();
        }
    }
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::FRAC_PI_2;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * FRAC_PI_2);
    cr.close_path();
}

/// The panel's widgets and values the tree view needs.
#[derive(Clone)]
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
    pub brush: Rc<BrushSlot>,
    /// *Decorate for me* and *Take all down*: the tree view lets go of the selection after them (`page.html:235-236`).
    pub auto: gtk::Button,
    pub clear: gtk::Button,
    /// The recent custom colours: painting with the custom brush adds its colour (`page.html:378`).
    pub recent: Rc<RecentColors>,
}

/// A slider with its value label; the label follows the slider whoever moves it.
pub(crate) struct Slider {
    pub(crate) scale: gtk::Scale,
    pub(crate) value: gtk::Label,
    pub(crate) fmt: fn(f64) -> String,
}

impl Slider {
    pub(crate) fn new(min: f64, max: f64, step: f64, digits: i32, fmt: fn(f64) -> String) -> Slider {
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
            let label = value.clone();
            scale.connect_value_changed(move |s| label.set_text(&fmt(s.value())));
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
pub(crate) struct Controls {
    pub(crate) play: gtk::Button,
    pub(crate) snow: Slider,
    pub(crate) bright: Slider,
    pub(crate) yaw: Slider,
    pub(crate) messy: Slider,
    pub(crate) twidth: Slider,
    pub(crate) spin: gtk::ToggleButton,
    pub(crate) lights: gtk::ToggleButton,
    pub(crate) strung: gtk::ToggleButton,
    pub(crate) tinsel: gtk::ToggleButton,
    pub(crate) icicles: gtk::ToggleButton,
    pub(crate) sky_events: gtk::ToggleButton,
    pub(crate) sky_rate: gtk::ComboBoxText,
    pub(crate) light_mode: gtk::ComboBoxText,
    pub(crate) light_colors: gtk::ComboBoxText,
    pub(crate) prehung: gtk::ComboBoxText,
    pub(crate) color: gtk::ColorButton,
    /// The swatch on *Custom tinsel* (`#tswatch`): the custom colour.
    pub(crate) tswatch: Swatch,
    pub(crate) brushes: Vec<gtk::ToggleButton>,
    pub(crate) auto: gtk::Button,
    pub(crate) clear: gtk::Button,
    pub(crate) undo: gtk::Button,
    pub(crate) clear_strands: gtk::Button,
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

/// What the panel needs from the window around it.
pub struct PanelEnv {
    pub engine: Rc<RefCell<Engine>>,
    pub saver: Rc<Saver>,
    /// The frame the tree view shows (what `stopSpin` freezes the yaw at).
    pub shown_fi: Box<dyn Fn() -> i64>,
    /// The tree view must draw again, even when paused.
    pub invalidate: Box<dyn Fn()>,
    /// Pause, shared with the app: the desklet's animation holds while it is set, also after the decorator closes. Not
    /// saved: the app starts playing.
    pub paused: Rc<Cell<bool>>,
}

/// The control panel. Build it with [`Panel::new`], put [`Panel::widget`] in the window.
pub struct Panel {
    env: PanelEnv,
    widget: gtk::Box,
    pub(crate) ui: Controls,
    handles: PanelHandles,
    /// The widgets are being set from the state: their handlers must not write back.
    syncing: Cell<bool>,
    /// *Tidy <-> wild* is being dragged: it applies on release.
    messy_drag: Cell<bool>,
    /// Counts the changes to *Tidy <-> wild* that wait for [`MESSY_DEBOUNCE`]; a timer applies only if it is the last.
    messy_wait: Cell<u32>,
    /// A debounced *Tidy <-> wild* change has not been applied yet.
    messy_pending: Cell<bool>,
    /// The state the widgets last showed.
    last_state: RefCell<Option<State>>,
}

impl Panel {
    pub fn new(env: PanelEnv) -> Rc<Panel> {
        let (ui, handles, widget) = build_panel();
        let panel = Rc::new(Panel {
            env,
            widget,
            ui,
            handles,
            syncing: Cell::new(false),
            messy_drag: Cell::new(false),
            messy_wait: Cell::new(0),
            messy_pending: Cell::new(false),
            last_state: RefCell::new(None),
        });
        panel.connect();
        panel.sync_if_changed();
        panel.show_play_label();
        panel
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.widget
    }

    pub fn handles(&self) -> PanelHandles {
        self.handles.clone()
    }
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

/// A muted note under a section's controls (`.small`).
fn small(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_line_wrap(true);
    l.set_max_width_chars(40);
    l.style_context().add_class("small");
    l
}

/// The largest a chip's picture is drawn (the page draws it the chip's width, and as tall as that makes it).
const CHIP_PIC_W: f64 = 56.0;
const CHIP_PIC_H: f64 = 56.0;

/// The palette chips (`buildPalette`): each ornament's preview, painted at the page's 9 × 15 px cell with a fixed
/// bauble radius of 1.9 (the candy cane with a heavier pen), above its name.
fn palette_chips() -> Vec<PaletteChip> {
    let mut atlas = render::Atlas::new(9.0, 15.0);
    PALETTE
        .iter()
        .map(|item| {
            let mut spec = item.spec(1.9);
            if item.kind != OrnType::Bauble {
                spec.r = None;
            }
            let cells = engine::ornaments::preview_ornament(&spec);
            let pic = crate::preview::paint(&cells, &mut atlas, 9, 15.0, item.kind == OrnType::Cane);
            let image = match pic.fitted(CHIP_PIC_W, CHIP_PIC_H) {
                Some(surface) => gtk::Image::from_surface(Some(&surface)),
                None => gtk::Image::new(),
            };
            image.set_size_request(-1, CHIP_PIC_H as i32);
            let label = gtk::Label::new(Some(item.label));
            let inner = gtk::Box::new(gtk::Orientation::Vertical, 2);
            inner.pack_start(&image, true, true, 0);
            inner.pack_start(&label, false, false, 0);
            let button = gtk::Button::new();
            button.add(&inner);
            button.style_context().add_class("chip");
            button.set_tooltip_text(Some(&format!(
                "Hang a {}",
                if item.kind == OrnType::Bauble {
                    format!("{} bauble", item.label)
                } else {
                    item.label.to_string()
                }
            )));
            PaletteChip { item: *item, button }
        })
        .collect()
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

/// Build the right-hand side: the header and the scrolled panel with all sections of `page.html`'s `<aside>`.
fn build_panel() -> (Controls, PanelHandles, gtk::Box) {
    // ---- Decorate
    let bauble_size = Slider::new(0.8, 4.0, 0.1, 1, fmt_size);
    bauble_size.set(2.2);
    let palette = palette_chips();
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
    selbox.add(&small("Drag it to move it. Delete removes it, Esc lets go."));
    // hidden until an ornament is selected; its contents are shown now, so showing the box shows them
    selbox.show_all();
    selbox.set_no_show_all(true);
    selbox.hide();

    let decorate = section("Decorate");
    decorate.add(&slider_row("Bauble size", &bauble_size));
    decorate.add(&grid(&chips, 4));
    decorate.add(&small(
        "Drag onto a branch, or press one to hang it somewhere on the front of the tree.",
    ));
    decorate.add(&grid(&[auto.upcast_ref(), clear.upcast_ref()], 2));

    // ---- Tinsel & lights brushes
    let tswatch = Swatch::new(11);
    let brushes: Vec<gtk::ToggleButton> = BRUSHES
        .iter()
        .enumerate()
        .map(|(k, (label, ..))| {
            if k != CUSTOM_BRUSH {
                return toggle(label);
            }
            // *Custom tinsel* shows its colour (`#tswatch`)
            let b = gtk::ToggleButton::new();
            let inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            inner.set_halign(gtk::Align::Center);
            inner.pack_start(&tswatch.area, false, false, 0);
            inner.pack_start(&gtk::Label::new(Some(label)), false, false, 0);
            b.add(&inner);
            b
        })
        .collect();
    let color = gtk::ColorButton::with_rgba(&gdk::RGBA::parse("#4fc3ff").unwrap_or(gdk::RGBA::WHITE));
    color.style_context().add_class("colorbtn");
    color.set_halign(gtk::Align::Start);
    let recent = RecentColors::new();
    let color_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    color_row.pack_start(&color, false, false, 0);
    color_row.pack_start(&recent.widget, true, true, 0);
    let twidth = Slider::new(1.0, 5.0, 1.0, 0, fmt_width);
    let turn_speed = Slider::new(0.2, 2.0, 0.05, 2, fmt_speed);
    turn_speed.set(0.8);
    let undo = gtk::Button::with_label("Undo strand");
    let clear_strands = gtk::Button::with_label("Remove painted");
    let brush_section = section("Tinsel & lights brushes");
    let brush_widgets: Vec<&gtk::Widget> = brushes.iter().map(|b| b.upcast_ref()).collect();
    brush_section.add(&grid(&brush_widgets, 3));
    brush_section.add(&row("Custom colour", &color_row, None));
    brush_section.add(&small(
        "Pick one, then press and hold on the tree. It turns while you hold; move up or down to wind the strand around it.",
    ));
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
        brush: Rc::new(BrushSlot::default()),
        auto: auto.clone(),
        clear: clear.clone(),
        recent,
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
        tswatch,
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

impl Panel {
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
                // keyboard, wheel: no drag, so wait for the slider to be still
                if !i.messy_drag.get() {
                    i.queue_messy();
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
                i.env.engine.borrow().state().tinsel_color.clone()
            } else {
                id.to_string()
            };
            i.apply_if_user(|| StatePatch {
                prehung_color: Some(value),
                ..StatePatch::default()
            });
        }));
        // a picked colour is used at once, and kept with the recent ones (`page.html:348-349`: `input`, `change`)
        ui.color.connect_color_set(cb!(self, |i, b| {
            i.on_custom_color(&hex_of(&b.rgba()));
            let hex = i.env.engine.borrow().state().tinsel_color.clone();
            i.handles.recent.add(&hex);
        }));
        {
            let w = Rc::downgrade(self);
            *self.handles.recent.on_pick.borrow_mut() = Some(Rc::new(move |hex: &str| {
                if let Some(i) = w.upgrade() {
                    i.on_custom_color(hex);
                }
            }));
        }
        // ---- brushes: one at a time, pressing the pressed one lets go (`setTool`); the buttons follow the slot
        for (idx, button) in ui.brushes.iter().enumerate() {
            button.connect_toggled(cb!(self, |i, b| i.on_brush(idx, b)));
        }
        {
            let w = Rc::downgrade(self);
            self.handles.brush.connect_changed(move |b| {
                if let Some(i) = w.upgrade() {
                    i.show_brush(b);
                }
            });
        }
        // ---- buttons
        ui.auto.connect_clicked(cb!(self, |i| {
            i.env.engine.borrow_mut().auto_decorate(0);
            i.changed();
        }));
        ui.clear.connect_clicked(cb!(self, |i| {
            i.env.engine.borrow_mut().clear_ornaments();
            i.changed();
        }));
        ui.undo.connect_clicked(cb!(self, |i| {
            i.env.engine.borrow_mut().undo_strand();
            i.changed();
        }));
        ui.clear_strands.connect_clicked(cb!(self, |i| {
            i.env.engine.borrow_mut().clear_strands();
            i.changed();
        }));
        ui.play
            .connect_clicked(cb!(self, |i| i.set_playing(i.env.paused.get())));
    }

    /// A setting was changed by the user (or the engine): save it and draw it.
    fn changed(&self) {
        self.env.saver.touch();
        (self.env.invalidate)();
    }

    /// Apply a control's patch, unless the control is being set from the state.
    fn apply_if_user(&self, patch: impl FnOnce() -> StatePatch) {
        if self.syncing.get() {
            return;
        }
        self.env.engine.borrow_mut().set(patch());
        self.changed();
    }

    /// *Tidy <-> wild* changed without a press (wheel, keyboard): apply once it has been still for
    /// [`MESSY_DEBOUNCE`].
    fn queue_messy(self: &Rc<Self>) {
        if self.syncing.get() {
            return;
        }
        let n = self.messy_wait.get().wrapping_add(1);
        self.messy_wait.set(n);
        self.messy_pending.set(true);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(MESSY_DEBOUNCE, move || {
            if let Some(p) = weak.upgrade()
                && p.messy_wait.get() == n
            {
                p.messy_pending.set(false);
                p.apply_messy();
            }
        });
    }

    /// The slider's value is the one to apply now (a release, or the debounce ran out).
    fn apply_messy_now(&self) {
        self.messy_wait.set(self.messy_wait.get().wrapping_add(1)); // cancels a waiting timer
        self.messy_pending.set(false);
        self.apply_messy();
    }

    /// *Tidy <-> wild* has a change the engine does not have yet.
    fn messy_busy(&self) -> bool {
        self.messy_drag.get() || self.messy_pending.get()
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

    /// Play / Pause. Shared with the app, so the desklet holds (or plays) after the decorator closes too.
    pub(crate) fn set_playing(&self, playing: bool) {
        self.env.paused.set(!playing);
        self.show_play_label();
        (self.env.invalidate)();
    }

    fn show_play_label(&self) {
        self.ui
            .play
            .set_label(if self.env.paused.get() { "Play" } else { "Pause" });
    }

    /// *Spin slowly* (`page.html:230-234`): on starts it (and plays); off is `stopSpin`.
    fn on_spin(&self, on: bool) {
        if self.syncing.get() {
            return;
        }
        if on {
            self.env.engine.borrow_mut().set(StatePatch {
                spin: Some(true),
                ..StatePatch::default()
            });
            if self.env.paused.get() {
                self.set_playing(true);
            }
        } else {
            self.stop_spin();
        }
        self.changed();
    }

    /// `stopSpin`: freeze the tree where it is (`yaw = yawAt(fi) mod 2 pi`, `spin = false`).
    fn stop_spin(&self) {
        let fi = (self.env.shown_fi)();
        let mut e = self.env.engine.borrow_mut();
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
        self.env.engine.borrow_mut().set(StatePatch {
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
        let this = Brush {
            kind: BRUSHES[idx].1,
            color: BRUSHES[idx].2,
        };
        let slot = &self.handles.brush;
        if button.is_active() {
            slot.set(Some(this));
        } else if slot.get().as_ref() == Some(&this) {
            slot.set(None);
        }
    }

    /// Press the button of `brush` and let go of the others (the slot changed, from here or from the tree view).
    fn show_brush(&self, brush: Option<&Brush>) {
        let was = self.syncing.replace(true);
        for (b, (_, kind, color)) in self.ui.brushes.iter().zip(BRUSHES) {
            b.set_active(brush.is_some_and(|x| x.kind == kind && x.color == color));
        }
        self.syncing.set(was);
    }

    /// Set every widget from `s`.
    fn sync(&self, s: &State) {
        let ui = &self.ui;
        self.syncing.set(true);
        ui.snow.set((s.snow * 100.0).round());
        ui.bright.set(s.brightness);
        ui.yaw.set(yaw_degrees(s.yaw));
        if !self.messy_busy() {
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
        ui.tswatch.set_hex(&s.tinsel_color);
        self.syncing.set(false);
    }

    /// Follow the engine when its state is not what the widgets showed last.
    pub fn sync_if_changed(&self) {
        let now = self.env.engine.borrow().state().clone();
        if self.last_state.borrow().as_ref() != Some(&now) {
            self.sync(&now);
            *self.last_state.borrow_mut() = Some(now);
        }
    }
}

/// *Tidy <-> wild* press: the drag has started.
fn cb_press(inner: &Rc<Panel>) -> impl Fn(&gtk::Scale, &gdk::EventButton) -> glib::Propagation + use<> {
    let w = Rc::downgrade(inner);
    move |_, _| {
        if let Some(i) = w.upgrade() {
            i.messy_drag.set(true);
        }
        glib::Propagation::Proceed
    }
}

/// *Tidy <-> wild* release: apply the value (`change` event).
fn cb_release(inner: &Rc<Panel>) -> impl Fn(&gtk::Scale, &gdk::EventButton) -> glib::Propagation + use<> {
    let w = Rc::downgrade(inner);
    move |_, _| {
        if let Some(i) = w.upgrade() {
            i.messy_drag.set(false);
            i.apply_messy_now();
        }
        glib::Propagation::Proceed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gtk_test::{Fixture, on_gtk_thread, pump};

    /// A panel with a fixed frame, an invalidation counter and a pause flag.
    struct Harness {
        panel: Rc<Panel>,
        fi: Rc<Cell<i64>>,
        paused: Rc<Cell<bool>>,
        invalidated: Rc<Cell<u32>>,
    }

    impl Harness {
        fn new(fx: &Fixture) -> Harness {
            Harness::with_paused(fx, false)
        }

        fn with_paused(fx: &Fixture, paused: bool) -> Harness {
            let (fi, paused, invalidated) = (
                Rc::new(Cell::new(4242)),
                Rc::new(Cell::new(paused)),
                Rc::new(Cell::new(0)),
            );
            let panel = Panel::new(PanelEnv {
                engine: fx.engine.clone(),
                saver: fx.saver.clone(),
                shown_fi: {
                    let fi = fi.clone();
                    Box::new(move || fi.get())
                },
                invalidate: {
                    let n = invalidated.clone();
                    Box::new(move || n.set(n.get() + 1))
                },
                paused: paused.clone(),
            });
            Harness {
                panel,
                fi,
                paused,
                invalidated,
            }
        }
    }

    fn patch(engine: &Rc<RefCell<Engine>>, p: StatePatch) {
        engine.borrow_mut().set(p);
    }

    #[test]
    fn controls_write_the_state() {
        on_gtk_thread(|| {
            let fx = Fixture::new("write");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            let d = Harness::new(&fx);
            let ui = &d.panel.ui;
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
            d.panel.on_custom_color("#ff8800");
            assert_eq!(engine.borrow().state().tinsel_color, "#ff8800");
            assert_eq!(engine.borrow().state().prehung_color, "#ff8800");
            assert!(
                ui.brushes[CUSTOM_BRUSH].is_active(),
                "picking a colour selects the custom brush"
            );
            // the state keeps a custom pre-hung colour, and the combo shows it as "Custom colour"
            d.panel.sync_if_changed();
            assert_eq!(ui.prehung.active_id().as_deref(), Some("custom"));
            assert!(saver.is_dirty());
        });
    }

    /// *Spin slowly* in the panel and the desklet's menu item are the same engine state.
    #[test]
    fn spin_agrees_with_the_engine() {
        on_gtk_thread(|| {
            let fx = Fixture::new("spin");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            let d = Harness::new(&fx);
            let ui = &d.panel.ui;
            assert!(!ui.spin.is_active());
            // the desklet's menu turns it on while the decorator is open
            patch(
                &engine,
                StatePatch {
                    spin: Some(true),
                    ..StatePatch::default()
                },
            );
            d.panel.sync_if_changed();
            assert!(ui.spin.is_active());
            // the panel turns it off: stopSpin keeps the view where it is
            let fi = d.fi.get();
            let at = engine.borrow().yaw_at(fi).rem_euclid(TAU);
            ui.spin.set_active(false);
            let s = engine.borrow().state().clone();
            assert!(!s.spin);
            assert!((s.yaw - at).abs() < 1e-12, "yaw {} vs {}", s.yaw, at);
            assert!(saver.is_dirty());
            // and on again (a paused view starts playing, as page.html does)
            d.panel.set_playing(false);
            ui.spin.set_active(true);
            assert!(engine.borrow().state().spin);
            assert!(!d.paused.get());
        });
    }

    #[test]
    fn brushes_are_exclusive() {
        on_gtk_thread(|| {
            let fx = Fixture::new("brush");
            let d = Harness::new(&fx);
            let b = &d.panel.ui.brushes;
            let current = || d.panel.handles.brush.get();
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

    /// Recent custom colours (`addRecent`): newest first, no repeats, at most 8; pressing one uses it with the custom
    /// brush (`setCustom(c, true)`), and the *Custom tinsel* swatch follows the colour.
    #[test]
    fn recent_colours_follow_the_page() {
        on_gtk_thread(|| {
            let fx = Fixture::new("recent");
            let d = Harness::new(&fx);
            let recent = d.panel.handles().recent;
            for k in 0..10 {
                recent.add(&format!("#0000{k:02x}"));
            }
            recent.add("#000003");
            recent.add("not a colour");
            let list = recent.colors();
            assert_eq!(list.len(), 8);
            assert_eq!(list[0], "#000003");
            assert_eq!(list[1], "#000009");
            assert_eq!(list.iter().filter(|c| *c == "#000003").count(), 1);
            assert_eq!(recent.buttons().len(), 8);
            recent.buttons()[1].clicked();
            assert_eq!(fx.engine.borrow().state().tinsel_color, "#000009");
            assert_eq!(
                d.panel.handles().brush.get(),
                Some(Brush {
                    kind: StrandKind::Tinsel,
                    color: "custom"
                })
            );
            assert!(d.panel.ui.brushes[CUSTOM_BRUSH].is_active());
            d.panel.sync_if_changed();
            assert_eq!(d.panel.ui.tswatch.rgb.get(), (0.0, 0.0, 9.0 / 255.0));
        });
    }

    /// Setting the brush slot from outside the panel (the tree view's Esc) presses or lets go of the buttons.
    #[test]
    fn brush_buttons_follow_the_slot() {
        on_gtk_thread(|| {
            let fx = Fixture::new("slot");
            let d = Harness::new(&fx);
            let slot = d.panel.handles().brush;
            let seen = Rc::new(Cell::new(0));
            let s = seen.clone();
            slot.connect_changed(move |_| s.set(s.get() + 1));
            d.panel.ui.brushes[1].set_active(true);
            assert_eq!(seen.get(), 1, "listeners hear the buttons");
            slot.set(None);
            assert!(d.panel.ui.brushes.iter().all(|b| !b.is_active()));
            slot.set(Some(Brush {
                kind: StrandKind::Lights,
                color: "",
            }));
            assert!(d.panel.ui.brushes[4].is_active());
            assert_eq!(seen.get(), 3);
        });
    }

    #[test]
    fn buttons_edit_the_tree() {
        on_gtk_thread(|| {
            let fx = Fixture::new("buttons");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            let d = Harness::new(&fx);
            let ui = &d.panel.ui;
            ui.auto.clicked();
            assert_eq!(engine.borrow().ornaments().len(), 64);
            ui.clear.clicked();
            assert!(engine.borrow().ornaments().is_empty());
            assert!(saver.is_dirty());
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

    /// *Tidy <-> wild* applies on release; a wheel or keyboard change waits until the slider is still (and then applies
    /// once, however many notches there were).
    #[test]
    fn tidy_wild_applies_on_release_and_debounces_the_wheel() {
        on_gtk_thread(|| {
            let fx = Fixture::new("messy");
            let engine = fx.engine.clone();
            let d = Harness::new(&fx);
            let p = &d.panel;
            let before = engine.borrow().state().messy;
            p.messy_drag.set(true); // the press
            p.ui.messy.scale.set_value(90.0);
            assert_eq!(p.ui.messy.value.text(), "90%", "the label follows the drag");
            pump(Duration::from_millis(450));
            assert_eq!(
                engine.borrow().state().messy,
                before,
                "the tree is not rebuilt while dragging, however long it takes"
            );
            // an unrelated change while dragging does not pull the slider back
            patch(
                &engine,
                StatePatch {
                    snow: Some(0.1),
                    ..StatePatch::default()
                },
            );
            p.sync_if_changed();
            assert_eq!(p.ui.messy.scale.value(), 90.0);
            // the release applies at once
            p.messy_drag.set(false);
            p.apply_messy_now();
            assert_eq!(engine.borrow().state().messy, 0.9);

            // wheel notches: nothing happens until 300 ms after the last one, then one change
            let v = Cell::new(0.9);
            let notches = |to: f64| {
                v.set(to);
                p.ui.messy.scale.set_value(to);
            };
            notches(80.0);
            pump(Duration::from_millis(150));
            notches(70.0);
            pump(Duration::from_millis(150));
            notches(60.0);
            pump(Duration::from_millis(150));
            assert_eq!(
                engine.borrow().state().messy,
                0.9,
                "still waiting 150 ms after the last notch"
            );
            // an unrelated change while waiting does not pull the slider back
            patch(
                &engine,
                StatePatch {
                    snow: Some(0.2),
                    ..StatePatch::default()
                },
            );
            p.sync_if_changed();
            assert_eq!(p.ui.messy.scale.value(), 60.0);
            pump(Duration::from_millis(250));
            assert_eq!(
                engine.borrow().state().messy,
                0.6,
                "applied once the slider has been still"
            );
            let _ = v;
        });
    }

    /// The cheap sliders stay live: no waiting for snow, brightness, turn and width.
    #[test]
    fn cheap_sliders_apply_at_once() {
        on_gtk_thread(|| {
            let fx = Fixture::new("cheap");
            let d = Harness::new(&fx);
            d.panel.ui.snow.scale.set_value(10.0);
            assert_eq!(fx.engine.borrow().state().snow, 0.1);
            d.panel.ui.yaw.scale.set_value(10.0);
            assert_eq!(fx.engine.borrow().state().yaw, 10.0 * PI / 180.0);
        });
    }

    /// Play / Pause is the app's flag: the panel writes it and shows it, and Play follows a paused start.
    #[test]
    fn play_pause_is_the_shared_flag() {
        on_gtk_thread(|| {
            let fx = Fixture::new("pause");
            let d = Harness::new(&fx);
            assert!(!d.paused.get());
            assert_eq!(d.panel.ui.play.label().as_deref(), Some("Pause"));
            d.panel.ui.play.clicked();
            assert!(d.paused.get());
            assert_eq!(d.panel.ui.play.label().as_deref(), Some("Play"));
            assert!(d.invalidated.get() > 0, "the view is told");
            d.panel.ui.play.clicked();
            assert!(!d.paused.get());
            // a panel built while paused shows Play
            let again = Harness::with_paused(&fx, true);
            assert_eq!(again.panel.ui.play.label().as_deref(), Some("Play"));
        });
    }
}
