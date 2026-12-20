//! `xmas-tree`: the animated Christmas-tree desklet.
//!
//! The tree, its settings and the desklet's position are saved in `~/.config/xmas-tree/tree.json` (see `persist`).
//!
//! Dev knobs: `XMAS_SPIN=1|0` forces the tree's `spin` on or off whatever the save file says (used to measure the cost
//! of a turning tree; the next change saves it like any other, so point `XDG_CONFIG_HOME` at a scratch directory);
//! `XMAS_STATS=1` prints the first paint time and a frame / paint count every second to stderr (read by
//! `tools/measure.sh`); `XMAS_NO_SHM=1` sends frames through GTK's redraw instead of MIT-SHM (see `xshm`), and
//! `XMAS_DAMAGE=tiles|bounds|bands:H:G` picks the damage rectangles sent each frame (see `render::DamageMode`), for
//! A/B measurements. `XMAS_FPS_DIV=N` (N in 1..=8, default 1; anything else warns and gives 1) draws only every Nth
//! frame and wakes up `20 / N` times a second: the frame index stays the wall clock's (`unix_ms / 50`), so the
//! animation runs at the same speed, only less smoothly. `XMAS_INSTANCE=name` (`[a-z0-9]{1,16}`; anything else
//! warns and is ignored) appends `.dev_name` to the application id, so a second copy runs next to the first instead
//! of forwarding to it (point it at its own `XDG_CONFIG_HOME`); `tools/side-by-side.sh` uses both to compare
//! frame rates on screen. `XMAS_TREE_TRACE=1` prints one line when the first frame is drawn, with the milliseconds
//! since `main` started.

mod decorator;
mod desklet;
#[cfg(test)]
mod gtk_test;
mod panel;
mod persist;
mod preview;
mod tree_view;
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

/// The application id for the dev knob `XMAS_INSTANCE`: `APP_ID` alone, or `APP_ID.dev_<name>` for a name of 1 to 16
/// of `[a-z0-9]`. A bad name gives the plain id and the warning to print.
fn app_id(instance: Option<&str>) -> (String, Option<String>) {
    match instance {
        None => (APP_ID.to_string(), None),
        Some(n) if (1..=16).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) => {
            (format!("{APP_ID}.dev_{n}"), None)
        }
        Some(n) => (
            APP_ID.to_string(),
            Some(format!("XMAS_INSTANCE={n:?} is not 1 to 16 of [a-z0-9]; ignored")),
        ),
    }
}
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

/// What the desklet is asked to do around the decorator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Freeze {
    /// The decorator is open: draw nothing.
    Open,
    /// The decorator is closed and Pause is off: animate (showing the changes).
    Play,
    /// The decorator is closed and Pause is on: show the changes as this frame (the one the decorator showed), then hold
    /// it without animating (see [`DeskletWindow::hold`]).
    Hold(i64),
}

/// The desklet's side of [`Freeze`].
fn desklet_control(desklet: DeskletWindow) -> Rc<dyn Fn(Freeze)> {
    Rc::new(move |f| match f {
        Freeze::Open => desklet.set_frozen(true),
        Freeze::Play => desklet.play(),
        Freeze::Hold(fi) => desklet.hold(fi),
    })
}

