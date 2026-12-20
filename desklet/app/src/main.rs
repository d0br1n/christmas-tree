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

mod decorator;
mod desklet;
#[cfg(test)]
mod gtk_test;
mod panel;
mod persist;
mod xshm;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use engine::{Engine, StatePatch};
use gtk::prelude::*;
use render::Renderer;

use decorator::DecoratorWindow;
use desklet::{DeskletWindow, Hooks, WIN_H, WIN_W};
use persist::Saver;

const APP_ID: &str = "io.github.xmastree.Desklet";
/// POSIX signal numbers (glib's unix signal sources take the raw number).
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

/// What the whole app shares.
struct App {
    gtk_app: gtk::Application,
    #[allow(dead_code)] // kept alive here; the decorator and the menu reach it through their own clones
    desklet: DeskletWindow,
    saver: Rc<Saver>,
    /// The decorator window while it is open (emptied when it closes).
    decorator: DecoratorSlot,
    /// What a decorator needs.
    decorator_ctx: DecoratorCtx,
}

type DecoratorSlot = Rc<RefCell<Option<DecoratorWindow>>>;

/// What opening a decorator needs from the app.
#[derive(Clone)]
struct DecoratorCtx {
    engine: Rc<RefCell<Engine>>,
    saver: Rc<Saver>,
    /// Freeze / unfreeze the desklet's animation.
    set_frozen: Rc<dyn Fn(bool)>,
    /// The decorator's Pause: the desklet stays frozen after the decorator closes while it is set. Never saved; the app
    /// starts playing.
    paused: Rc<Cell<bool>>,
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

/// Open the decorator in `slot`, or `raise` the one that is open. While it is open the desklet holds its last frame
/// (frames are not rendered twice). When it is closed the slot is emptied (a later double click opens a new one), the
/// desklet animates again and shows the changes (unless Pause is on: then it holds until Play is pressed in a decorator), they are saved, and the point cloud the edits rebuilt (about 12 MB;
/// the memory budget is measured with the decorator closed) is dropped, unless the tree turns and needs it.
fn open_decorator_in(slot: &DecoratorSlot, ctx: &DecoratorCtx, raise: impl FnOnce(&DecoratorWindow)) {
    let make = || {
        (ctx.set_frozen)(true);
        let window = DecoratorWindow::new(ctx.engine.clone(), ctx.saver.clone(), ctx.paused.clone());
        let (slot, ctx) = (Rc::downgrade(slot), ctx.clone());
        window.connect_closed(move || {
            if let Some(slot) = slot.upgrade() {
                let closed = slot.borrow_mut().take();
                drop(closed);
            }
            (ctx.set_frozen)(ctx.paused.get());
            ctx.saver.touch();
            ctx.saver.flush();
            if !ctx.engine.borrow().state().spin {
                ctx.engine.borrow_mut().trim_memory();
            }
            release_freed_memory();
        });
        window
    };
    open_or_raise(slot, make, raise);
}

/// Give the heap pages the decorator's buffers and widgets freed back to the system: glibc keeps them otherwise, and the
/// desklet's memory budget is measured with the decorator closed.
fn release_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: glibc's `malloc_trim` takes no pointers; it only returns free heap memory to the kernel.
        unsafe {
            malloc_trim(0);
        }
    }
}

