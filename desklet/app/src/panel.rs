//! The decorator's control panel: a red-lacquered chest of decorations beside the tree. Its head has the title and Play /
//! Pause, its drawers the controls of `xl/page.html`'s `<aside>` (`:84-140`, wiring at `:190-262`), a gift tag the
//! selected ornament, and its foot *Decorate for me* and *Take all down*. This file says what is in it and binds the
//! controls to the shared engine; how they look, move and answer is in `panel/parts.rs`, `panel/stitch.rs` and
//! `style.css`.
//!
//! Every control reads and writes the engine (`StatePatch`) and calls `Saver::touch`. The panel follows the engine:
//! [`Panel::sync_if_changed`] (called every tick) compares the engine's state with what the widgets last showed, so a
//! change made elsewhere (the desklet's *Spin slowly* menu item, a drag on the tree) shows up in the controls. The
//! widgets the tree view needs (palette, bauble size, the tag, brush, turn speed) are in [`PanelHandles`].

pub(crate) mod font;
mod parts;
mod stitch;

use std::cell::{Cell, RefCell};
use std::f64::consts::{PI, TAU};
use std::rc::Rc;
use std::time::Duration;

use engine::{
    Engine, LightColors, LightMode, ORN_COLOR_NAMES, OrnType, Ornament, OrnamentSpec, SkyRate, State, StatePatch,
    StrandKind,
};
use gtk::gdk;
use gtk::prelude::*;

use crate::persist::Saver;
pub(crate) use parts::Choice;
use parts::{Drawer, Drawers, Flash, Key, Latch, Slider, class, describe, grid, hbox, label, vbox};
use render::Atlas;
use stitch::{Band, PlayIcon, Swatch};

/// *Tidy <-> wild* rebuilds the tree: changes that arrive without a press (the wheel, the keyboard) apply once the
/// slider has been still this long. (Dragging applies on release, as `page.html:202` does on `change`.)
const MESSY_DEBOUNCE: Duration = Duration::from_millis(300);

/// Width the panel asks for.
pub(crate) const PANEL_W: i32 = 360;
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
/// The light schemes: id, name, whole name, and the bulbs on its key.
const LIGHT_COLORS: [(&str, &str, &str, LightColors, [u32; 4]); 4] = [
    (
        "multi",
        "Multi",
        "Multicolour",
        LightColors::Multi,
        [0xff5a4e, 0xffc94a, 0x4fd37e, 0x4fa8ff],
    ),
    (
        "warm",
        "Warm",
        "Warm white",
        LightColors::Warm,
        [0xffd9a0, 0xffe4b8, 0xffd9a0, 0xffe4b8],
    ),
    (
        "ice",
        "Icy",
        "Icy blue",
        LightColors::Ice,
        [0xffffff, 0x8fd3ff, 0x8fd3ff, 0xffffff],
    ),
    (
        "gold",
        "Gold",
        "Gold",
        LightColors::Gold,
        [0xffc94a, 0xffe9b0, 0xffc94a, 0xffe9b0],
    ),
];
const SKY_RATES: [(&str, &str, SkyRate); 3] = [
    ("rare", "Rare", SkyRate::Rare),
    ("sometimes", "Sometimes", SkyRate::Sometimes),
    ("often", "Often", SkyRate::Often),
];
/// The pre-hung tinsel colour presets (id, name, whole name); anything else in the state is "Custom colour".
const PREHUNG: [(&str, &str, &str); 5] = [
    ("classic", "Mixed", "Gold & silver"),
    ("gold", "Gold", "Gold"),
    ("silver", "Silver", "Silver"),
    ("red", "Red", "Red"),
    ("custom", "Custom", "Custom colour"),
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

/// The brushes: name, whole name, kind, tinsel preset.
const BRUSHES: [(&str, &str, StrandKind, &str); 5] = [
    ("Gold", "Gold tinsel", StrandKind::Tinsel, "gold"),
    ("Silver", "Silver tinsel", StrandKind::Tinsel, "silver"),
    ("Red", "Red tinsel", StrandKind::Tinsel, "red"),
    ("Custom", "Custom tinsel", StrandKind::Tinsel, "custom"),
    ("Lights", "Light string", StrandKind::Lights, ""),
];
/// Index of *Custom tinsel* in [`BRUSHES`].
const CUSTOM_BRUSH: usize = 3;

/// A palette chip: the item and its button, which shows the ornament's preview (the tree view makes it draggable).
#[derive(Clone)]
pub struct PaletteChip {
    pub item: PaletteItem,
    pub button: gtk::Button,
    picture: gtk::Image,
    hung: Rc<Flash>,
}

impl PaletteChip {
    /// The ornament went from its compartment to the tree: it hops out, and the next one drops in.
    pub fn hung(&self) {
        self.hung.play(&self.picture, "hung", 440);
    }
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
        let widget = hbox(2, "recent");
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
            class(&b, "swatch");
            b.set_tooltip_text(Some(&c));
            describe(&b, &format!("Use custom tinsel colour {c}"));
            b.set_valign(gtk::Align::Center);
            let sw = Swatch::new(14, 20);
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

/// The panel's widgets and values the tree view needs.
#[derive(Clone)]
pub struct PanelHandles {
    pub palette: Vec<PaletteChip>,
    /// *Bauble size* 0.8-4 (UI only, not saved).
    pub bauble_size: gtk::Scale,
    /// The gift tag of the selected ornament: it slides up when one is selected.
    pub selbox: gtk::Revealer,
    pub selname: gtk::Label,
    pub selcol: Rc<Choice>,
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

/// Everything the panel is made of, except what is in [`PanelHandles`].
pub(crate) struct Controls {
    pub(crate) play: Key,
    play_icon: PlayIcon,
    band: Band,
    pub(crate) drawers: Rc<Drawers>,
    pub(crate) snow: Slider,
    pub(crate) bright: Slider,
    pub(crate) yaw: Slider,
    pub(crate) messy: Slider,
    pub(crate) twidth: Slider,
    pub(crate) spin: Latch,
    pub(crate) lights: Latch,
    pub(crate) strung: Latch,
    pub(crate) tinsel: Latch,
    pub(crate) icicles: Latch,
    pub(crate) sky_events: Latch,
    pub(crate) sky_rate: Rc<Choice>,
    pub(crate) light_mode: Rc<Choice>,
    pub(crate) light_colors: Rc<Choice>,
    pub(crate) prehung: Rc<Choice>,
    /// Opens the colour chooser for the custom tinsel colour.
    pub(crate) color: Key,
    /// The swatch on it (`#tswatch`): the custom colour.
    pub(crate) tswatch: Swatch,
    /// The tinsel in the custom colour, on the brush's key and on the pre-hung colour's.
    custom_pics: [gtk::Image; 2],
    pub(crate) brushes: Vec<Latch>,
    pub(crate) auto: Key,
    /// *Take all down*, and after it *Put it all back*.
    pub(crate) clear: Key,
    pub(crate) undo: Key,
    pub(crate) clear_strands: Key,
}

/// The drawer with the brushes in it.
const STRINGS_DRAWER: usize = 1;

/// What *Take all down* took down, until the tree is edited again: *Put it all back* hangs exactly these.
struct Packed {
    ornaments: Vec<Ornament>,
    strands: Strands,
    /// *Tidy <-> wild* when they came down: it says where the branches they hung on were.
    messy: f64,
}

/// The painted strands, as far as telling whether one was added or taken off: how many, and the last one's id. A strand
/// shows from its second point on (`end_strand` drops a shorter one), so a click with a brush on the sky is no edit.
type Strands = (usize, u32);

fn strands_of(e: &Engine) -> Strands {
    let shown = e.strands().iter().filter(|s| s.pts.len() >= 2);
    shown.fold((0, 0), |(n, _), s| (n + 1, s.id))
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
    packed: RefCell<Option<Packed>>,
    /// Glyphs for the custom colour's pictures.
    tile_atlas: RefCell<Atlas>,
}

impl Panel {
    pub fn new(env: PanelEnv) -> Rc<Panel> {
        let mut tile_atlas = Atlas::new(crate::preview::TILE_CELL.0, crate::preview::TILE_CELL.1);
        let (ui, handles, widget) = build_panel(&env.engine.borrow(), &mut tile_atlas);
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
            packed: RefCell::new(None),
            tile_atlas: RefCell::new(tile_atlas),
        });
        panel.connect();
        panel.sync_if_changed();
        panel.show_play_label();
        panel.ui.drawers.open(Some(0));
        panel
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.widget
    }

    pub fn handles(&self) -> PanelHandles {
        self.handles.clone()
    }
}

fn hint(text: &str) -> gtk::Label {
    let l = label(text, "hint");
    l.set_line_wrap(true);
    // as narrow as it likes: the panel's width decides where it wraps
    l.set_width_chars(1);
    l.set_max_width_chars(1);
    l.set_hexpand(true);
    l
}

/// A name above its choices.
fn group(name: &str, choices: &impl IsA<gtk::Widget>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 5);
    b.add(&label(name, "caption"));
    b.add(choices);
    b
}

