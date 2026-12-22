//! The panel's controls: drawers, keys that act once, latches that stay down, rows of them, sliders, and the one-shot
//! animations that answer a press.
//!
//! The looks are in `style.css`. A widget here adds a style class for as long as its animation runs ([`flash`]) or
//! changes a label; GTK runs the animation on its frame clock and stops with it, so nothing repaints at rest. With
//! `gtk-enable-animations` off, GTK shows the end state at once; the words on the keys still answer.

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::prelude::*;

use super::stitch::{Grid, Motif};

/// The label for screen readers, where the text on the widget is short or a picture.
pub fn describe(w: &impl IsA<gtk::Widget>, text: &str) {
    if let Some(a) = w.accessible() {
        gtk::atk::prelude::AtkObjectExt::set_name(&a, text);
    }
}

pub fn class(w: &impl IsA<gtk::Widget>, name: &str) {
    w.style_context().add_class(name);
}

pub fn set_class(w: &impl IsA<gtk::Widget>, name: &str, on: bool) {
    let c = w.style_context();
    if on != c.has_class(name) {
        if on {
            c.add_class(name);
        } else {
            c.remove_class(name);
        }
    }
}

pub fn vbox(spacing: i32, name: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, spacing);
    class(&b, name);
    b
}

pub fn hbox(spacing: i32, name: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, spacing);
    class(&b, name);
    b
}

pub fn label(text: &str, name: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    class(&l, name);
    l
}

/// A timer that does one thing later; setting it again starts it over, and dropping it cancels it.
#[derive(Default)]
struct Later(Rc<RefCell<Option<glib::SourceId>>>);

impl Later {
    fn after(&self, ms: u64, f: impl FnOnce() + 'static) {
        self.cancel();
        let slot = self.0.clone();
        let id = glib::timeout_add_local_once(Duration::from_millis(ms), move || {
            slot.borrow_mut().take();
            f();
        });
        *self.0.borrow_mut() = Some(id);
    }

    fn cancel(&self) {
        if let Some(id) = self.0.borrow_mut().take() {
            id.remove();
        }
    }

    fn is_waiting(&self) -> bool {
        self.0.borrow().is_some()
    }
}

impl Drop for Later {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Play the one-shot animation of style class `name` on `w`: the class is put on (again, if it is still there) and
/// taken off after `ms`.
#[derive(Default)]
pub struct Flash(Later);

impl Flash {
    pub fn play(&self, w: &impl IsA<gtk::Widget>, name: &'static str, ms: u64) {
        let c = w.style_context();
        if c.has_class(name) {
            c.remove_class(name);
            // asking for a style value settles the style without the class, so the animation starts over
            let _ = c.color(c.state());
        }
        c.add_class(name);
        let weak = w.upcast_ref::<gtk::Widget>().downgrade();
        self.0.after(ms, move || {
            if let Some(w) = weak.upgrade() {
                w.style_context().remove_class(name);
            }
        });
    }
}

// ---------------------------------------------------------------------------------------------------- keys

struct KeyInner {
    button: gtk::Button,
    label: gtk::Label,
    /// The key's own words and whether it can be pressed: shown while it is not answering.
    name: RefCell<String>,
    ready: Cell<bool>,
    answer: Later,
    said: Flash,
    held: Flash,
    done: Flash,
}

/// A key that does one thing when pressed, and can answer in words.
#[derive(Clone)]
pub struct Key(Rc<KeyInner>);

impl Deref for Key {
    type Target = gtk::Button;
    fn deref(&self) -> &gtk::Button {
        &self.0.button
    }
}

impl Key {
    pub fn new(text: &str) -> Key {
        Key::with_picture(text, None::<&gtk::Widget>)
    }

    pub fn small(text: &str) -> Key {
        let k = Key::new(text);
        class(&k.0.button, "small");
        k
    }

    /// `picture` stands before the words.
    pub fn with_picture(text: &str, picture: Option<&impl IsA<gtk::Widget>>) -> Key {
        let button = gtk::Button::new();
        class(&button, "key");
        button.set_valign(gtk::Align::Start);
        let label = gtk::Label::new(Some(text));
        let b = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        b.set_halign(gtk::Align::Center);
        if let Some(p) = picture {
            b.add(p);
        }
        b.add(&label);
        button.add(&b);
        describe(&button, text);
        Key(Rc::new(KeyInner {
            button,
            label,
            name: RefCell::new(text.to_string()),
            ready: Cell::new(true),
            answer: Later::default(),
            said: Flash::default(),
            held: Flash::default(),
            done: Flash::default(),
        }))
    }