impl App {
    /// Open the decorator, or bring the open one forward.
    fn open_decorator(&self) {
        open_decorator_in(&self.decorator, &self.decorator_ctx, DecoratorWindow::present);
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
    let decorator_ctx = DecoratorCtx {
        engine,
        saver: saver.clone(),
        set_frozen: {
            let desklet = desklet.clone();
            Rc::new(move |frozen| desklet.set_frozen(frozen))
        },
        paused: Rc::new(Cell::new(false)),
    };
    let app = Rc::new(App {
        gtk_app: gtk_app.clone(),
        desklet,
        saver,
        decorator: Rc::new(RefCell::new(None)),
        decorator_ctx,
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

    /// Review Focus 5 and the Task 16 review: the decorator slot is emptied when the window is closed, so a later
    /// double click opens a new one; the desklet is frozen exactly while a decorator is open; closing saves.
    #[test]
    fn closing_the_decorator_empties_the_slot_and_unfreezes() {
        use persist::AppPrefs;
        gtk_test::on_gtk_thread(|| {
            let dir = std::env::temp_dir().join(format!("xmas-tree-main-test-{}", std::process::id()));
            let engine = Rc::new(RefCell::new(Engine::new(engine::EngineOptions {
                seed: 2026,
                ornaments: 0,
            })));
            let saver = Saver::new(dir.join("tree.json"), engine.clone(), AppPrefs::default());
            let frozen_log: Rc<RefCell<Vec<bool>>> = Rc::default();
            let ctx = DecoratorCtx {
                engine: engine.clone(),
                saver: saver.clone(),
                set_frozen: {
                    let log = frozen_log.clone();
                    Rc::new(move |f| log.borrow_mut().push(f))
                },
                paused: Rc::new(Cell::new(false)),
            };
            let slot: DecoratorSlot = Rc::new(RefCell::new(None));
            let raised = Cell::new(0);
            let open = || open_decorator_in(&slot, &ctx, |_| raised.set(raised.get() + 1));

            open();
            open();
            open();
            assert!(slot.borrow().is_some());
            assert_eq!(raised.get(), 3, "every request raises the one window");
            assert_eq!(*frozen_log.borrow(), [true], "frozen once, when it was made");

            // an edit in the decorator, then close it
            engine.borrow_mut().set(StatePatch {
                snow: Some(0.25),
                ..StatePatch::default()
            });
            saver.touch();
            let window = slot.borrow().clone().expect("open");
            window.close();
            assert!(slot.borrow().is_none(), "the slot is emptied when the window is closed");
            assert_eq!(*frozen_log.borrow(), [true, false], "the desklet animates again");
            assert!(!saver.is_dirty(), "closing saved the changes");
            assert!(dir.join("tree.json").exists());

            // a later double click opens a new window
            open();
            assert!(slot.borrow().is_some());
            assert_eq!(*frozen_log.borrow(), [true, false, true]);
            let window = slot.borrow().clone().expect("open");
            window.close();
            assert!(slot.borrow().is_none());
            assert_eq!(*frozen_log.borrow(), [true, false, true, false]);
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    /// Pause holds the desklet after the decorator closes, until Play is pressed in a decorator (and is never saved).
    #[test]
    fn pause_holds_the_desklet_until_play() {
        use persist::AppPrefs;
        gtk_test::on_gtk_thread(|| {
            let dir = std::env::temp_dir().join(format!("xmas-tree-main-pause-{}", std::process::id()));
            let engine = Rc::new(RefCell::new(Engine::new(engine::EngineOptions {
                seed: 2026,
                ornaments: 0,
            })));
            let saver = Saver::new(dir.join("tree.json"), engine.clone(), AppPrefs::default());
            let frozen_log: Rc<RefCell<Vec<bool>>> = Rc::default();
            let ctx = DecoratorCtx {
                engine,
                saver,
                set_frozen: {
                    let log = frozen_log.clone();
                    Rc::new(move |f| log.borrow_mut().push(f))
                },
                paused: Rc::new(Cell::new(false)),
            };
            let slot: DecoratorSlot = Rc::new(RefCell::new(None));
            let open = || open_decorator_in(&slot, &ctx, |_| {});
            let current = || slot.borrow().clone().expect("open");

            open();
            current().press_play(); // Pause
            assert!(ctx.paused.get());
            current().close();
            assert_eq!(
                *frozen_log.borrow(),
                [true, true],
                "closing with Pause on leaves the desklet frozen"
            );

            open();
            assert!(ctx.paused.get(), "the pause is still on in the reopened decorator");
            current().press_play(); // Play
            assert!(!ctx.paused.get());
            current().close();
            assert_eq!(
                *frozen_log.borrow(),
                [true, true, true, false],
                "Play unfreezes it when the decorator closes"
            );

            // never saved: the file has no such key
            let text = std::fs::read_to_string(dir.join("tree.json")).expect("saved on close");
            assert!(!text.to_lowercase().contains("pause"), "pause is not saved");
            let _ = std::fs::remove_dir_all(&dir);
        });
    }
}