/// What opening a decorator needs from the app.
#[derive(Clone)]
struct DecoratorCtx {
    engine: Rc<RefCell<Engine>>,
    saver: Rc<Saver>,
    /// What the desklet does: see [`Freeze`].
    desklet: Rc<dyn Fn(Freeze)>,
    /// The decorator's Pause: after the decorator closes the desklet holds one frame while it is set. Never saved; the
    /// app starts playing.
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
/// desklet shows the changes and animates again (unless Pause is on: then it shows them on the one frame it holds, until
/// Play is pressed in a decorator), they are saved, and the point cloud the edits rebuilt (about 12 MB; the memory
/// budget is measured with the decorator closed) is dropped, unless the tree turns and needs it.
fn open_decorator_in(slot: &DecoratorSlot, ctx: &DecoratorCtx, raise: impl FnOnce(&DecoratorWindow)) {
    let make = || {
        (ctx.desklet)(Freeze::Open);
        let window = DecoratorWindow::new(ctx.engine.clone(), ctx.saver.clone(), ctx.paused.clone());
        let (slot, ctx) = (Rc::downgrade(slot), ctx.clone());
        window.connect_closed(move |fi| {
            if let Some(slot) = slot.upgrade() {
                let closed = slot.borrow_mut().take();
                drop(closed);
            }
            (ctx.desklet)(if ctx.paused.get() {
                Freeze::Hold(fi)
            } else {
                Freeze::Play
            });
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
        desklet: desklet_control(desklet.clone()),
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
    desklet::mark_launch();
    let instance = std::env::var("XMAS_INSTANCE").ok();
    let (id, warning) = app_id(instance.as_deref());
    if let Some(w) = warning {
        eprintln!("xmas-tree: {w}");
    }
    let gtk_app = gtk::Application::new(Some(&id), gtk::gio::ApplicationFlags::empty());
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
    use super::Freeze::{Open, Play};
    use super::*;

    #[test]
    fn app_id_gets_a_dev_suffix_only_for_a_valid_instance() {
        assert_eq!(app_id(None), (APP_ID.to_string(), None));
        assert_eq!(app_id(Some("left")).0, "io.github.xmastree.Desklet.dev_left");
        assert_eq!(app_id(Some("a1")).1, None);
        assert_eq!(
            app_id(Some("0123456789abcdef")).0,
            format!("{APP_ID}.dev_0123456789abcdef")
        );
        for bad in ["", "Left", "a-b", "a b", "0123456789abcdefg", "é", "a.b"] {
            let (id, warn) = app_id(Some(bad));
            assert_eq!(id, APP_ID, "{bad:?}");
            assert!(warn.is_some_and(|w| w.contains("XMAS_INSTANCE")), "{bad:?}");
        }
    }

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
            let frozen_log: Rc<RefCell<Vec<Freeze>>> = Rc::default();
            let ctx = DecoratorCtx {
                engine: engine.clone(),
                saver: saver.clone(),
                desklet: {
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
            assert_eq!(*frozen_log.borrow(), [Open], "frozen once, when it was made");

            // an edit in the decorator, then close it
            engine.borrow_mut().set(StatePatch {
                snow: Some(0.25),
                ..StatePatch::default()
            });
            saver.touch();
            let window = slot.borrow().clone().expect("open");
            window.close();
            assert!(slot.borrow().is_none(), "the slot is emptied when the window is closed");
            assert_eq!(*frozen_log.borrow(), [Open, Play], "the desklet animates again");
            assert!(!saver.is_dirty(), "closing saved the changes");
            assert!(dir.join("tree.json").exists());

            // a later double click opens a new window
            open();
            assert!(slot.borrow().is_some());
            assert_eq!(*frozen_log.borrow(), [Open, Play, Open]);
            let window = slot.borrow().clone().expect("open");
            window.close();
            assert!(slot.borrow().is_none());
            assert_eq!(*frozen_log.borrow(), [Open, Play, Open, Play]);
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    /// A hidden desklet on `engine` (nothing is shown), wired to the app's controls as `build` does.
    fn hidden_desklet(engine: &Rc<RefCell<Engine>>, saver: &Rc<Saver>) -> (DeskletWindow, Rc<dyn Fn(Freeze)>) {
        let app = gtk::Application::new(None, gtk::gio::ApplicationFlags::NON_UNIQUE);
        let hooks = Hooks {
            decorate: Rc::new(|| {}),
            quit: Rc::new(|| {}),
        };
        let desklet = DeskletWindow::build(
            &app,
            engine.clone(),
            Rc::new(RefCell::new(Renderer::new(WIN_W, WIN_H))),
            saver.clone(),
            hooks,
        );
        let control = desklet_control(desklet.clone());
        (desklet, control)
    }

    /// Pause holds the desklet after the decorator closes, until Play is pressed in a decorator, and never saves.
    /// While held it does not animate, but it shows the changes: the decorator's edits as it closes, a drag, the menu's
    /// *Spin slowly*.
    #[test]
    fn pause_holds_the_desklet_and_still_shows_changes() {
        use persist::AppPrefs;
        gtk_test::on_gtk_thread(|| {
            let dir = std::env::temp_dir().join(format!("xmas-tree-main-pause-{}", std::process::id()));
            let engine = Rc::new(RefCell::new(Engine::new(engine::EngineOptions {
                seed: 2026,
                ornaments: 0,
            })));
            let saver = Saver::new(dir.join("tree.json"), engine.clone(), AppPrefs::default());
            let (desklet, control) = hidden_desklet(&engine, &saver);
            let log: Rc<RefCell<Vec<Freeze>>> = Rc::default();
            let ctx = DecoratorCtx {
                engine: engine.clone(),
                saver,
                desklet: {
                    let (log, control) = (log.clone(), control.clone());
                    Rc::new(move |f| {
                        log.borrow_mut().push(f);
                        control(f);
                    })
                },
                paused: Rc::new(Cell::new(false)),
            };
            let slot: DecoratorSlot = Rc::new(RefCell::new(None));
            let open = || open_decorator_in(&slot, &ctx, |_| {});
            let current = || slot.borrow().clone().expect("open");
            let pixels = || desklet.pixels();
            let before = pixels();

            // edit in the decorator, pause, close: the desklet shows the edit and holds
            open();
            engine.borrow_mut().set(StatePatch {
                snow: Some(0.0),
                icicles: Some(false),
                lights: Some(false),
                ..StatePatch::default()
            });
            assert_eq!(pixels(), before, "the desklet is frozen while the decorator is open");
            current().press_play(); // Pause
            assert!(ctx.paused.get());
            current().close();
            let held_fi = match log.borrow().last() {
                Some(Freeze::Hold(fi)) => *fi,
                other => panic!("closing with Pause on holds a frame, got {other:?}"),
            };
            assert!(desklet.is_held());
            let after_close = pixels();
            assert_ne!(
                after_close, before,
                "the desklet shows the decorator's edits after it closes"
            );
            assert_eq!(desklet.shown_fi(), held_fi);
            gtk_test::pump(std::time::Duration::from_millis(250));
            assert_eq!(pixels(), after_close, "held: no animation");
            assert_eq!(desklet.shown_fi(), held_fi);

            // a drag while held turns the tree on screen
            desklet.rotate_to(1.0);
            let dragged = pixels();
            assert_ne!(dragged, after_close, "a drag while held shows the new yaw at once");
            assert_eq!(engine.borrow().state().yaw, 1.0);
            assert_eq!(desklet.shown_fi(), held_fi, "still the held frame");

            // reopen (still paused), Play, close: it animates again
            open();
            assert!(ctx.paused.get(), "the pause is still on in the reopened decorator");
            current().press_play(); // Play
            assert!(!ctx.paused.get());
            current().close();
            assert_eq!(log.borrow().last(), Some(&Freeze::Play));
            assert!(!desklet.is_held());
            gtk_test::pump(std::time::Duration::from_millis(250));
            assert_ne!(desklet.shown_fi(), held_fi, "animating again");

            // never saved: the file has no such key
            let text = std::fs::read_to_string(dir.join("tree.json")).expect("saved on close");
            assert!(!text.to_lowercase().contains("pause"), "pause is not saved");
            let _ = std::fs::remove_dir_all(&dir);
        });
    }
}