    /// The words on the key now.
    #[cfg(test)]
    pub fn text(&self) -> String {
        self.0.label.text().to_string()
    }

    /// The key's own words, and whether pressing it would do anything. While it answers, both wait.
    pub fn set(&self, name: &str, ready: bool) {
        let k = &self.0;
        let renamed = *k.name.borrow() != name;
        if renamed {
            *k.name.borrow_mut() = name.to_string();
        }
        k.ready.set(ready);
        if !k.answer.is_waiting() {
            if renamed {
                k.label.set_text(name);
                describe(&k.button, name);
            }
            k.button.set_sensitive(ready);
        }
    }

    /// Answer a press with `text` for `ms`, then show the key's own words again.
    pub fn tell(&self, text: &str, ms: u64) {
        let k = &self.0;
        k.label.set_text(text);
        describe(&k.button, text);
        k.said.play(&k.button, "said", 280);
        let w = Rc::downgrade(k);
        k.answer.after(ms, move || {
            if let Some(k) = w.upgrade() {
                let name = k.name.borrow().clone();
                k.label.set_text(&name);
                describe(&k.button, &name);
                k.said.play(&k.button, "said", 280);
                k.button.set_sensitive(k.ready.get());
            }
        });
    }

    /// It is answering a press.
    pub fn is_answering(&self) -> bool {
        self.0.answer.is_waiting()
    }

    /// Stay down a moment longer than the press.
    pub fn hold(&self) {
        self.0.held.play(&self.0.button, "held", 420);
    }

    /// A sheen runs over the key.
    pub fn shine(&self) {
        self.0.done.play(&self.0.button, "done", 640);
    }
}

// ---------------------------------------------------------------------------------------------------- latches

/// A key that stays down while its setting is on, with a lamp that is lit then.
pub struct Latch {
    button: gtk::ToggleButton,
    label: gtk::Label,
    lit: Flash,
}

impl Deref for Latch {
    type Target = gtk::ToggleButton;
    fn deref(&self) -> &gtk::ToggleButton {
        &self.button
    }
}

fn lamp() -> gtk::Box {
    let l = hbox(0, "lamp");
    l.set_valign(gtk::Align::Center);
    l.set_halign(gtk::Align::Center);
    l
}

impl Latch {
    pub fn new(text: &str) -> Latch {
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        inner.pack_start(&lamp(), false, false, 0);
        let label = gtk::Label::new(Some(text));
        inner.pack_start(&label, false, false, 0);
        Latch::around(&inner, label, text)
    }

    /// A tile: the lamp, a picture and a short name one above the other; `full` is its whole name.
    pub fn tile(text: &str, full: &str, picture: &impl IsA<gtk::Widget>) -> Latch {
        let inner = gtk::Box::new(gtk::Orientation::Vertical, 2);
        inner.add(&lamp());
        inner.add(picture);
        let label = gtk::Label::new(Some(text));
        inner.add(&label);
        let l = Latch::around(&inner, label, full);
        class(&l.button, "tile");
        if full != text {
            l.button.set_tooltip_text(Some(full));
        }
        l
    }

    /// A colour: the square is the whole latch.
    pub fn swatch(name: &str, area: &impl IsA<gtk::Widget>) -> Latch {
        let button = gtk::ToggleButton::new();
        class(&button, "swatch");
        button.add(area);
        button.set_tooltip_text(Some(name));
        describe(&button, name);
        Latch {
            button,
            label: gtk::Label::new(Some(name)),
            lit: Flash::default(),
        }
    }

    fn around(inner: &gtk::Box, label: gtk::Label, full: &str) -> Latch {
        let button = gtk::ToggleButton::new();
        class(&button, "latch");
        button.set_valign(gtk::Align::Start);
        button.add(inner);
        describe(&button, full);
        Latch {
            button,
            label,
            lit: Flash::default(),
        }
    }

    pub fn set_text(&self, text: &str) {
        self.label.set_text(text);
        describe(&self.button, text);
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        self.label.text().to_string()
    }

