//! The decorator window: a normal GTK3 window with the tree on the left and the control panel (`panel`) on the right.
//!
//! This file is the window and its lifecycle: the interactive tree view ([`TreeView`]: a second renderer on the shared
//! engine at the desklet's wall-clock frame index), the 20 fps tick, the keys, the style sheet, and what happens at the
//! end (the view's buffers are dropped, the style sheet removed, the `connect_closed` callbacks run). The app
//! (`main.rs`) freezes the desklet while a window is open and undoes that when it closes.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use engine::Engine;
use gtk::gdk;
use gtk::prelude::*;

use crate::desklet::{WIN_H, WIN_W, frame_index_now, next_tick_delay_ms, unix_ms_now};
use crate::panel::{PANEL_W, Panel, PanelEnv};
use crate::persist::Saver;
use crate::platform;
use crate::tree_view::TreeView;

/// The window's CSS, loaded while it is open.
const STYLE: &str = include_str!("style.css");
/// The style class of the window itself, for its title bar.
const WINDOW_CLASS: &str = "xmas-chest-window";
/// The style class of the window's content; `style.css` only styles what is inside it.
const STYLE_CLASS: &str = "xmas-chest-ui";
/// The space between the tree and the window's edge (`style.css`: `.stage`).
const STAGE_PADDING: i32 = 8;
/// The height at which the chest shows any drawer and the selected ornament's tag without scrolling.
const CHEST_H: i32 = 880;

/// The app's icon at the sizes a title bar, a task bar and a window switcher ask for.
const ICONS: [&[u8]; 5] = [
    include_bytes!("../../../packaging/icons/xmas-tree-16.png"),
    include_bytes!("../../../packaging/icons/xmas-tree-24.png"),
    include_bytes!("../../../packaging/icons/xmas-tree-32.png"),
    include_bytes!("../../../packaging/icons/xmas-tree-48.png"),
    include_bytes!("../../../packaging/icons/xmas-tree-64.png"),
];

/// The icon of the windows that have a title bar (the widget has none, and is left out of task bars).
pub(crate) fn app_icons() -> Vec<gdk::gdk_pixbuf::Pixbuf> {
    ICONS
        .iter()
        .filter_map(|png| gdk::gdk_pixbuf::Pixbuf::from_read(std::io::Cursor::new(*png)).ok())
        .collect()
}

/// A `connect_closed` callback.
type ClosedCallback = Box<dyn Fn(i64)>;

struct Inner {
    window: gtk::Window,
    view: Rc<TreeView>,
    panel: Rc<Panel>,
    /// Pause, shared with the app and the panel's Play / Pause (not saved).
    paused: Rc<Cell<bool>>,
    /// The stylesheet added for the screen, removed on close.
    css: Option<gtk::CssProvider>,
    closed: Cell<bool>,
    on_closed: RefCell<Vec<ClosedCallback>>,
}

/// The decorator window. Cheap to clone; the app keeps one while it is open.
#[derive(Clone)]
pub struct DecoratorWindow {
    inner: Rc<Inner>,
}

