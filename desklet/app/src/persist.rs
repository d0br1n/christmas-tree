//! The save file `tree.json` (`~/.config/xmas-tree/` on Linux, see `platform::paths`): the engine's [`SaveFile`](engine::SaveFile) plus the app's own
//! `app` section (the desklet's position), the debounced [`Saver`], and the rules that keep the widget on a monitor.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

use engine::{Engine, EngineOptions, SaveFile};
use serde::Serialize;
use serde_json::Value;

use crate::platform;

/// A change is written this long after the first one that is not saved yet (the brief: "debounced 1 s", and the
/// constraints: "written <= 1 s after a change", so a little under a second).
const DEBOUNCE: Duration = Duration::from_millis(900);
/// A write that failed is tried again after this long, then twice as long each time, up to [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(60);
/// Gap between the widget and the right edge of the primary monitor when it is placed for the first time.
const FIRST_RUN_MARGIN: i32 = 24;

/// A rectangle in screen pixels (a monitor, or the widget).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    fn right(&self) -> i64 {
        i64::from(self.x) + i64::from(self.w)
    }
    fn bottom(&self) -> i64 {
        i64::from(self.y) + i64::from(self.h)
    }
    /// `inner` lies completely inside `self`.
    fn contains(&self, inner: &Rect) -> bool {
        inner.x >= self.x && inner.y >= self.y && inner.right() <= self.right() && inner.bottom() <= self.bottom()
    }
    /// Squared distance from the point to this rectangle (0 inside it).
    fn distance2(&self, px: i64, py: i64) -> i64 {
        let dx = (i64::from(self.x) - px).max(px - self.right()).max(0);
        let dy = (i64::from(self.y) - py).max(py - self.bottom()).max(0);
        dx * dx + dy * dy
    }
}

/// The app's own settings in the save file: `{ "app": { "x": .., "y": .. } }`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AppPrefs {
    pub x: Option<i32>,
    pub y: Option<i32>,
}

impl AppPrefs {
    /// The saved window position, if both coordinates are there.
    pub fn position(&self) -> Option<(i32, i32)> {
        self.x.zip(self.y)
    }

    /// Read leniently: a missing or damaged `app` section, or a coordinate that is not an `i32`, is just "no value".
    fn from_value(root: &Value) -> AppPrefs {
        let coord = |k: &str| {
            root.get("app")
                .and_then(|a| a.get(k))
                .and_then(Value::as_i64)
                .and_then(|n| i32::try_from(n).ok())
        };
        AppPrefs {
            x: coord("x"),
            y: coord("y"),
        }
    }
}

/// What gets written: the app's section, then the engine's save.
#[derive(Serialize)]
struct FileOut<'a> {
    app: AppPrefs,
    #[serde(flatten)]
    save: &'a SaveFile,
}

/// `tree.json` in the system's config directory (see `platform::paths`).
pub fn config_path() -> PathBuf {
    platform::config_dir().join("tree.json")
}

/// Read the save file. A missing file gives the default tree (64 ornaments); an unreadable one (not JSON, not an
/// object, not UTF-8) is renamed to `tree.json.bad` and gives the default tree too. A readable file keeps everything
/// that is valid in it (see `Engine::load_value`). The strings are what was repaired, dropped or went wrong.
pub fn load() -> (Engine, AppPrefs, Vec<String>) {
    load_from(&config_path())
}

fn default_engine() -> Engine {
    Engine::new(EngineOptions::default())
}

fn load_from(path: &Path) -> (Engine, AppPrefs, Vec<String>) {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => return (default_engine(), AppPrefs::default(), Vec::new()),
        Err(e) if e.kind() == ErrorKind::InvalidData => return set_aside(path, &e.to_string()),
        Err(e) => {
            // e.g. permissions: do not move a file we could not read
            let w = format!("cannot read {}: {e}; starting with the default tree", path.display());
            return (default_engine(), AppPrefs::default(), vec![w]);
        }
    };
    let parsed = serde_json::from_str::<Value>(&text)
        .map_err(|e| e.to_string())
        .and_then(|v| {
            let prefs = AppPrefs::from_value(&v);
            Engine::load_value(v)
                .map(|(engine, warnings)| (engine, prefs, warnings))
                .map_err(|e| e.to_string())
        });
    parsed.unwrap_or_else(|why| set_aside(path, &why))
}