    /// The user turned it on: its frame flashes once.
    pub fn light(&self) {
        if self.button.is_active() {
            self.lit.play(&self.button, "lit", 440);
        }
    }
}

type OnChoice = Rc<dyn Fn(&str)>;

/// Latches of which one is down: a choice between a few values, each with an id.
pub struct Choice {
    pub widget: gtk::Grid,
    items: Vec<(String, Latch)>,
    current: RefCell<Option<String>>,
    /// The latches are being set: their handlers must do nothing.
    setting: Cell<bool>,
    listeners: RefCell<Vec<OnChoice>>,
}

impl Choice {
    /// The latches in equal columns, `per_line` to a line.
    pub fn new(items: Vec<(String, Latch)>, per_line: usize, gap: i32) -> Rc<Choice> {
        let widgets: Vec<&gtk::Widget> = items.iter().map(|(_, l)| l.button.upcast_ref()).collect();
        let c = Rc::new(Choice {
            widget: grid(&widgets, per_line, gap),
            items,
            current: RefCell::new(None),
            setting: Cell::new(false),
            listeners: RefCell::new(Vec::new()),
        });
        for (k, (_, latch)) in c.items.iter().enumerate() {
            let w = Rc::downgrade(&c);
            latch.button.connect_toggled(move |_| {
                if let Some(c) = w.upgrade() {
                    c.pressed(k);
                }
            });
        }
        c
    }

    /// The id of the latch that is down.
    pub fn active_id(&self) -> Option<String> {
        self.current.borrow().clone()
    }

    /// Put the latch of `id` down and the others up. Tells the listeners when that is a change, as a combo box does.
    pub fn set_active_id(&self, id: Option<&str>) {
        let known = id.filter(|id| self.items.iter().any(|(i, _)| i == id));
        let changed = self.current.borrow().as_deref() != known;
        *self.current.borrow_mut() = known.map(str::to_string);
        let was = self.setting.replace(true);
        for (i, l) in &self.items {
            l.button.set_active(Some(i.as_str()) == known);
        }
        self.setting.set(was);
        if let (true, Some(id)) = (changed, known) {
            let listeners = self.listeners.borrow().clone();
            for f in listeners {
                f(id);
            }
        }
    }

    fn pressed(&self, k: usize) {
        if self.setting.get() {
            return;
        }
        // pressing the one that is down leaves it down
        self.set_active_id(Some(&self.items[k].0));
        self.items[k].1.light();
    }

    /// `f(id)` runs after every change. It must not keep a strong reference to what owns the choice.
    pub fn connect_changed(&self, f: impl Fn(&str) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }

    /// The latch of `id` (tests press it).
    #[cfg(test)]
    pub fn latch(&self, id: &str) -> &Latch {
        &self.items.iter().find(|(i, _)| i == id).expect("a known id").1
    }
}

/// Widgets in `per_line` equal columns.
pub fn grid(widgets: &[&gtk::Widget], per_line: usize, gap: i32) -> gtk::Grid {
    let g = gtk::Grid::new();
    g.set_column_homogeneous(true);
    g.set_row_spacing(gap as u32);
    g.set_column_spacing(gap as u32);
    for (i, w) in widgets.iter().enumerate() {
        w.set_hexpand(true);
        g.attach(*w, (i % per_line) as i32, (i / per_line) as i32, 1, 1);
    }
    g
}

// ---------------------------------------------------------------------------------------------------- sliders

/// A slider with its value; the value follows the slider whoever moves it, and is a white tag while the user does.
pub struct Slider {
    pub scale: gtk::Scale,
    pub value: gtk::Label,
    fmt: fn(f64) -> String,
    /// The value is being set by the program: it does not light up.
    quiet: Rc<Cell<bool>>,
}

/// How long the value stays lit after a change without a press (keys, the wheel).
const LIVE_MS: u64 = 700;

impl Slider {
    pub fn new(min: f64, max: f64, step: f64, digits: i32, fmt: fn(f64) -> String) -> Slider {
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
        scale.set_draw_value(false);
        scale.set_digits(digits);
        scale.set_hexpand(true);
        scale.set_valign(gtk::Align::Center);
        let value = gtk::Label::new(None);
        value.set_halign(gtk::Align::End);
        value.set_valign(gtk::Align::Center);
        class(&value, "value");
        value.set_text(&fmt(scale.value()));
        let (quiet, down) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let live = Rc::new(Later::default());
        {
            let (value, quiet, down, live) = (value.clone(), quiet.clone(), down.clone(), live.clone());
            scale.connect_value_changed(move |s| {
                value.set_text(&fmt(s.value()));
                if quiet.get() || down.get() {
                    return;
                }
                set_class(&value, "live", true);
                let v = value.downgrade();
                live.after(LIVE_MS, move || {
                    if let Some(v) = v.upgrade() {
                        set_class(&v, "live", false);
                    }
                });
            });
        }
        {
            let (value, down, live) = (value.clone(), down.clone(), live.clone());
            scale.connect_button_press_event(move |_, _| {
                down.set(true);
                live.cancel();
                set_class(&value, "live", true);
                glib::Propagation::Proceed
            });
        }
        let up = {
            let value = value.clone();
            move || {
                if down.replace(false) {
                    set_class(&value, "live", false);
                }
            }
        };
        let up = Rc::new(up);
        let u = up.clone();
        scale.connect_button_release_event(move |_, _| {
            u();
            glib::Propagation::Proceed
        });
        // the pointer was taken away: there is no release
        scale.connect_grab_broken_event(move |_, _| {
            up();
            glib::Propagation::Proceed
        });
        Slider {
            scale,
            value,
            fmt,
            quiet,
        }
    }