impl DecoratorWindow {
    /// Build the window (not shown yet: see [`present`](Self::present)) and start its 20 fps tree view. `paused` is the
    /// app's Pause flag: the window starts paused if it is set, and Play / Pause writes it.
    pub fn new(engine: Rc<RefCell<Engine>>, saver: Rc<Saver>, paused: Rc<Cell<bool>>) -> DecoratorWindow {
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title("Christmas tree \u{2014} decorate");
        window.set_role("xmas-tree-decorator");
        window.style_context().add_class(WINDOW_CLASS);
        window.set_icon_list(&app_icons());
        crate::panel::font::register();
        let css = install_style();

        // the panel asks the view for its frame and to redraw; the view is made from the panel's widgets, just after
        let slot: Rc<OnceCell<Rc<TreeView>>> = Rc::new(OnceCell::new());
        let panel = Panel::new(PanelEnv {
            engine: engine.clone(),
            saver: saver.clone(),
            shown_fi: {
                let slot = slot.clone();
                Box::new(move || slot.get().map_or_else(frame_index_now, |v| v.shown_fi()))
            },
            invalidate: {
                let slot = slot.clone();
                Box::new(move || {
                    if let Some(v) = slot.get() {
                        v.invalidate();
                    }
                })
            },
            paused: paused.clone(),
        });
        let view = TreeView::new(engine, saver, &panel.handles());
        let _ = slot.set(view.clone());

        // the tree on the left (scrolls in a window too small for it), the panel on the right
        let stage = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stage.style_context().add_class("stage");
        stage.set_halign(gtk::Align::Center);
        stage.set_valign(gtk::Align::Center);
        stage.pack_start(view.widget(), false, false, 0);
        let left = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        left.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        left.set_shadow_type(gtk::ShadowType::None);
        left.set_min_content_width(320);
        left.set_min_content_height(320);
        left.set_propagate_natural_width(true);
        left.set_propagate_natural_height(true);
        left.add(&stage);

        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.style_context().add_class(STYLE_CLASS);
        root.pack_start(&left, true, true, 0);
        root.pack_start(panel.widget(), false, false, 0);
        window.add(&root);
        root.show_all(); // hidden widgets have no width; the window itself is shown by `present`
        window.set_default_size(default_width(panel.widget()), default_height());

        let inner = Rc::new(Inner {
            window,
            view,
            panel,
            paused,
            css,
            closed: Cell::new(false),
            on_closed: RefCell::new(Vec::new()),
        });
        {
            let w = Rc::downgrade(&inner);
            inner.window.connect_destroy(move |_| {
                if let Some(i) = w.upgrade() {
                    i.on_destroy();
                }
            });
        }
        {
            let w = Rc::downgrade(&inner);
            inner.window.connect_key_press_event(move |win, ev| match w.upgrade() {
                Some(i) if !typing_focus(win) && i.view.key(ev.keyval()) => glib::Propagation::Stop,
                _ => glib::Propagation::Proceed,
            });
        }
        // losing the focus or being unmapped ends a stroke (`pointercancel`): no runaway strand while the window is away
        {
            let w = Rc::downgrade(&inner);
            inner.window.connect_focus_out_event(move |_, _| {
                if let Some(i) = w.upgrade() {
                    i.view.pointer_lost();
                }
                glib::Propagation::Proceed
            });
            let w = Rc::downgrade(&inner);
            inner.window.connect_unmap(move |_| {
                if let Some(i) = w.upgrade() {
                    i.view.pointer_lost();
                }
            });
        }
        // the first frame is drawn before the window is shown
        inner.view.tick(!inner.paused.get());
        inner.schedule();
        DecoratorWindow { inner }
    }

    /// Show the window if it is not shown, and bring it to the front.
    pub fn present(&self) {
        self.inner.window.show_all();
        self.inner.window.present();
    }

    /// `f` runs once when the window is closed (destroyed), after its tree view has let go of its renderer. It is given
    /// the frame the tree view showed last.
    pub fn connect_closed(&self, f: impl Fn(i64) + 'static) {
        self.inner.on_closed.borrow_mut().push(Box::new(f));
    }

    /// Close the window as its close button does (tests).
    #[cfg(test)]
    pub fn close(&self) {
        // SAFETY: the window is not used after this, except through the checks the tests make
        unsafe { self.inner.window.destroy() };
    }

    /// Press Play / Pause (tests).
    #[cfg(test)]
    pub fn press_play(&self) {
        self.inner.panel.ui.play.clicked();
    }
}

/// The focus is on a control that uses the keys itself (a slider, a text field): the tree's keys are not taken from it
/// (`page.html:305`: `INPUT`, `SELECT`, `TEXTAREA`).
fn typing_focus(win: &gtk::Window) -> bool {
    win.focused_widget()
        .is_some_and(|f| f.is::<gtk::Range>() || f.is::<gtk::Entry>())
}