fn choice(items: &[(&str, &str)], per_line: usize) -> Rc<Choice> {
    let latches = items
        .iter()
        .map(|(id, name)| (id.to_string(), Latch::new(name)))
        .collect();
    Choice::new(latches, per_line, 6)
}

fn pack_rgb([r, g, b]: [f64; 3]) -> u32 {
    let ch = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (ch(r) << 16) | (ch(g) << 8) | ch(b)
}

/// The picture of tinsel in `color` (a preset, `classic`, or `custom`).
fn tinsel_surface(engine: &Engine, atlas: &mut Atlas, color: &str) -> Option<cairo::ImageSurface> {
    let one = |c| pack_rgb(engine.tinsel_rgb(c));
    let colors = match color {
        "classic" => vec![one("gold"), one("silver")],
        c => vec![one(c)],
    };
    let s = crate::preview::tinsel_tile(atlas, &colors).surface()?;
    s.set_device_scale(2.0, 2.0);
    Some(s)
}

fn tinsel_image(engine: &Engine, atlas: &mut Atlas, color: &str) -> gtk::Image {
    let i = gtk::Image::from_surface(tinsel_surface(engine, atlas, color).as_deref());
    i.set_size_request(stitch::PIC_W, stitch::PIC_H);
    i
}

/// The largest a chip's picture is drawn.
const CHIP_PIC_W: i32 = 56;
const CHIP_PIC_H: i32 = 36;

