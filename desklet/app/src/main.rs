//! `xmas-tree`: the animated Christmas-tree desklet.
//!
//! The tree, its settings and the desklet's position are saved in `~/.config/xmas-tree/tree.json` (see `persist`).
//!
//! Dev knobs: `XMAS_SPIN=1|0` forces the tree's `spin` on or off whatever the save file says (used to measure the cost
//! of a turning tree; the next change saves it like any other, so point `XDG_CONFIG_HOME` at a scratch directory);
//! `XMAS_STATS=1` prints the first paint time and a frame / paint count every second to stderr (read by
//! `tools/measure.sh`); `XMAS_NO_SHM=1` sends frames through GTK's redraw instead of MIT-SHM (see `xshm`), and
//! `XMAS_DAMAGE=tiles|bounds|bands:H:G` picks the damage rectangles sent each frame (see `render::DamageMode`), for
//! A/B measurements.

mod desklet;
mod persist;
mod xshm;

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use engine::StatePatch;
use gtk::prelude::*;
use render::Renderer;

use desklet::{DeskletWindow, Hooks, WIN_H, WIN_W};
use persist::Saver;

const APP_ID: &str = "io.github.xmastree.Desklet";
/// POSIX signal numbers (glib's unix signal sources take the raw number).
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

/// The decorator window: a stub until Task 18.
struct DecoratorWindow;

impl DecoratorWindow {
    fn present(&self) {
        eprintln!("xmas-tree: decorator requested (not implemented yet)");
    }
}

/// What the whole app shares.
#[allow(dead_code)] // the desklet and the saver are read through their own clones; later tasks use them directly
struct App {
    gtk_app: gtk::Application,
    desklet: DeskletWindow,
    saver: Rc<Saver>,
    decorator: RefCell<Option<DecoratorWindow>>,
}

/// Fill `slot` with `make()` if it is empty, then `raise` the window in it: however often this is asked for (rapid
/// double clicks, a second launch, a double click while the decorator is open), there is one window, brought forward.
fn open_or_raise<T>(slot: &RefCell<Option<T>>, make: impl FnOnce() -> T, raise: impl FnOnce(&T)) {
    if slot.borrow().is_none() {
        let window = make();
        *slot.borrow_mut() = Some(window);
    }
    if let Some(window) = slot.borrow().as_ref() {
        raise(window);
    }
}

impl App {
    fn open_decorator(&self) {
        // Stub: the real window comes in Tasks 17-18.
        open_or_raise(&self.decorator, || DecoratorWindow, DecoratorWindow::present);
    }

    /// Save what has not been written yet and leave.
    fn quit(&self) {
        self.saver.flush();
        self.gtk_app.quit();
    }
}

fn build(gtk_app: &gtk::Application) -> Rc<App> {
    let (engine, prefs, warnings) = persist::load();
    for w in warnings {
        eprintln!("xmas-tree: {w}");
    }
    let engine = Rc::new(RefCell::new(engine));
    match std::env::var("XMAS_SPIN").as_deref() {
        Ok("1") => engine.borrow_mut().set(StatePatch {
            spin: Some(true),
            ..StatePatch::default()
        }),
        Ok("0") => engine.borrow_mut().set(StatePatch {
            spin: Some(false),
            ..StatePatch::default()
        }),
        _ => {}
    }
    let saver = Saver::new(persist::config_path(), engine.clone(), prefs);
    let renderer = Rc::new(RefCell::new(Renderer::new(WIN_W, WIN_H)));
    // The window's menu and double click need the `App`, which owns the window: tie the knot through a weak cell.
    let cell: Rc<RefCell<Weak<App>>> = Rc::new(RefCell::new(Weak::new()));
    let with_app = |f: fn(&App)| -> Rc<dyn Fn()> {
        let cell = cell.clone();
        Rc::new(move || {
            if let Some(app) = cell.borrow().upgrade() {
                f(&app);
            }
        })
    };
    let hooks = Hooks {
        decorate: with_app(App::open_decorator),
        quit: with_app(App::quit),
    };
    let desklet = DeskletWindow::new(gtk_app, engine.clone(), renderer, saver.clone(), hooks);
    // The first frame is drawn. While the tree does not turn, the view stays put until a setting changes: drop the
    // engine's point cloud (about 10 MB) until then (it is rebuilt, identically, when needed).
    if !engine.borrow().state().spin {
        engine.borrow_mut().trim_memory();
    }
    let app = Rc::new(App {
        gtk_app: gtk_app.clone(),
        desklet,
        saver,
        decorator: RefCell::new(None),
    });
    *cell.borrow_mut() = Rc::downgrade(&app);
    app
}

fn main() -> glib::ExitCode {
    let gtk_app = gtk::Application::new(Some(APP_ID), gtk::gio::ApplicationFlags::empty());
    let state: Rc<RefCell<Option<Rc<App>>>> = Rc::new(RefCell::new(None));
    {
        let state = state.clone();
        gtk_app.connect_activate(move |gtk_app| {
            let existing = state.borrow().clone();
            match existing {
                // a second launch is forwarded to the running instance as another `activate`
                Some(app) => app.open_decorator(),
                None => {
                    let app = build(gtk_app);
                    // a logout or `kill` ends the app like *Quit*: with the last changes saved
                    for sig in [SIGINT, SIGTERM] {
                        let weak = Rc::downgrade(&app);
                        glib::unix_signal_add_local(sig, move || {
                            if let Some(app) = weak.upgrade() {
                                app.quit();
                            }
                            glib::ControlFlow::Break
                        });
                    }
                    *state.borrow_mut() = Some(app);
                }
            }
        });
    }
    // every way out (Quit, a signal, the session ending) writes the unsaved changes
    gtk_app.connect_shutdown(move |_| {
        if let Some(app) = state.borrow().as_ref() {
            app.saver.flush();
        }
    });
    gtk_app.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review Focus 5: rapid double-clicks, or one while the decorator is open: one window, raised.
    #[test]
    fn open_decorator_is_idempotent() {
        let slot = RefCell::new(None);
        let (made, raised) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
        for _ in 0..3 {
            open_or_raise(
                &slot,
                || {
                    made.set(made.get() + 1);
                    FakeWindow
                },
                |_| raised.set(raised.get() + 1),
            );
        }
        assert_eq!(made.get(), 1, "exactly one decorator window is created");
        assert_eq!(raised.get(), 3, "and every request raises it");
        assert!(slot.borrow().is_some());
    }

    struct FakeWindow;
}