/// Rename an unreadable save to `<name>.bad` and start from the default tree.
fn set_aside(path: &Path, why: &str) -> (Engine, AppPrefs, Vec<String>) {
    let mut bad = OsString::from(path.as_os_str());
    bad.push(".bad");
    let w = match std::fs::rename(path, &bad) {
        Ok(()) => format!("{} is unreadable ({why}); moved to {:?}", path.display(), bad),
        Err(e) => format!(
            "{} is unreadable ({why}) and could not be moved aside: {e}",
            path.display()
        ),
    };
    (default_engine(), AppPrefs::default(), vec![w])
}

/// Write `save` and `prefs` to `path` (the directory is created; the file is replaced atomically).
fn write_to(path: &Path, save: &SaveFile, prefs: AppPrefs) -> io::Result<()> {
    let json = serde_json::to_string_pretty(&FileOut { app: prefs, save }).map_err(io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = OsString::from(path.as_os_str());
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(json.as_bytes())?;
    // on the disk before it takes the old file's place: a power cut must not leave an empty save
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

/// Writes the save file after a change, at most once per [`DEBOUNCE`], and on demand (quit). A write that fails is
/// tried again, less and less often; once everything is on disk no timer is left.
pub struct Saver {
    path: PathBuf,
    engine: Rc<RefCell<Engine>>,
    prefs: Cell<AppPrefs>,
    /// A change is not on disk yet.
    dirty: Cell<bool>,
    /// The pending write: the debounce, or a retry.
    timer: RefCell<Option<glib::SourceId>>,
    /// How many writes in a row have failed.
    failures: Cell<u32>,
    /// The pending timer is a retry, which a new change does not wait for.
    retrying: Cell<bool>,
    retry_first: Cell<Duration>,
    me: Weak<Saver>,
}

impl Saver {
    pub fn new(path: PathBuf, engine: Rc<RefCell<Engine>>, prefs: AppPrefs) -> Rc<Saver> {
        Rc::new_cyclic(|me| Saver {
            path,
            engine,
            prefs: Cell::new(prefs),
            dirty: Cell::new(false),
            timer: RefCell::new(None),
            failures: Cell::new(0),
            retrying: Cell::new(false),
            retry_first: Cell::new(RETRY_FIRST),
            me: me.clone(),
        })
    }

    /// Something changed: write the file within a second (many touches in that time make one write).
    pub fn touch(self: &Rc<Self>) {
        self.dirty.set(true);
        if self.timer.borrow().is_some() && !self.retrying.get() {
            return;
        }
        // the debounce keeps the saver alive until it has written
        let me = self.clone();
        self.arm(DEBOUNCE, false, move || Some(me));
    }

    /// Replace the pending timer: after `delay`, write what `saver` still gives.
    fn arm(&self, delay: Duration, retry: bool, saver: impl FnOnce() -> Option<Rc<Saver>> + 'static) {
        self.disarm();
        self.retrying.set(retry);
        let id = glib::timeout_add_local_once(delay, move || {
            if let Some(me) = saver() {
                me.timer.borrow_mut().take(); // it has fired: there is nothing to remove
                me.flush();
            }
        });
        *self.timer.borrow_mut() = Some(id);
    }

    fn disarm(&self) {
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
    }

    /// Write now if anything changed since the last successful write (on quit).
    pub fn flush(&self) {
        if !self.dirty.get() {
            return;
        }
        let save = self.engine.borrow().save();
        match write_to(&self.path, &save, self.prefs.get()) {
            Ok(()) => {
                self.dirty.set(false);
                self.failures.set(0);
                self.disarm();
            }
            Err(e) => {
                let failures = self.failures.get();
                self.failures.set(failures.saturating_add(1));
                if failures == 0 {
                    eprintln!("xmas-tree: cannot save {} (will try again): {e}", self.path.display());
                }
                let delay = self
                    .retry_first
                    .get()
                    .saturating_mul(1 << failures.min(10))
                    .min(RETRY_MAX);
                // weak: a retry alone keeps nothing alive
                let me = self.me.clone();
                self.arm(delay, true, move || me.upgrade());
            }
        }
    }

    /// A change is not on disk yet.
    #[cfg(test)]
    pub fn is_dirty(&self) -> bool {
        self.dirty.get()
    }

    pub fn position(&self) -> Option<(i32, i32)> {
        self.prefs.get().position()
    }

    /// Remember the window position; saved like any other change (but only a real change is one).
    pub fn set_position(self: &Rc<Self>, x: i32, y: i32) {
        let old = self.prefs.get();
        if old.position() != Some((x, y)) {
            self.prefs.set(AppPrefs { x: Some(x), y: Some(y) });
            self.touch();
        }
    }
}

/// Where a `w` x `h` widget saved at `(x, y)` is shown: unchanged when it lies completely on one monitor, otherwise
/// moved (as little as possible) fully onto the monitor nearest to it. A widget larger than that monitor is aligned
/// to its top left. No monitors known: unchanged.
pub fn clamp_to_monitors(x: i32, y: i32, w: i32, h: i32, monitors: &[Rect]) -> (i32, i32) {
    let me = Rect::new(x, y, w, h);
    if monitors.is_empty() || monitors.iter().any(|m| m.contains(&me)) {
        return (x, y);
    }
    let (cx, cy) = (i64::from(x) + i64::from(w) / 2, i64::from(y) + i64::from(h) / 2);
    let Some(m) = monitors.iter().min_by_key(|m| m.distance2(cx, cy)) else {
        return (x, y);
    };
    // `.min().max()`, not `clamp`: the widget may be larger than the monitor
    let fit = |v: i32, lo: i32, hi: i64| (i64::from(v).min(hi).max(i64::from(lo))) as i32;
    (
        fit(x, m.x, m.right() - i64::from(w)),
        fit(y, m.y, m.bottom() - i64::from(h)),
    )
}

/// First start (no saved position): the right side of the primary monitor, vertically centred.
pub fn default_position(w: i32, h: i32, primary: &Rect) -> (i32, i32) {
    let x = primary.x + primary.w - w - FIRST_RUN_MARGIN;
    let y = primary.y + (primary.h - h) / 2;
    clamp_to_monitors(x, y, w, h, &[*primary])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const W: i32 = 800;
    const H: i32 = 833;
    const FHD: Rect = Rect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    };

    /// A new empty directory under the system temp dir, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let dir = std::env::temp_dir().join(format!("xmas-tree-test-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// `XDG_CONFIG_HOME` is process-wide: the tests that set it run one at a time.
    static ENV: Mutex<()> = Mutex::new(());

    #[test]
    fn clamp_keeps_visible_position() {
        assert_eq!(clamp_to_monitors(200, 100, W, H, &[FHD]), (200, 100));
        assert_eq!(
            clamp_to_monitors(1120, 247, W, H, &[FHD]),
            (1120, 247),
            "flush with the edges is visible"
        );
    }

    #[test]
    fn clamp_pulls_back_offscreen_position() {
        let (x, y) = clamp_to_monitors(3900, 200, W, H, &[FHD]);
        assert!(x + W <= 1920 && x >= 0, "x={x}");
        assert!(y + H <= 1080 && y >= 0, "y={y}");
        // above-left and part-hidden positions too
        assert_eq!(clamp_to_monitors(-5000, -5000, W, H, &[FHD]), (0, 0));
        assert_eq!(clamp_to_monitors(1500, 600, W, H, &[FHD]), (1120, 247));
    }

    #[test]
    fn clamp_two_monitors_keeps_second() {
        let second = Rect::new(1920, 0, 1920, 1080);
        assert_eq!(clamp_to_monitors(2000, 100, W, H, &[FHD, second]), (2000, 100));
        // the second monitor is unplugged: back onto the first
        let (x, _) = clamp_to_monitors(2000, 100, W, H, &[FHD]);
        assert_eq!(x, 1120);
        // a widget across the seam is not fully on one monitor: moved onto the one its centre is on
        let (x, y) = clamp_to_monitors(1700, 100, W, H, &[FHD, second]);
        assert_eq!((x, y), (1920, 100));
    }

    #[test]
    fn clamp_small_monitor_and_no_monitor() {
        // monitor shorter than the widget: no panic, top aligned
        let small = Rect::new(0, 0, 1366, 768);
        assert_eq!(clamp_to_monitors(100, 300, W, H, &[small]), (100, 0));
        assert_eq!(clamp_to_monitors(3900, 200, W, H, &[]), (3900, 200));
    }

    #[test]
    fn first_run_is_right_side_centred() {
        let (x, y) = default_position(W, H, &FHD);
        assert_eq!((x, y), (1920 - W - FIRST_RUN_MARGIN, (1080 - H) / 2));
        let offset = Rect::new(1920, 100, 2560, 1440);
        let (x, y) = default_position(W, H, &offset);
        assert_eq!((x, y), (1920 + 2560 - W - FIRST_RUN_MARGIN, 100 + (1440 - H) / 2));
        // a monitor shorter than the widget: still fully on it as far as it fits
        assert_eq!(default_position(W, H, &Rect::new(0, 0, 1366, 768)).1, 0);
    }

    #[test]
    fn missing_file_gives_the_default_tree() {
        let dir = TempDir::new("missing");
        let (engine, prefs, warnings) = load_from(&dir.0.join("tree.json"));
        assert_eq!(engine.ornaments().len(), 64);
        assert_eq!(prefs, AppPrefs::default());
        assert!(warnings.is_empty());
    }

    #[test]
    fn corrupt_file_is_renamed() {
        let _env = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDir::new("corrupt");
        // SAFETY: the test mutex above serializes the only code that touches the environment
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir.0) };
        let path = config_path();
        assert_eq!(path, dir.0.join("xmas-tree").join("tree.json"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{not json").unwrap();

        let (engine, prefs, warnings) = load();

        let bad = path.with_file_name("tree.json.bad");
        assert!(bad.exists(), "tree.json.bad is there");
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "{not json");
        assert!(!path.exists());
        assert_eq!(engine.ornaments().len(), 64);
        assert_eq!(prefs, AppPrefs::default());
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        unsafe { std::env::remove_var("XDG_CONFIG_HOME") };
    }

    #[test]
    fn a_root_that_is_not_an_object_is_unreadable_too() {
        let dir = TempDir::new("array");
        let path = dir.0.join("tree.json");
        std::fs::write(&path, "[1, 2]").unwrap();
        let (engine, _, _) = load_from(&path);
        assert_eq!(engine.ornaments().len(), 64);
        assert!(dir.0.join("tree.json.bad").exists());
    }

    #[test]
    fn spin_persists() {
        let dir = TempDir::new("spin");
        let path = dir.0.join("sub").join("tree.json");
        let mut engine = default_engine();
        engine.set(engine::StatePatch {
            spin: Some(true),
            ..Default::default()
        });
        let ornaments = engine.ornaments().len();
        let prefs = AppPrefs {
            x: Some(-40),
            y: Some(1234),
        };
        write_to(&path, &engine.save(), prefs).unwrap();
        assert!(!path.with_file_name("tree.json.tmp").exists());

        let (loaded, loaded_prefs, warnings) = load_from(&path);
        assert!(loaded.state().spin);
        assert_eq!(loaded.ornaments().len(), ornaments);
        assert_eq!(loaded_prefs, prefs);
        assert_eq!(loaded_prefs.position(), Some((-40, 1234)));
        assert!(warnings.is_empty(), "the app section is not a warning: {warnings:?}");
    }

    #[test]
    fn damaged_app_section_means_no_position() {
        let dir = TempDir::new("app");
        let path = dir.0.join("tree.json");
        for app in [
            r#""x""#,
            r#"{"x": "a", "y": 5}"#,
            r#"{"x": 99999999999, "y": 5}"#,
            "null",
        ] {
            std::fs::write(&path, format!(r#"{{"app": {app}, "state": {{"spin": true}}}}"#)).unwrap();
            let (engine, prefs, _) = load_from(&path);
            assert_eq!(prefs.position(), None, "{app}");
            assert!(engine.state().spin, "the rest of the file still loads: {app}");
        }
    }

    #[test]
    fn saver_writes_once_per_burst_and_on_flush() {
        // the debounce timer is on glib's default main context, which one thread owns for the whole test run (the
        // GTK thread of `gtk_test`)
        crate::gtk_test::on_main_thread(|| {
            let dir = TempDir::new("saver");
            let path = dir.0.join("tree.json");
            let engine = Rc::new(RefCell::new(default_engine()));
            let saver = Saver::new(path.clone(), engine.clone(), AppPrefs::default());

            saver.flush();
            assert!(!path.exists(), "nothing changed, nothing written");

            engine.borrow_mut().set(engine::StatePatch {
                spin: Some(true),
                ..Default::default()
            });
            saver.touch();
            saver.touch();
            saver.set_position(10, 20);
            assert!(!path.exists(), "debounced");
            let ctx = glib::MainContext::default();
            let t0 = std::time::Instant::now();
            while !path.exists() && t0.elapsed() < Duration::from_secs(3) {
                ctx.iteration(false);
                std::thread::sleep(Duration::from_millis(5));
            }
            let waited = t0.elapsed();
            assert!(path.exists(), "written by the timer");
            assert!(waited >= DEBOUNCE / 2, "debounced, not at once: {waited:?}");
            assert!(
                waited < Duration::from_secs(2),
                "written about 0.9 s after the change: {waited:?}"
            );
            let (loaded, prefs, _) = load_from(&path);
            assert!(loaded.state().spin);
            assert_eq!(prefs.position(), Some((10, 20)));

            // a later change is written by flush, without waiting for the timer
            engine.borrow_mut().set(engine::StatePatch {
                spin: Some(false),
                ..Default::default()
            });
            saver.touch();
            saver.flush();
            assert!(!load_from(&path).0.state().spin);
            // the same position again is no change
            saver.set_position(10, 20);
            assert!(!saver.dirty.get());
        });
    }

    /// A write that fails keeps the change, and is tried again until it works; then no timer is left.
    #[test]
    fn a_failed_write_is_tried_again_until_it_works() {
        crate::gtk_test::on_main_thread(|| {
            let dir = TempDir::new("retry");
            // a file where the directory should be: fails for root too
            let blocked = dir.0.join("blocked");
            std::fs::write(&blocked, "").unwrap();
            let path = blocked.join("tree.json");
            let saver = Saver::new(
                path.clone(),
                Rc::new(RefCell::new(default_engine())),
                AppPrefs::default(),
            );
            saver.retry_first.set(Duration::from_millis(40));

            saver.set_position(1, 2);
            saver.flush();
            assert!(saver.is_dirty(), "the change is not forgotten");
            assert!(saver.timer.borrow().is_some(), "a retry waits");
            crate::gtk_test::pump(Duration::from_millis(400));
            let failures = saver.failures.get();
            assert!(
                (3..=5).contains(&failures),
                "backing off: {failures} failures in 400 ms"
            );

            std::fs::remove_file(&blocked).unwrap();
            let t0 = std::time::Instant::now();
            while saver.is_dirty() && t0.elapsed() < Duration::from_secs(5) {
                crate::gtk_test::pump(Duration::from_millis(20));
            }
            assert_eq!(load_from(&path).1.position(), Some((1, 2)));
            assert!(saver.timer.borrow().is_none(), "nothing left to wake up for");
            assert_eq!(saver.failures.get(), 0);
        });
    }

    /// A change made while a retry waits is written after the debounce, not after the retry's long delay.
    #[test]
    fn a_change_does_not_wait_for_a_retry() {
        crate::gtk_test::on_main_thread(|| {
            let dir = TempDir::new("retry-touch");
            let blocked = dir.0.join("blocked");
            std::fs::write(&blocked, "").unwrap();
            let path = blocked.join("tree.json");
            let saver = Saver::new(
                path.clone(),
                Rc::new(RefCell::new(default_engine())),
                AppPrefs::default(),
            );
            saver.retry_first.set(Duration::from_secs(60));
            saver.set_position(1, 2);
            saver.flush();
            std::fs::remove_file(&blocked).unwrap();

            saver.set_position(3, 4);
            crate::gtk_test::pump(DEBOUNCE + Duration::from_millis(600));
            assert!(!saver.is_dirty());
            assert_eq!(load_from(&path).1.position(), Some((3, 4)));
        });
    }
}
