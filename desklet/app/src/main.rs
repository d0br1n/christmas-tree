//! `xmas-tree`: the animated Christmas-tree desklet.
//!
//! Dev knobs: `XMAS_SPIN=1` turns the tree's `spin` on (used to measure the cost of a turning tree); `XMAS_STATS=1` prints
//! the first paint time and a frame / paint count every second to stderr (read by `tools/measure.sh`); `XMAS_NO_SHM=1`
//! sends frames through GTK's redraw instead of MIT-SHM (see `xshm`), and `XMAS_DAMAGE=tiles|bounds|bands:H:G` picks
//! the damage rectangles sent each frame (see `render::DamageMode`), for A/B measurements.

mod desklet;
mod xshm;

use std::cell::RefCell;
use std::rc::Rc;

use engine::{Engine, EngineOptions, StatePatch};
use gtk::prelude::*;
use render::Renderer;

use desklet::{DeskletWindow, WIN_H, WIN_W};

const APP_ID: &str = "io.github.xmastree.Desklet";

/// The decorator window: a stub until Task 18.
#[allow(dead_code)] // held by `App` so the real window will live as long as the app
struct DecoratorWindow;

/// What the whole app shares.
#[allow(dead_code)] // `engine`, `renderer` are read through the desklet's clones; later tasks use them directly
struct App {
    engine: Rc<RefCell<Engine>>,
    renderer: Rc<RefCell<Renderer>>,
    desklet: DeskletWindow,
    decorator: RefCell<Option<DecoratorWindow>>,
}

impl App {
    fn open_decorator(&self) {
        // Stub: Tasks 16-18 build input, menus and the decorator.
        eprintln!("xmas-tree: decorator requested (not implemented yet)");
        self.decorator.borrow_mut().get_or_insert(DecoratorWindow);
    }
}

fn build(gtk_app: &gtk::Application) -> Rc<App> {
    let engine = Rc::new(RefCell::new(Engine::new(EngineOptions::default())));
    if std::env::var_os("XMAS_SPIN").is_some_and(|v| v == "1") {
        engine.borrow_mut().set(StatePatch {
            spin: Some(true),
            ..StatePatch::default()
        });
    }
    let renderer = Rc::new(RefCell::new(Renderer::new(WIN_W, WIN_H)));
    // The window's double-click needs the `App`, which owns the window: tie the knot through a weak cell.
    let cell: Rc<RefCell<Option<std::rc::Weak<App>>>> = Rc::new(RefCell::new(None));
    let on_double_click: Rc<dyn Fn()> = {
        let cell = cell.clone();
        Rc::new(move || {
            if let Some(app) = cell.borrow().as_ref().and_then(std::rc::Weak::upgrade) {
                app.open_decorator();
            }
        })
    };
    let desklet = DeskletWindow::new(gtk_app, engine.clone(), renderer.clone(), on_double_click);
    // The first frame is drawn. While the tree does not turn, the view stays put until a setting changes: drop the
    // engine's point cloud (about 10 MB) until then (it is rebuilt, identically, when needed).
    if !engine.borrow().state().spin {
        engine.borrow_mut().trim_memory();
    }
    let app = Rc::new(App {
        engine,
        renderer,
        desklet,
        decorator: RefCell::new(None),
    });
    *cell.borrow_mut() = Some(Rc::downgrade(&app));
    app
}

fn main() -> glib::ExitCode {
    let gtk_app = gtk::Application::new(Some(APP_ID), gtk::gio::ApplicationFlags::empty());
    let state: Rc<RefCell<Option<Rc<App>>>> = Rc::new(RefCell::new(None));
    gtk_app.connect_activate(move |gtk_app| {
        let existing = state.borrow().clone();
        match existing {
            // a second launch is forwarded to the running instance as another `activate`
            Some(app) => app.open_decorator(),
            None => {
                let app = build(gtk_app);
                *state.borrow_mut() = Some(app);
            }
        }
    });
    gtk_app.run()
}