    /// A detent at every whole value from `min` to `max`: a mark under the groove, gold once the knob has passed it,
    /// and a click of the knob on each.
    pub fn with_detents(self, min: i32, max: i32) -> Slider {
        for v in min..=max {
            self.scale.add_mark(f64::from(v), gtk::PositionType::Bottom, None);
        }
        let at = Cell::new(None);
        let click = Flash::default();
        let quiet = self.quiet.clone();
        let step = move |s: &gtk::Scale| {
            let k = s.value().round() as i32 - min + 1;
            let was = at.replace(Some(k));
            if was == Some(k) {
                return;
            }
            // `style.css` has a rule per position: GTK can count the marks, but not tell which are passed
            for (k, on) in was.map(|k| (k, false)).into_iter().chain([(k, true)]) {
                set_class(s, &format!("at{k}"), on);
            }
            if was.is_some() && !quiet.get() {
                click.play(s, "click", 170);
            }
        };
        step(&self.scale);
        self.scale.connect_value_changed(step);
        self
    }

    /// Set the value (rounded to the slider's digits) without the user's feedback; the label shows it even when it did
    /// not change.
    pub fn set(&self, v: f64) {
        let was = self.quiet.replace(true);
        self.scale.set_value(v);
        self.quiet.set(was);
        self.value.set_text(&(self.fmt)(self.scale.value()));
    }

    /// `name | slider | value`.
    pub fn row(&self, name: &str) -> gtk::Box {
        let b = hbox(8, "row");
        let l = label(name, "caption");
        l.set_size_request(76, -1);
        describe(&self.scale, name);
        b.pack_start(&l, false, false, 0);
        b.pack_start(&self.scale, true, true, 0);
        let v = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        v.set_size_request(58, -1);
        v.pack_end(&self.value, false, false, 0);
        b.pack_start(&v, false, false, 0);
        b
    }
}

// ---------------------------------------------------------------------------------------------------- drawers

/// How long a drawer takes to slide.
const SLIDE_MS: u32 = 300;

pub struct Drawer {
    pub root: gtk::Box,
    /// The front: its name, motif and knob. While the drawer is out it is the opening in the chest.
    pub front: gtk::Button,
    /// The front's top edge, which slides out with the contents behind it: pressing it pushes the drawer in.
    pub lip: gtk::Button,
    pub revealer: gtk::Revealer,
    tray: gtk::Box,
    motif: Motif,
    arrived: Flash,
}

fn knob() -> gtk::Box {
    let k = hbox(0, "knob");
    k.set_valign(gtk::Align::Center);
    k.set_halign(gtk::Align::End);
    k
}

impl Drawer {
    pub fn new(name: &str, motif: &'static Grid, contents: &[&gtk::Widget]) -> Drawer {
        let motif = Motif::new(motif);
        let front = gtk::Button::new();
        class(&front, "front");
        let face = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        face.pack_start(&motif.area, false, false, 0);
        face.pack_start(&label(name, "name"), true, true, 0);
        face.pack_start(&knob(), false, false, 0);
        front.add(&face);

        let tray = vbox(9, "tray");
        for w in contents {
            tray.add(*w);
        }
        let lip = gtk::Button::new();
        class(&lip, "lip");
        lip.add(&knob());
        describe(&lip, &format!("Push the {name} drawer in"));
        let inside = gtk::Box::new(gtk::Orientation::Vertical, 0);
        inside.add(&tray);
        inside.add(&lip);
        // slides down: the lip stays on the moving edge and the contents come out behind it
        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        revealer.set_transition_duration(SLIDE_MS);
        revealer.add(&inside);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add(&front);
        root.add(&revealer);
        let d = Drawer {
            root,
            front,
            lip,
            revealer,
            tray,
            motif,
            arrived: Flash::default(),
        };
        d.show(false);
        describe(&d.front, name);
        d
    }