/// The palette chips (`buildPalette`): each ornament's preview, painted at the page's 9 × 15 px cell with a fixed
/// bauble radius of 1.9 (the candy cane with a heavier pen), above its name.
fn palette_chips() -> Vec<PaletteChip> {
    let mut atlas = Atlas::new(9.0, 15.0);
    let scale = gdk::Display::default()
        .and_then(|d| d.primary_monitor().or_else(|| d.monitor(0)))
        .map_or(1, |m| m.scale_factor().max(1));
    PALETTE
        .iter()
        .map(|item| {
            let mut spec = item.spec(1.9);
            if item.kind != OrnType::Bauble {
                spec.r = None;
            }
            let cells = engine::ornaments::preview_ornament(&spec);
            let pic = crate::preview::paint(&cells, &mut atlas, 9, 15.0, item.kind == OrnType::Cane);
            let surface = pic.fitted(f64::from(CHIP_PIC_W * scale), f64::from(CHIP_PIC_H * scale));
            if let Some(s) = &surface {
                s.set_device_scale(f64::from(scale), f64::from(scale));
            }
            let image = gtk::Image::from_surface(surface.as_deref());
            image.set_size_request(-1, CHIP_PIC_H);
            class(&image, "pic");
            let label = gtk::Label::new(Some(item.label));
            let inner = gtk::Box::new(gtk::Orientation::Vertical, 0);
            inner.pack_start(&image, true, true, 0);
            inner.pack_start(&label, false, false, 0);
            let button = gtk::Button::new();
            button.add(&inner);
            class(&button, "chip");
            let what = format!(
                "Hang a {}",
                if item.kind == OrnType::Bauble {
                    format!("{} bauble", item.label)
                } else {
                    item.label.to_string()
                }
            );
            button.set_tooltip_text(Some(&what));
            describe(&button, &what);
            PaletteChip {
                item: *item,
                button,
                picture: image,
                hung: Rc::default(),
            }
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

/// The gift tag: the selected ornament's name, its colours, *Remove* and *Done*.
struct Tag {
    revealer: gtk::Revealer,
    name: gtk::Label,
    colours: Rc<Choice>,
    remove: Key,
    done: Key,
}

fn build_tag() -> Tag {
    let name = label("", "selname");
    let remove = Key::small("Remove");
    let done = Key::small("Done");
    class(&*done, "quiet");
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let hole = hbox(0, "hole");
    hole.set_valign(gtk::Align::Center);
    top.pack_start(&hole, false, false, 0);
    top.pack_start(&name, true, true, 0);
    top.pack_start(&*remove, false, false, 0);
    top.pack_start(&*done, false, false, 0);
    let swatches = ORN_COLOR_NAMES
        .iter()
        .map(|c| {
            // the square of the chosen colour is smaller, in a wide frame (`style.css`); the others fill the key
            let sw = Swatch::new(14, 14);
            if let Some([r, g, b]) = engine::consts::orn_color(c) {
                sw.set((r, g, b));
            }
            (c.to_string(), Latch::swatch(c, &sw.area))
        })
        .collect();
    let colours = Choice::new(swatches, ORN_COLOR_NAMES.len(), 2);
    class(&colours.widget, "indent");
    let note = hint("Drag it to move it. Delete removes it, Esc lets go.");
    class(&note, "indent");
    let tag = vbox(5, "tag");
    tag.add(&top);
    tag.add(&colours.widget);
    tag.add(&note);
    // slides up from behind the chest's foot
    let revealer = gtk::Revealer::new();
    revealer.set_transition_type(gtk::RevealerTransitionType::SlideUp);
    revealer.set_transition_duration(300);
    revealer.add(&tag);
    Tag {
        revealer,
        name,
        colours,
        remove,
        done,
    }
}

/// Build the chest: head, drawers, tag and foot.
fn build_panel(engine: &Engine, atlas: &mut Atlas) -> (Controls, PanelHandles, gtk::Box) {
    // ---- Ornaments
    let bauble_size = Slider::new(0.8, 4.0, 0.1, 1, fmt_size);
    bauble_size.set(2.2);
    let palette = palette_chips();
    let chips: Vec<&gtk::Widget> = palette.iter().map(|c| c.button.upcast_ref()).collect();
    let ornaments = Drawer::new(
        "Ornaments",
        &stitch::BAUBLE,
        &[
            bauble_size.row("Bauble size").upcast_ref(),
            grid(&chips, 4, 6).upcast_ref(),
            hint("Drag one onto a branch, or press to hang it.").upcast_ref(),
        ],
    );

    // ---- Tinsel & strings: the brushes
    let custom_pics = [
        tinsel_image(engine, atlas, "custom"),
        tinsel_image(engine, atlas, "custom"),
    ];
    let brushes: Vec<Latch> = BRUSHES
        .iter()
        .map(|(name, full, kind, color)| match (kind, *color) {
            (StrandKind::Lights, _) => Latch::tile(name, full, &stitch::bulbs(LIGHT_COLORS[0].4)),
            (_, "custom") => Latch::tile(name, full, &custom_pics[0]),
            (_, c) => Latch::tile(name, full, &tinsel_image(engine, atlas, c)),
        })
        .collect();
    let tswatch = Swatch::new(14, 13);
    let frame = hbox(0, "swatch");
    frame.set_valign(gtk::Align::Center);
    frame.add(&tswatch.area);
    let color = Key::with_picture("Custom colour", Some(&frame));
    class(&*color, "small");
    color.set_tooltip_text(Some("Pick the colour of the custom tinsel"));
    let recent = RecentColors::new();
    let colours = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    colours.pack_start(&*color, false, false, 0);
    colours.pack_start(&recent.widget, true, true, 0);
    let twidth = Slider::new(1.0, 5.0, 1.0, 0, fmt_width).with_detents(1, 5);
    let turn_speed = Slider::new(0.2, 2.0, 0.05, 2, fmt_speed);
    turn_speed.set(0.8);
    let undo = Key::small("Undo strand");
    let clear_strands = Key::small("Remove painted");
    let brush_widgets: Vec<&gtk::Widget> = brushes.iter().map(|b| b.upcast_ref()).collect();
    let strings = Drawer::new(
        "Tinsel & strings",
        &stitch::WREATH,
        &[
            grid(&brush_widgets, 5, 6).upcast_ref(),
            hint(
                "Pick one, then press and hold on the tree. It turns while you hold; move up or down to wind the strand.",
            )
            .upcast_ref(),
            colours.upcast_ref(),
            twidth.row("Tinsel width").upcast_ref(),
            turn_speed.row("Turn speed").upcast_ref(),
            grid(&[undo.upcast_ref(), clear_strands.upcast_ref()], 2, 6).upcast_ref(),
        ],
    );

    // ---- Lights
    let lights = Latch::new("Lights on");
    let strung = Latch::new("Pre-strung lights");
    let light_mode = choice(&LIGHT_MODES.map(|(id, name, _)| (id, name)), 3);
    let light_colors = Choice::new(
        LIGHT_COLORS
            .iter()
            .map(|(id, name, full, _, bulbs)| (id.to_string(), Latch::tile(name, full, &stitch::bulbs(*bulbs))))
            .collect(),
        4,
        6,
    );
    let bright = Slider::new(0.2, 1.6, 0.05, 2, fmt_brightness);
    let lights_drawer = Drawer::new(
        "Lights",
        &stitch::BULB,
        &[
            grid(&[lights.upcast_ref(), strung.upcast_ref()], 2, 6).upcast_ref(),
            group("Pattern", &light_mode.widget).upcast_ref(),
            group("Colours", &light_colors.widget).upcast_ref(),
            bright.row("Brightness").upcast_ref(),
        ],
    );

    // ---- Tree
    let yaw = Slider::new(0.0, 360.0, 1.0, 0, fmt_degrees);
    let spin = Latch::new("Spin slowly");
    let messy = Slider::new(0.0, 100.0, 1.0, 0, fmt_percent);
    let tinsel = Latch::new("Pre-hung tinsel");
    let icicles = Latch::new("Icicles");
    let prehung = Choice::new(
        PREHUNG
            .iter()
            .map(|(id, name, full)| {
                let latch = match *id {
                    "custom" => Latch::tile(name, full, &custom_pics[1]),
                    c => Latch::tile(name, full, &tinsel_image(engine, atlas, c)),
                };
                (id.to_string(), latch)
            })
            .collect(),
        5,
        6,
    );
    let tree = Drawer::new(
        "Tree",
        &stitch::TREE,
        &[
            yaw.row("Turn").upcast_ref(),
            spin.upcast_ref(),
            messy.row("Tidy \u{2194} wild").upcast_ref(),
            grid(&[tinsel.upcast_ref(), icicles.upcast_ref()], 2, 6).upcast_ref(),
            group("Pre-hung colour", &prehung.widget).upcast_ref(),
        ],
    );

    // ---- Snow & sky
    let snow = Slider::new(0.0, 100.0, 1.0, 0, fmt_percent);
    let sky_events = Latch::new("Auto sky events");
    let sky_rate = choice(&SKY_RATES.map(|(id, name, _)| (id, name)), 3);
    let sky = Drawer::new(
        "Snow & sky",
        &stitch::FLAKE,
        &[
            snow.row("Snowfall").upcast_ref(),
            sky_events.upcast_ref(),
            group("How often", &sky_rate.widget).upcast_ref(),
        ],
    );
    let drawers = Drawers::new(vec![ornaments, strings, lights_drawer, tree, sky]);

    // ---- the head: the title and Play / Pause stay in view above the drawers
    let play_icon = PlayIcon::new();
    let play = Key::with_picture("Pause", Some(&play_icon.area));
    class(&*play, "small");
    play.set_valign(gtk::Align::Center);
    let head = hbox(8, "cornice");
    head.pack_start(&label("Christmas tree decorator", "title"), true, true, 0);
    head.pack_start(&*play, false, false, 0);
    let band = Band::new();
    let band_box = vbox(0, "band");
    band_box.add(&band.area);

    // ---- the foot: the two keys for the whole tree
    let auto = Key::new("Decorate for me");
    class(&*auto, "brass");
    let clear = Key::new("Take all down");
    let foot = gtk::Grid::new();
    class(&foot, "plinth");
    foot.set_column_homogeneous(true);
    foot.set_column_spacing(8);
    foot.attach(&*auto, 0, 0, 5, 1);
    foot.attach(&*clear, 5, 0, 4, 1);

    let tag = build_tag();
    let chest = vbox(0, "chest");
    chest.set_size_request(PANEL_W, -1);
    chest.pack_start(&head, false, false, 0);
    chest.pack_start(&band_box, false, false, 0);
    chest.pack_start(&drawers.scroller, true, true, 0);
    chest.pack_start(&tag.revealer, false, false, 0);
    chest.pack_start(&foot, false, false, 0);

    let handles = PanelHandles {
        palette,
        bauble_size: bauble_size.scale.clone(),
        selbox: tag.revealer,
        selname: tag.name,
        selcol: tag.colours,
        selrm: (*tag.remove).clone(),
        seldone: (*tag.done).clone(),
        turn_speed: turn_speed.scale.clone(),
        brush: Rc::new(BrushSlot::default()),
        auto: (*auto).clone(),
        clear: (*clear).clone(),
        recent,
    };
    let ui = Controls {
        play,
        play_icon,
        band,
        drawers,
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
        custom_pics,
        brushes,
        auto,
        clear,
        undo,
        clear_strands,
    };
    (ui, handles, chest)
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
    fn latch(self, ui: &Controls) -> &Latch {
        match self {
            Flag::Lights => &ui.lights,
            Flag::Strung => &ui.strung,
            Flag::Tinsel => &ui.tinsel,
            Flag::Icicles => &ui.icicles,
            Flag::SkyEvents => &ui.sky_events,
        }
    }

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
        // ---- latches
        for (latch, flag) in [
            (&ui.lights, Flag::Lights),
            (&ui.strung, Flag::Strung),
            (&ui.tinsel, Flag::Tinsel),
            (&ui.icicles, Flag::Icicles),
            (&ui.sky_events, Flag::SkyEvents),
        ] {
            latch.connect_toggled(cb!(self, |i, b| {
                if i.syncing.get() {
                    return;
                }
                i.apply_if_user(|| flag.patch(b.is_active()));
                flag.latch(&i.ui).light();
                i.show_words(i.env.engine.borrow().state());
            }));
        }
        ui.spin.connect_toggled(cb!(self, |i, b| i.on_spin(b.is_active())));
        // ---- choices
        ui.sky_rate
            .connect_changed(cb!(self, |i, id| i.apply_if_user(|| StatePatch {
                sky_rate: SKY_RATES.iter().find(|r| r.0 == id).map(|r| r.2),
                ..StatePatch::default()
            })));
        ui.light_mode
            .connect_changed(cb!(self, |i, id| i.apply_if_user(|| StatePatch {
                light_mode: LIGHT_MODES.iter().find(|r| r.0 == id).map(|r| r.2),
                ..StatePatch::default()
            })));
        ui.light_colors
            .connect_changed(cb!(self, |i, id| i.apply_if_user(|| StatePatch {
                light_colors: LIGHT_COLORS.iter().find(|r| r.0 == id).map(|r| r.3),
                ..StatePatch::default()
            })));
        ui.prehung.connect_changed(cb!(self, |i, id| {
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
        ui.color.connect_clicked(cb!(self, |i| i.choose_color()));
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
            button.connect_toggled(cb!(self, |i, _b| i.on_brush(idx)));
        }
        {
            let w = Rc::downgrade(self);
            self.handles.brush.connect_changed(move |b| {
                if let Some(i) = w.upgrade() {
                    i.show_brush(b);
                }
            });
        }
        {
            // the brush goes back into its drawer
            let w = Rc::downgrade(self);
            ui.drawers.connect_open(move |out| {
                if let (Some(i), true) = (w.upgrade(), out != Some(STRINGS_DRAWER)) {
                    i.handles.brush.set(None);
                }
            });
        }
        // ---- keys
        ui.auto.connect_clicked(cb!(self, |i| {
            i.env.engine.borrow_mut().auto_decorate(0);
            i.changed();
            let n = i.env.engine.borrow().ornaments().len();
            i.ui.auto.tell(&format!("Hung {n} ornaments"), 1500);
            i.ui.auto.shine();
            i.ui.band.sweep(true);
        }));
        ui.clear.connect_clicked(cb!(self, |i| {
            if i.ui.clear.is_answering() {
                return; // the second press of a double click
            }
            i.sync_edits(); // an edit since the last tick has ended the offer to put it all back
            if i.packed.borrow().is_some() {
                i.put_back();
            } else {
                i.take_down();
            }
        }));
        ui.undo.connect_clicked(cb!(self, |i| {
            if i.env.engine.borrow().strands().is_empty() {
                return; // it can still be pressed while it answers the last press
            }
            i.env.engine.borrow_mut().undo_strand();
            i.ui.undo.tell("Undone", 900);
            i.changed();
        }));
        ui.clear_strands.connect_clicked(cb!(self, |i| {
            if i.env.engine.borrow().strands().is_empty() {
                return;
            }
            i.env.engine.borrow_mut().clear_strands();
            i.ui.clear_strands.tell("Removed", 900);
            i.changed();
        }));
        ui.play
            .connect_clicked(cb!(self, |i| i.set_playing(i.env.paused.get())));
    }

    /// *Take all down*: every ornament, kept for *Put it all back*.
    fn take_down(&self) {
        {
            let mut e = self.env.engine.borrow_mut();
            let ornaments = e.ornaments().to_vec();
            if ornaments.is_empty() {
                return;
            }
            e.clear_ornaments();
            *self.packed.borrow_mut() = Some(Packed {
                ornaments,
                strands: strands_of(&e),
                messy: e.state().messy,
            });
        }
        self.ui.clear.tell("Packed away", 1300);
        self.ui.clear.hold();
        self.ui.band.sweep(false);
        self.changed();
    }

    /// *Put it all back*: the ornaments *Take all down* took, as they were.
    fn put_back(&self) {
        let Some(p) = self.packed.borrow_mut().take() else {
            return;
        };
        {
            let mut e = self.env.engine.borrow_mut();
            // hung on the tree they were on; if that has been made tidier or wilder since, the change back moves them
            // with their branches, as if they had never been away
            let now = e.state().messy;
            let messy = |m| StatePatch {
                messy: Some(m),
                ..StatePatch::default()
            };
            if now != p.messy {
                e.set(messy(p.messy));
            }
            for o in p.ornaments {
                e.restore_ornament(o);
            }
            if now != p.messy {
                e.set(messy(now));
            }
        }
        self.ui.clear.tell("All back up", 1300);
        self.ui.band.sweep(true);
        self.changed();
    }

    /// Follow the edits of the tree that are not in its [`State`]: a key with nothing to do is off, and the offer to put
    /// it all back ends with the next ornament hung or strand painted or removed.
    fn sync_edits(&self) {
        let (bare, strands) = {
            let e = self.env.engine.borrow();
            (e.ornaments().is_empty(), strands_of(&e))
        };
        let over = |p: &Packed| !bare || p.strands != strands;
        if self.packed.borrow().as_ref().is_some_and(over) {
            self.packed.borrow_mut().take();
        }
        let ui = &self.ui;
        match self.packed.borrow().as_ref() {
            Some(_) => ui.clear.set("Put it all back", true),
            None => ui.clear.set("Take all down", !bare),
        }
        ui.undo.set("Undo strand", strands.0 > 0);
        ui.clear_strands.set("Remove painted", strands.0 > 0);
    }

    /// *Custom colour*: GTK's own colour chooser over the window. The colour picked is used at once, and kept with the
    /// recent ones (`page.html:348-349`: `input`, `change`).
    fn choose_color(self: &Rc<Self>) {
        let parent = self.widget.toplevel().and_then(|w| w.downcast::<gtk::Window>().ok());
        let dialog = gtk::ColorChooserDialog::new(Some("Custom tinsel colour"), parent.as_ref());
        dialog.set_use_alpha(false);
        dialog.set_icon_list(&crate::decorator::app_icons());
        dialog.set_modal(true);
        dialog.set_destroy_with_parent(true);
        if let Ok(c) = gdk::RGBA::parse(self.env.engine.borrow().state().tinsel_color.as_str()) {
            dialog.set_rgba(&c);
        }
        let w = Rc::downgrade(self);
        dialog.connect_response(move |d, r| {
            if let (gtk::ResponseType::Ok, Some(i)) = (r, w.upgrade()) {
                i.on_color_picked(&hex_of(&d.rgba()));
            }
            d.close();
        });
        dialog.show();
    }

    fn on_color_picked(&self, hex: &str) {
        self.on_custom_color(hex);
        let hex = self.env.engine.borrow().state().tinsel_color.clone();
        self.handles.recent.add(&hex);
    }

    /// A setting was changed by the user (or the engine): save it and draw it.
    fn changed(&self) {
        self.sync_edits();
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
        let playing = !self.env.paused.get();
        self.ui.play.set(if playing { "Pause" } else { "Play" }, true);
        self.ui.play_icon.set_playing(playing);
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
        self.ui.spin.light();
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

    fn on_brush(&self, idx: usize) {
        if self.syncing.get() {
            return;
        }
        let this = Brush {
            kind: BRUSHES[idx].2,
            color: BRUSHES[idx].3,
        };
        let button = &self.ui.brushes[idx];
        let slot = &self.handles.brush;
        if button.is_active() {
            slot.set(Some(this));
            button.light();
        } else if slot.get().as_ref() == Some(&this) {
            slot.set(None);
        }
    }

    /// Press the button of `brush` and let go of the others (the slot changed, from here or from the tree view).
    fn show_brush(&self, brush: Option<&Brush>) {
        let was = self.syncing.replace(true);
        for (b, (_, _, kind, color)) in self.ui.brushes.iter().zip(BRUSHES) {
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
        ui.sky_rate
            .set_active_id(SKY_RATES.iter().find(|r| r.2 == s.sky_rate).map(|r| r.0));
        ui.light_mode
            .set_active_id(LIGHT_MODES.iter().find(|r| r.2 == s.light_mode).map(|r| r.0));
        ui.light_colors
            .set_active_id(LIGHT_COLORS.iter().find(|r| r.3 == s.light_colors).map(|r| r.0));
        // `page.html:226`: a preset, else "Custom colour"
        let prehung = PREHUNG
            .iter()
            .map(|r| r.0)
            .find(|id| *id != "custom" && *id == s.prehung_color)
            .unwrap_or("custom");
        ui.prehung.set_active_id(Some(prehung));
        ui.tswatch.set_hex(&s.tinsel_color);
        self.syncing.set(false);
        self.show_words(s);
        if self.last_state.borrow().as_ref().map(|l| &l.tinsel_color) != Some(&s.tinsel_color) {
            let e = self.env.engine.borrow();
            let pic = tinsel_surface(&e, &mut self.tile_atlas.borrow_mut(), "custom");
            for image in &ui.custom_pics {
                image.set_from_surface(pic.as_deref());
            }
        }
    }

    /// What follows from the latches: *Lights on* says so, and *How often* is off without the sky events.
    fn show_words(&self, s: &State) {
        let ui = &self.ui;
        ui.lights.set_text(if s.lights { "Lights on" } else { "Lights off" });
        ui.sky_rate.widget.set_sensitive(s.sky_events);
    }

    /// Follow the engine when its state is not what the widgets showed last.
    pub fn sync_if_changed(&self) {
        let now = self.env.engine.borrow().state().clone();
        if self.last_state.borrow().as_ref() != Some(&now) {
            self.sync(&now);
            *self.last_state.borrow_mut() = Some(now);
        }
        self.sync_edits();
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
            assert_eq!(ui.lights.text(), "Lights off");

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
            // the state keeps a custom pre-hung colour, and the choice shows it as "Custom colour"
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
            assert_eq!(d.panel.ui.tswatch.color(), (0.0, 0.0, 9.0 / 255.0));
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

    /// *Take all down*, then the same key puts exactly those ornaments back, in their order.
    #[test]
    fn take_all_down_can_be_put_back() {
        on_gtk_thread(|| {
            let fx = Fixture::new("putback");
            let engine = fx.engine.clone();
            engine.borrow_mut().auto_decorate(0);
            let d = Harness::new(&fx);
            let ui = &d.panel.ui;
            let before = serde_json::to_string(engine.borrow().ornaments()).expect("json");
            ui.clear.clicked();
            assert!(engine.borrow().ornaments().is_empty());
            assert_eq!(ui.clear.text(), "Packed away");
            ui.clear.clicked();
            assert!(
                engine.borrow().ornaments().is_empty(),
                "the second press of a double click does nothing"
            );
            pump(Duration::from_millis(1500));
            assert_eq!(ui.clear.text(), "Put it all back");
            assert!(ui.clear.is_sensitive());
            // a setting is not an edit of the tree
            ui.snow.scale.set_value(5.0);
            d.panel.sync_if_changed();
            fx.saver.flush();
            ui.clear.clicked();
            let after = serde_json::to_string(engine.borrow().ornaments()).expect("json");
            assert_eq!(after, before, "the same ornaments, ids and order");
            assert!(fx.saver.is_dirty());
            pump(Duration::from_millis(1500));
            assert_eq!(ui.clear.text(), "Take all down");
        });
    }

    /// Ornaments put back after *Tidy <-> wild* changed are where they would be had they stayed up.
    #[test]
    fn put_back_follows_a_wilder_tree() {
        on_gtk_thread(|| {
            let fx = Fixture::new("wilder");
            let wilder = || StatePatch {
                messy: Some(0.95),
                ..StatePatch::default()
            };
            let stayed = Fixture::new("wilder-stayed");
            for f in [&fx, &stayed] {
                f.engine.borrow_mut().auto_decorate(0);
            }
            patch(&stayed.engine, wilder());
            let d = Harness::new(&fx);
            d.panel.take_down();
            patch(&fx.engine, wilder());
            d.panel.sync_if_changed();
            d.panel.put_back();
            let json = |f: &Fixture| serde_json::to_string(f.engine.borrow().ornaments()).expect("json");
            assert_eq!(json(&fx), json(&stayed));
            assert_eq!(fx.engine.borrow().state().messy, 0.95);
        });
    }

    /// A press with a brush that paints nothing (on the sky) is no edit: the offer stays.
    #[test]
    fn an_empty_stroke_keeps_the_offer() {
        on_gtk_thread(|| {
            let fx = Fixture::new("emptystroke");
            let engine = fx.engine.clone();
            engine.borrow_mut().auto_decorate(0);
            let d = Harness::new(&fx);
            d.panel.take_down();
            let id = engine.borrow_mut().begin_strand(StrandKind::Tinsel, "gold", None);
            d.panel.sync_if_changed(); // a tick while the button is down
            engine.borrow_mut().end_strand(id);
            d.panel.sync_if_changed();
            assert!(d.panel.packed.borrow().is_some());
        });
    }

    /// Paint a short strand on the front of the tree.
    fn paint(engine: &Rc<RefCell<Engine>>) {
        let mut e = engine.borrow_mut();
        let id = e.begin_strand(StrandKind::Tinsel, "gold", None);
        for (col, row) in [(70.0, 60.0), (80.0, 62.0), (90.0, 60.0), (95.0, 64.0)] {
            e.extend_strand(id, col, row);
        }
        e.end_strand(id);
        assert!(!e.strands().is_empty(), "it is painted");
    }

    /// The offer to put it all back ends with the next edit: an ornament hung, a strand painted, or *Decorate for
    /// me*.
    #[test]
    fn an_edit_ends_the_offer() {
        on_gtk_thread(|| {
            let fx = Fixture::new("offer");
            let engine = fx.engine.clone();
            let d = Harness::new(&fx);
            let ui = &d.panel.ui;
            let edits: [&dyn Fn(); 3] = [
                &|| {
                    let o = d.panel.packed.borrow().as_ref().expect("packed").ornaments[0].clone();
                    engine.borrow_mut().restore_ornament(o);
                },
                &|| paint(&engine),
                &|| ui.auto.clicked(),
            ];
            for (k, edit) in edits.iter().enumerate() {
                engine.borrow_mut().auto_decorate(0);
                pump(Duration::from_millis(1400)); // the key has answered the last press
                ui.clear.clicked();
                assert!(d.panel.packed.borrow().is_some(), "edit {k}");
                edit();
                d.panel.sync_if_changed();
                assert!(d.panel.packed.borrow().is_none(), "edit {k} ends the offer");
            }
        });
    }

    /// A key that would do nothing is off, and comes back with something to do.
    #[test]
    fn keys_with_nothing_to_do_are_off() {
        on_gtk_thread(|| {
            let fx = Fixture::new("off");
            let engine = fx.engine.clone();
            let d = Harness::new(&fx);
            let ui = &d.panel.ui;
            for k in [&ui.clear, &ui.undo, &ui.clear_strands] {
                assert!(!k.is_sensitive(), "{}", k.text());
            }
            paint(&engine);
            engine.borrow_mut().auto_decorate(0);
            d.panel.sync_if_changed();
            for k in [&ui.clear, &ui.undo, &ui.clear_strands] {
                assert!(k.is_sensitive(), "{}", k.text());
            }
            ui.undo.clicked();
            assert_eq!(ui.undo.text(), "Undone");
            assert!(ui.undo.is_sensitive(), "it answers first");
            fx.saver.flush();
            ui.undo.clicked();
            assert!(!fx.saver.is_dirty(), "a press with nothing left changes nothing");
            assert!(!ui.clear_strands.is_sensitive());
            pump(Duration::from_millis(1000));
            assert_eq!(ui.undo.text(), "Undo strand");
            assert!(!ui.undo.is_sensitive());
            // *How often* only means something with the sky events on
            assert!(ui.sky_rate.widget.is_sensitive());
            ui.sky_events.set_active(false);
            assert!(!ui.sky_rate.widget.is_sensitive());
        });
    }

    /// One drawer is out at a time; its front and its lip push it in; the brush goes back with the drawer it is from.
    #[test]
    fn one_drawer_at_a_time() {
        on_gtk_thread(|| {
            let fx = Fixture::new("drawers");
            let d = Harness::new(&fx);
            let ds = &d.panel.ui.drawers;
            let shown = || -> Vec<bool> { ds.list.iter().map(|x| x.revealer.reveals_child()).collect() };
            assert_eq!(ds.is_out(), Some(0), "the ornaments are out at first");
            assert_eq!(shown(), [true, false, false, false, false]);
            ds.list[STRINGS_DRAWER].front.clicked();
            assert_eq!(shown(), [false, true, false, false, false]);
            d.panel.ui.brushes[2].set_active(true);
            ds.list[2].front.clicked();
            assert_eq!(shown(), [false, false, true, false, false]);
            assert_eq!(d.panel.handles().brush.get(), None, "the brush is put away");
            assert!(!d.panel.ui.brushes[2].is_active());
            ds.list[2].lip.clicked();
            assert_eq!(ds.is_out(), None);
            ds.list[4].front.clicked();
            ds.list[4].front.clicked();
            assert_eq!(shown(), [false; 5]);
        });
    }

    /// Exactly one key of a choice is down, whatever is pressed, and pressing it again changes nothing.
    #[test]
    fn a_choice_always_has_one() {
        on_gtk_thread(|| {
            let fx = Fixture::new("choice");
            let d = Harness::new(&fx);
            let modes = &d.panel.ui.light_mode;
            let heard = Rc::new(Cell::new(0));
            let h = heard.clone();
            modes.connect_changed(move |_| h.set(h.get() + 1));
            let down = || {
                LIGHT_MODES
                    .iter()
                    .map(|m| m.0)
                    .filter(|id| modes.latch(id).is_active())
                    .collect::<Vec<_>>()
            };
            assert_eq!(down(), ["mixed"]);
            modes.latch("chase").clicked();
            assert_eq!((down(), heard.get()), (vec!["chase"], 1));
            assert_eq!(fx.engine.borrow().state().light_mode, LightMode::Chase);
            modes.latch("chase").clicked();
            assert_eq!(
                (down(), heard.get()),
                (vec!["chase"], 1),
                "pressed again, it stays down"
            );
        });
    }

    /// In a window (off screen): *Decorate for me* sweeps the band once and answers in words; then no timer, tick or
    /// style class is left, so nothing repaints. Without the system's animations there is no sweep, only the words.
    #[test]
    fn feedback_is_one_shot_and_follows_the_animation_setting() {
        on_gtk_thread(|| {
            let fx = Fixture::new("oneshot");
            let d = Harness::new(&fx);
            let ui = &d.panel.ui;
            let win = gtk::OffscreenWindow::new();
            win.add(d.panel.widget());
            win.show_all();
            let settings = win.settings().expect("settings");
            settings.set_gtk_enable_animations(true); // whatever this system's setting is
            pump(Duration::from_millis(700));
            ui.auto.clicked();
            assert!(ui.band.is_sweeping());
            assert_eq!(ui.auto.text(), "Hung 64 ornaments");
            pump(Duration::from_millis(2200));
            assert!(!ui.band.is_sweeping());
            assert_eq!(ui.auto.text(), "Decorate for me");
            let classes = ui.auto.style_context().list_classes();
            for c in ["said", "done", "held"] {
                assert!(!classes.iter().any(|x| x == c), "{c} is still on");
            }
            let drawn = Rc::new(Cell::new(0));
            let n = drawn.clone();
            d.panel.widget().connect_draw(move |_, _| {
                n.set(n.get() + 1);
                glib::Propagation::Proceed
            });
            for _ in 0..20 {
                d.panel.sync_if_changed(); // the decorator's ticks
                pump(Duration::from_millis(20));
            }
            assert_eq!(drawn.get(), 0, "nothing is drawn at rest");

            settings.set_gtk_enable_animations(false);
            ui.auto.clicked();
            assert!(!ui.band.is_sweeping());
            assert_eq!(ui.auto.text(), "Hung 64 ornaments");
            settings.set_gtk_enable_animations(true);
            // SAFETY: the window is not used after this
            unsafe { win.destroy() };
        });
    }

    /// The value lights up for the user's changes, not for the program's, and the width slider knows its detent.
    #[test]
    fn sliders_answer_the_user_only() {
        on_gtk_thread(|| {
            let fx = Fixture::new("live");
            let d = Harness::new(&fx);
            let ui = &d.panel.ui;
            let live = |s: &Slider| s.value.style_context().has_class("live");
            patch(
                &fx.engine,
                StatePatch {
                    snow: Some(0.1),
                    tinsel_width: Some(4.0),
                    ..StatePatch::default()
                },
            );
            d.panel.sync_if_changed();
            assert_eq!((ui.snow.value.text().as_str(), live(&ui.snow)), ("10%", false));
            let at: Vec<_> = (1..=5)
                .filter(|k| ui.twidth.scale.style_context().has_class(&format!("at{k}")))
                .collect();
            assert_eq!(at, [4]);
            ui.snow.scale.set_value(20.0);
            assert!(live(&ui.snow));
            pump(Duration::from_millis(900));
            assert!(!live(&ui.snow));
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
            assert_eq!(d.panel.ui.play.text(), "Pause");
            d.panel.ui.play.clicked();
            assert!(d.paused.get());
            assert_eq!(d.panel.ui.play.text(), "Play");
            assert!(d.invalidated.get() > 0, "the view is told");
            d.panel.ui.play.clicked();
            assert!(!d.paused.get());
            // a panel built while paused shows Play
            let again = Harness::with_paused(&fx, true);
            assert_eq!(again.panel.ui.play.text(), "Play");
        });
    }
}