impl Inner {
    fn on_destroy(&self) {
        self.closed.set(true);
        self.view.release_buffers();
        if let (Some(css), Some(screen)) = (&self.css, gdk::Screen::default()) {
            gtk::StyleContext::remove_provider_for_screen(&screen, css);
        }
        let fi = self.view.shown_fi();
        let callbacks = std::mem::take(&mut *self.on_closed.borrow_mut());
        for f in callbacks {
            f(fi);
        }
    }

    fn tick(&self) {
        self.panel.sync_if_changed();
        self.view.tick(!self.paused.get());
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

/// The tree beside the panel, which is wider than usual with large text; not wider than the screen (the tree then
/// scrolls).
fn default_width(panel: &gtk::Box) -> i32 {
    let want = WIN_W as i32 + 2 * STAGE_PADDING + panel.preferred_width().1.max(PANEL_W);
    work_area().map_or(want, |(w, _)| want.min((w - DECORATION).max(PANEL_W + 320)))
}

/// Tall enough for the tree and the chest, but not taller than the screen (they then scroll).
fn default_height() -> i32 {
    let want = CHEST_H.max(WIN_H as i32 + 2 * STAGE_PADDING);
    work_area().map_or(want, |(_, h)| want.min((h - DECORATION).max(480)))
}

/// Room on the screen for the window's title bar, and for the shadow around it where GTK draws them itself (Windows,
/// GNOME on Wayland): the default size is without them.
const DECORATION: i32 = 64;

/// The size of the screen the window most likely opens on, without the system's bars.
fn work_area() -> Option<(i32, i32)> {
    let d = gdk::Display::default()?;
    let g = d.primary_monitor().or_else(|| d.monitor(0))?.workarea();
    Some((g.width(), g.height()))
}

/// Load `style.css`. GTK 3 applies a provider added to one widget's style context to that widget alone, not to its
/// children, so it is added for the screen; every selector in it starts with `.xmas-chest-ui`, so it styles this window's
/// content only, and the provider is removed when the window is closed.
fn install_style() -> Option<gtk::CssProvider> {
    let screen = gdk::Screen::default()?;
    let css = gtk::CssProvider::new();
    if let Err(e) = css.load_from_data((style_for(text_scale(&screen)) + platform::TITLE_BAR_CSS).as_bytes()) {
        eprintln!("xmas-tree: decorator style: {e}");
        return None;
    }
    gtk::StyleContext::add_provider_for_screen(&screen, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    Some(css)
}

/// How much larger than usual the system wants text: 1, or up to 3 with its text scaling on (`gtk-xft-dpi` over 96
/// dpi). Below 96 is 1 too: macOS counts 72 for ordinary text.
fn text_scale(screen: &gdk::Screen) -> f64 {
    let dpi = gtk::Settings::for_screen(screen).map_or(-1, |s| s.gtk_xft_dpi());
    (f64::from(dpi) / 1024.0 / 96.0).clamp(1.0, 3.0)
}

/// The style sheet with its text lengths (`13tx`) in pixels.
fn style_for(scale: f64) -> String {
    let mut parts = STYLE.split("tx;");
    let mut css = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let digits = css.len() - css.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let n: f64 = css.split_off(css.len() - digits).parse().unwrap_or_default();
        css.push_str(&format!("{}px;{part}", (n * scale * 10.0).round() / 10.0));
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gtk_test::{Fixture, on_gtk_thread, pump};
    use crate::panel::{Choice, Controls};
    use engine::{LightColors, LightMode, SkyRate, StatePatch, StrandKind};

    fn pick(c: &Choice, id: Option<&str>) {
        c.set_active_id(id);
    }

    fn patch(engine: &Rc<RefCell<Engine>>, p: StatePatch) {
        engine.borrow_mut().set(p);
    }

    #[test]
    fn the_decorator_has_the_apps_icon() {
        on_gtk_thread(|| {
            let sizes: Vec<i32> = app_icons().iter().map(|p| p.width()).collect();
            assert_eq!(sizes, [16, 24, 32, 48, 64]);
            let fx = Fixture::new("icon");
            let d = DecoratorWindow::new(fx.engine.clone(), fx.saver.clone(), Rc::default());
            assert_eq!(d.inner.window.icon_list().len(), ICONS.len());
            d.close();
        });
    }

    /// The panel's text follows the system's text size, and GTK takes the style sheet without a complaint.
    #[test]
    fn text_follows_the_systems_size() {
        assert!(style_for(1.0).contains("font-size: 13px;"));
        assert!(style_for(1.5).contains("font-size: 19.5px;"));
        assert!(!style_for(1.0).lines().any(|l| l.contains("tx;")));
        on_gtk_thread(|| {
            let css = gtk::CssProvider::new();
            let errors = Rc::new(Cell::new(0));
            let n = errors.clone();
            css.connect_parsing_error(move |_, _, e| {
                eprintln!("{e}");
                n.set(n.get() + 1);
            });
            // Windows' title bar rules are parsed here too
            let all = style_for(1.25) + include_str!("title_bar.css");
            css.load_from_data(all.as_bytes()).expect("it loads");
            assert_eq!(errors.get(), 0);
        });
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
            let d = DecoratorWindow::new(engine.clone(), saver.clone(), Rc::default());
            let ui = &d.inner.panel.ui;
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
            assert_eq!(ui.lights.text(), "Lights off");
            assert!(!saver.is_dirty(), "showing the state is not a change");

            // toggling Icicles changes the engine and marks the saver dirty
            ui.icicles.set_active(false);
            assert!(!engine.borrow().state().icicles);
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
            let d = DecoratorWindow::new(engine.clone(), fx.saver.clone(), Rc::default());
            let i = &d.inner;
            i.panel.set_playing(false);
            i.view.hold(4242);
            let picture = |i: &Inner| {
                i.view.tick(false);
                let px = i.view.pixels();
                assert!(!px.is_empty(), "the view has a renderer");
                px
            };
            let seen = RefCell::new(picture(i));
            let check = |name: &str, act: &dyn Fn(&Controls)| {
                act(&i.panel.ui);
                let now = picture(i);
                assert!(now != *seen.borrow(), "{name} did not change the picture");
                *seen.borrow_mut() = now;
            };
            check("snow", &|u| u.snow.scale.set_value(0.0));
            check("brightness", &|u| u.bright.scale.set_value(0.4));
            check("turn", &|u| u.yaw.scale.set_value(120.0));
            check("tidy-wild", &|u| {
                u.messy.scale.set_value(95.0);
                pump(Duration::from_millis(450)); // applied once the slider has been still
            });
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

    /// Closing runs the callback once, and frees the view's renderer even while the window object lives on.
    #[test]
    fn closing_runs_the_callback_and_frees_the_renderer() {
        on_gtk_thread(|| {
            let fx = Fixture::new("close");
            let (engine, saver) = (fx.engine.clone(), fx.saver.clone());
            let d = DecoratorWindow::new(engine, saver, Rc::default());
            let closed = Rc::new(Cell::new(0));
            let c = closed.clone();
            d.connect_closed(move |_| c.set(c.get() + 1));
            assert!(d.inner.view.has_renderer());
            d.close();
            assert_eq!(closed.get(), 1);
            assert!(!d.inner.view.has_renderer());
            d.inner.tick(); // a late tick draws nothing and does not panic
        });
    }

    /// The window losing the focus or being unmapped mid-stroke ends the stroke (no runaway strand while it is away).
    #[test]
    fn focus_out_or_unmap_ends_a_stroke() {
        on_gtk_thread(|| {
            let fx = Fixture::new("dfocus");
            *fx.engine.borrow_mut() = Engine::new(engine::EngineOptions::default());
            let d = DecoratorWindow::new(fx.engine.clone(), fx.saver.clone(), Rc::new(Cell::new(true)));
            let i = &d.inner;
            i.window.realize(); // an X window exists to unmap; it is never mapped, so nothing shows
            i.panel.ui.brushes[0].set_active(true);
            for (k, lose) in [
                (&|w: &gtk::Window| {
                    let _: bool = w.emit_by_name("focus-out-event", &[&gdk::Event::new(gdk::EventType::FocusChange)]);
                }) as &dyn Fn(&gtk::Window),
                &|w: &gtk::Window| w.emit_by_name::<()>("unmap", &[]),
            ]
            .into_iter()
            .enumerate()
            {
                i.view.press(400.0, 400.0, 60 + k as u32);
                i.view.motion(440.0, 420.0, true);
                i.view.paint_step(0.05);
                lose(&i.window);
                let yaw = fx.engine.borrow().state().yaw;
                i.view.paint_step(0.1);
                assert_eq!(
                    fx.engine.borrow().state().yaw,
                    yaw,
                    "case {k}: the tree no longer turns"
                );
            }
            assert_eq!(fx.engine.borrow().strands().len(), 2, "both strands are kept");
        });
    }

    /// The decorator starts in the app's pause state, and its Play / Pause writes it.
    #[test]
    fn pause_is_the_apps_flag() {
        on_gtk_thread(|| {
            let fx = Fixture::new("dpause");
            let paused = Rc::new(Cell::new(true));
            let d = DecoratorWindow::new(fx.engine.clone(), fx.saver.clone(), paused.clone());
            assert_eq!(d.inner.panel.ui.play.text(), "Play");
            d.press_play();
            assert!(!paused.get());
            d.press_play();
            assert!(paused.get());
        });
    }

    /// Nothing keeps the window, its widgets or the panel alive after close (no reference cycle).
    #[test]
    fn closing_frees_the_window_and_the_panel() {
        on_gtk_thread(|| {
            let fx = Fixture::new("free");
            let d = DecoratorWindow::new(fx.engine.clone(), fx.saver.clone(), Rc::default());
            let window = d.inner.window.downgrade();
            let scale = d.inner.panel.ui.snow.scale.downgrade();
            let button = d.inner.panel.ui.auto.downgrade();
            let inner = Rc::downgrade(&d.inner);
            let panel = Rc::downgrade(&d.inner.panel);
            let view = Rc::downgrade(&d.inner.view);
            let area = d.inner.view.widget().downgrade();
            let chip = d.inner.panel.handles().palette[0].button.downgrade();
            let selcol = Rc::downgrade(&d.inner.panel.handles().selcol);
            let tag = d.inner.panel.handles().selbox.downgrade();
            let drawers = Rc::downgrade(&d.inner.panel.ui.drawers);
            let front = d.inner.panel.ui.drawers.list[2].front.downgrade();
            // feedback still running when the window closes holds nothing either
            d.inner.panel.ui.auto.clicked();
            d.inner.panel.ui.snow.scale.set_value(12.0);
            d.close();
            drop(d);
            pump(Duration::from_millis(120));
            assert!(inner.upgrade().is_none(), "the decorator state is freed");
            assert!(panel.upgrade().is_none(), "the panel is freed");
            assert!(view.upgrade().is_none(), "the tree view is freed");
            assert!(area.upgrade().is_none(), "its drawing area is finalised");
            assert!(chip.upgrade().is_none(), "the palette chips are finalised");
            assert!(selcol.upgrade().is_none(), "the tag's colours are freed");
            assert!(tag.upgrade().is_none(), "the tag is finalised");
            assert!(
                drawers.upgrade().is_none() && front.upgrade().is_none(),
                "the drawers are freed"
            );
            assert!(window.upgrade().is_none(), "the window is finalised");
            assert!(button.upgrade().is_none(), "its buttons are finalised");
            assert!(scale.upgrade().is_none(), "its sliders are finalised");
        });
    }
}