    fn show(&self, out: bool) {
        set_class(&self.front, "open", out);
        self.motif.set_gold(out);
        self.revealer.set_reveal_child(out);
        if let Some(a) = self.front.accessible() {
            use gtk::atk::prelude::AtkObjectExt;
            a.set_description(if out { "Drawer, open" } else { "Drawer, closed" });
        }
    }
}

type OnOpen = Box<dyn Fn(Option<usize>)>;

/// The chest's drawers: one is out at a time, as in a chest that must not tip over.
pub struct Drawers {
    pub list: Vec<Drawer>,
    /// The scrolled column they are in.
    pub scroller: gtk::ScrolledWindow,
    out: Cell<Option<usize>>,
    on_open: RefCell<Option<OnOpen>>,
}

impl Drawers {
    pub fn new(list: Vec<Drawer>) -> Rc<Drawers> {
        let column = vbox(5, "drawers");
        super::stitch::weave_behind(&column);
        for d in &list {
            column.add(&d.root);
        }
        let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroller.set_shadow_type(gtk::ShadowType::None);
        scroller.add(&column);
        let me = Rc::new(Drawers {
            list,
            scroller,
            out: Cell::new(None),
            on_open: RefCell::new(None),
        });
        for (k, d) in me.list.iter().enumerate() {
            let w = Rc::downgrade(&me);
            d.front.connect_clicked(move |_| {
                if let Some(me) = w.upgrade() {
                    me.open(if me.out.get() == Some(k) { None } else { Some(k) });
                }
            });
            let w = Rc::downgrade(&me);
            d.lip.connect_clicked(move |_| {
                if let Some(me) = w.upgrade() {
                    me.list[k].front.grab_focus(); // the lip goes away under the focus
                    me.open(None);
                }
            });
            let w: Weak<Drawers> = Rc::downgrade(&me);
            d.revealer.connect_child_revealed_notify(move |r| {
                if let (true, Some(me)) = (r.is_child_revealed(), w.upgrade()) {
                    me.arrived(k);
                }
            });
        }
        me
    }

    /// The drawer that is out.
    #[cfg(test)]
    pub fn is_out(&self) -> Option<usize> {
        self.out.get()
    }

    /// Pull drawer `k` out and push the others in (`None`: push all in).
    pub fn open(&self, k: Option<usize>) {
        self.out.set(k);
        for (i, d) in self.list.iter().enumerate() {
            d.show(Some(i) == k);
        }
        if let Some(f) = self.on_open.borrow().as_ref() {
            f(k);
        }
    }

    /// `f(out)` runs whenever a drawer is pulled or pushed.
    pub fn connect_open(&self, f: impl Fn(Option<usize>) + 'static) {
        *self.on_open.borrow_mut() = Some(Box::new(f));
    }

    /// Drawer `k` is all the way out: what is in it lurches once, and on a small screen it is scrolled into view.
    fn arrived(&self, k: usize) {
        let d = &self.list[k];
        if d.tray.is_mapped() {
            d.arrived.play(&d.tray, "arrived", 220);
        }
        let a = d.root.allocation();
        let v = self.scroller.vadjustment();
        // the bottom first, so the front stays in view when the drawer is taller than the page
        v.clamp_page(f64::from(a.y()), f64::from(a.y() + a.height()));
        if v.value() > f64::from(a.y()) {
            v.set_value(f64::from(a.y()));
        }
    }
}
