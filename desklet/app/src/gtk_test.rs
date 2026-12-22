//! Running GTK tests: GTK can be initialised on one thread only (the test harness runs every test on its own thread),
//! so all of them run, one after the other, on a single thread that does `gtk::init()` once. The same goes for
//! anything that uses glib's default main context (the `Saver`'s debounce timer): one thread owns it.
//!
//! The tests build widgets and never show them, so nothing appears on the desktop. Without a display the GTK tests
//! are skipped (with a note on stderr), as they are where GTK cannot run
//! off the main thread (macOS, see `platform::GTK_TESTS_RUN`).

use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};

type Job = Box<dyn FnOnce() + Send>;

/// The test thread's job queue, and whether GTK could be initialised on it (it cannot without a display).
fn gtk_thread() -> &'static (Mutex<Sender<Job>>, bool) {
    static THREAD: OnceLock<(Mutex<Sender<Job>>, bool)> = OnceLock::new();
    THREAD.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        let (ready_tx, ready_rx) = mpsc::channel::<bool>();
        std::thread::Builder::new()
            .name("gtk-tests".into())
            .spawn(move || {
                let ok = crate::platform::GTK_TESTS_RUN && gtk::init().is_ok();
                let _ = ready_tx.send(ok);
                while let Ok(job) = rx.recv() {
                    job();
                }
            })
            .expect("spawn the GTK test thread");
        (Mutex::new(tx), ready_rx.recv().unwrap_or(false))
    })
}

/// Run `f` on the test thread and wait for it; a panic in `f` is a panic here.
pub fn on_main_thread(f: impl FnOnce() + Send + 'static) {
    let (queue, _) = gtk_thread();
    let (done_tx, done_rx) = mpsc::channel();
    let job: Job = Box::new(move || {
        let result = panic::catch_unwind(AssertUnwindSafe(f));
        let _ = done_tx.send(result);
    });
    queue
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .send(job)
        .expect("the test thread is gone");
    if let Err(payload) = done_rx.recv().expect("the test thread died") {
        panic::resume_unwind(payload);
    }
}

/// [`on_main_thread`] for a test that needs GTK: skipped (returning false) when there is no display.
pub fn on_gtk_thread(f: impl FnOnce() + Send + 'static) -> bool {
    if !gtk_thread().1 {
        eprintln!("skipped: GTK cannot be initialised (no display, or macOS)");
        return false;
    }
    on_main_thread(f);
    true
}

/// Let glib's default main context run (timers, idle callbacks) for `d`.
pub fn pump(d: std::time::Duration) {
    let ctx = glib::MainContext::default();
    let t0 = std::time::Instant::now();
    while t0.elapsed() < d {
        ctx.iteration(false);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// An undecorated engine and a saver that writes under a scratch directory. On drop whatever the saver still has is
/// written (so its debounce timer finds nothing left to do) and the directory is removed.
pub struct Fixture {
    pub engine: std::rc::Rc<std::cell::RefCell<engine::Engine>>,
    pub saver: std::rc::Rc<crate::persist::Saver>,
    dir: std::path::PathBuf,
}

impl Fixture {
    pub fn new(tag: &str) -> Fixture {
        let dir = std::env::temp_dir().join(format!("xmas-tree-decorator-test-{}-{tag}", std::process::id()));
        let engine = std::rc::Rc::new(std::cell::RefCell::new(engine::Engine::new(engine::EngineOptions {
            seed: 2026,
            ornaments: 0,
        })));
        let saver = crate::persist::Saver::new(
            dir.join("tree.json"),
            engine.clone(),
            crate::persist::AppPrefs::default(),
        );
        Fixture { engine, saver, dir }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.saver.flush();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
