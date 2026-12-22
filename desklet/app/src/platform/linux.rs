//! Linux (and other X11 / Wayland Unixes).

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glib::translate::ToGlibPtr;
use gtk::gdk;
use gtk::prelude::*;

use super::{autostart, layer, lock, paths, raise, second_launch, session, socket_instance, wm};
use crate::persist::Rect;

pub use super::xshm::Shm as Direct;

/// In a Wayland session, pick the GDK backend that can keep the widget on the desktop (see `session`). Nothing is
/// done on X11. Called first thing in `main`, while there is one thread.
pub fn init_process() {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    let user = std::env::var("GDK_BACKEND").ok();
    let wayland = var("WAYLAND_DISPLAY");
    let backend = session::choose_backend(wayland.is_some(), var("DISPLAY").is_some(), user.as_deref(), || {
        let dir = var("XDG_RUNTIME_DIR").map(PathBuf::from);
        let socket = wayland.and_then(|d| session::socket_path(d.into(), dir));
        layer::lib().is_some() && socket.is_some_and(|s| session::compositor_has(s, session::LAYER_SHELL))
    });
    if let Some(backend) = backend {
        // SAFETY: no other thread exists yet, and GTK has not read the environment.
        unsafe { std::env::set_var("GDK_BACKEND", backend) };
    }
}

/// GApplication on the session bus keeps one instance and forwards a second launch as another `activate`. The lock file
/// covers what it cannot see: a copy started where there is no bus (see [`InstanceGuard::confirm`]).
pub const APP_FLAGS: gtk::gio::ApplicationFlags = gtk::gio::ApplicationFlags::empty();

/// The title bar keeps the system's look.
pub const TITLE_BAR_CSS: &str = "";

/// Held by `main` while the app runs.
pub struct InstanceGuard {
    name: String,
    lock: RefCell<Option<File>>,
}

impl InstanceGuard {
    /// Call once GApplication has made this the primary copy. `false`: another copy holds the lock, and has been told.
    ///
    /// Without a bus every copy is primary, and this is what tells them apart; such a copy also listens, so that a
    /// second launch opens its decorator. A lock that cannot be taken at all does not stop the widget.
    pub fn confirm(&self, app: &gtk::Application) -> bool {
        match self.claim(&config_dir(), app.dbus_connection().is_some()) {
            Ok(Some(file)) => *self.lock.borrow_mut() = Some(file),
            Ok(None) => {
                eprintln!("xmas-tree: it is already running");
                return false;
            }
            Err(e) => eprintln!("xmas-tree: cannot lock: {e}"),
        }
        true
    }

    /// The lock in `dir`; `None` when another copy has it.
    fn claim(&self, dir: &Path, bus: bool) -> io::Result<Option<File>> {
        if !bus {
            return socket_instance::claim(dir, &self.name, second_launch::post).map(|claim| match claim {
                socket_instance::Claim::First(file) => Some(file),
                socket_instance::Claim::Second => None,
            });
        }
        let file = lock::try_lock(&dir.join(format!("{}.lock", self.name)))?;
        if file.is_none() {
            socket_instance::tell(dir, &self.name);
        }
        Ok(file)
    }

    pub fn on_second_launch(&self, f: Rc<dyn Fn()>) {
        second_launch::set(f);
    }
}

pub fn claim_instance(id: &str) -> Option<InstanceGuard> {
    Some(InstanceGuard {
        name: lock::instance_name(id),
        lock: RefCell::new(None),
    })
}

pub fn config_dir() -> PathBuf {
    paths::config_dir(paths::Os::Linux, |name| std::env::var_os(name))
}

/// The window hints that keep the widget on the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe {
    pub type_hint: gdk::WindowTypeHint,
    pub keep_below: bool,
    pub skip_taskbar: bool,
    pub skip_pager: bool,
    /// On every workspace.
    pub stick: bool,
    /// Raise the widget again whenever the desktop-icons window gets over it (see `raise`).
    pub raise_over_desktop: bool,
}

/// Window managers that draw a `Dock` above normal windows, and whose layer for `Desktop` windows the widget can share
/// with the desktop icons. Names as in `_NET_WM_NAME` of the `_NET_SUPPORTING_WM_CHECK` window.
const RAISING: [&str; 2] = ["KWin", "Openbox"];
/// Tiling window managers: a `Dock` there is a bar, stretched across the screen with its space reserved. Only i3 has
/// been tried.
const TILING: [&str; 9] = [
    "i3",
    "bspwm",
    "awesome",
    "dwm",
    "herbstluftwm",
    "xmonad",
    "Qtile",
    // what Qtile calls itself by default, and some xmonad setups
    "LG3D",
    "LeftWM",
];

/// The recipe for the running window manager (`None`: none answered, then `desktop`, `XDG_CURRENT_DESKTOP`, has to
/// do). The default is what was measured on Cinnamon (see
/// `docs/superpowers/specs/2026-12-18-window-spike-results.md` and its Task 16b addendum): `Dock` with `keep_below`
/// puts the window in Muffin's bottom layer, above the `Desktop` layer that `nemo-desktop` (the desktop icons) lives
/// in. With the `Desktop` type both share a layer and Muffin raises `nemo-desktop` above the widget whenever the empty
/// desktop is clicked, hiding the tree. No struts are set, so the dock reserves no screen space. Xfwm4, Marco and
/// Mutter behave the same way. KWin and Openbox raise a dock over normal windows, so there the widget is a `Desktop`
/// window that is raised over the icons when needed.
pub fn recipe(wm: Option<&str>, desktop: &str) -> Recipe {
    let dock = Recipe {
        type_hint: gdk::WindowTypeHint::Dock,
        keep_below: true,
        skip_taskbar: true,
        skip_pager: true,
        stick: true,
        raise_over_desktop: false,
    };
    let raising = Recipe {
        type_hint: gdk::WindowTypeHint::Desktop,
        raise_over_desktop: true,
        ..dock
    };
    match wm {
        Some(wm) if RAISING.contains(&wm) => raising,
        // floats at its position and reserves nothing; it cannot go below the tiled windows
        Some(wm) if TILING.contains(&wm) => Recipe {
            type_hint: gdk::WindowTypeHint::Utility,
            ..dock
        },
        None if desktop.split(':').any(|d| d == "KDE") => raising,
        _ => dock,
    }
}

/// `_NET_WM_NAME` of the running window manager, `None` if there is none.
fn window_manager(screen: &gdk::Screen) -> Option<String> {
    unsafe extern "C" {
        fn gdk_x11_screen_get_window_manager_name(screen: *mut gdk::ffi::GdkScreen) -> *const std::ffi::c_char;
    }
    // SAFETY: an X11 screen (the caller checks); GDK returns a string it owns, copied at once.
    let name = unsafe {
        let p = gdk_x11_screen_get_window_manager_name(screen.to_glib_none().0);
        (!p.is_null()).then(|| std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned())
    };
    name.filter(|n| n != "unknown")
}

/// Set the hints on the not yet shown `window`.
pub fn setup_window(window: &gtk::ApplicationWindow) {
    let display = window.display().type_().name().to_string();
    if display.contains("Wayland") && layer::lib().is_some_and(|l| l.attach(window.upcast_ref())) {
        PLACEMENT.set(Placement::Layer);
        follow_outputs(window);
        return;
    }
    let x11 = display.contains("X11");
    let screen = WidgetExt::screen(window).filter(|_| x11);
    let wm = screen.as_ref().and_then(window_manager);
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    apply(window, recipe(wm.as_deref(), &desktop), x11);
    if let Some(screen) = screen {
        let window = window.downgrade();
        let of = screen.clone();
        wm::watch(&screen, wm.is_some(), move |name| {
            // also has GDK notice when this one goes away
            window_manager(&of);
            if let Some(window) = window.upgrade() {
                reapply(&window, recipe(Some(name), &desktop));
            }
        });
    }
}

fn apply(window: &gtk::ApplicationWindow, r: Recipe, x11: bool) {
    CURRENT.set(Some(r));
    window.set_type_hint(r.type_hint);
    window.set_skip_taskbar_hint(r.skip_taskbar);
    window.set_skip_pager_hint(r.skip_pager);
    if r.stick {
        window.stick();
    }
    window.set_keep_below(r.keep_below);
    PLACEMENT.set(if r.type_hint == gdk::WindowTypeHint::Utility {
        Placement::Requested // a tiling window manager
    } else {
        Placement::Window
    });
    if r.raise_over_desktop && x11 {
        raise::watch(window.upcast_ref());
    } else {
        raise::unwatch();
    }
}

/// A window manager that wants other hints has appeared: they take effect when the window is mapped again.
fn reapply(window: &gtk::ApplicationWindow, r: Recipe) {
    if CURRENT.get() == Some(r) {
        return;
    }
    let shown = window.is_visible();
    // where it was asked to be: a window manager may have moved what it took for a bar
    let (x, y) = PLACED.get();
    if shown {
        window.hide();
    }
    apply(window, r, true);
    place(window, x, y);
    if shown {
        window.show();
    }
}

/// Who knows where the window is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Placement {
    /// The window manager moves it on request and reports where it is.
    Window,
    /// A tiling window manager puts its frame at the requested place but reports the window inside it: the widget
    /// remembers what it asked for, or it would creep by the frame's width at every start.
    Requested,
    /// A layer surface: the compositor places it from margins, and reports no position.
    Layer,
}

thread_local! {
    static PLACEMENT: Cell<Placement> = const { Cell::new(Placement::Window) };
    /// Where the window was last put (a layer surface: in the coordinates of the whole layout).
    static PLACED: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    /// Where a layer surface is shown: not `PLACED` when the output that was on is gone.
    static SHOWN: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    /// The hints in force (none on a layer surface).
    static CURRENT: Cell<Option<Recipe>> = const { Cell::new(None) };
}

/// A layer surface belongs to one output. When that is unplugged the compositor closes the surface (and older
/// gtk-layer-shell then closes the window, which would end the app); show it again on an output that is left, and
/// back where it was when the output returns.
fn follow_outputs(window: &gtk::ApplicationWindow) {
    window.connect_delete_event(|_, _| glib::Propagation::Stop);
    let replace = {
        let window = window.downgrade();
        move |_: &gdk::Display, _: &gdk::Monitor| {
            let window = window.clone();
            // once GDK and the compositor are done with the change
            glib::idle_add_local_once(move || {
                if let Some(window) = window.upgrade() {
                    window.hide();
                    show_at(&window, PLACED.get());
                    window.show();
                }
            });
        }
    };
    let display = window.display();
    display.connect_monitor_added(replace.clone());
    display.connect_monitor_removed(replace);
}

/// Put the window at `(x, y)`.
pub fn place(window: &gtk::ApplicationWindow, x: i32, y: i32) {
    PLACED.set((x, y));
    if PLACEMENT.get() != Placement::Layer {
        window.move_(x, y);
        return;
    }
    show_at(window, (x, y));
}

/// Set a layer surface's output and margins for `(x, y)`, pulled onto an output that exists. What is remembered and
/// saved stays `(x, y)`.
fn show_at(window: &gtk::ApplicationWindow, at: (i32, i32)) {
    let Some(lib) = layer::lib() else { return };
    let display = window.display();
    let monitors: Vec<_> = (0..display.n_monitors()).filter_map(|i| display.monitor(i)).collect();
    let rects: Vec<Rect> = monitors
        .iter()
        .map(|m| {
            let g = m.geometry();
            Rect::new(g.x(), g.y(), g.width(), g.height())
        })
        .collect();
    let size = (window.default_width(), window.default_height());
    let Some((i, left, top)) = on_output(&rects, at, size) else {
        return;
    };
    SHOWN.set((rects[i].x + left, rects[i].y + top));
    lib.set_monitor(window.upcast_ref(), &monitors[i]);
    lib.set_position(window.upcast_ref(), left, top);
}

/// The output a `size` window at `at` is shown on, and its margins there: the output holding the window's centre, else
/// the one at its corner; else the first, with the window pulled onto it.
fn on_output(outputs: &[Rect], (x, y): (i32, i32), (w, h): (i32, i32)) -> Option<(usize, i32, i32)> {
    let holds = |m: &Rect, x: i32, y: i32| x >= m.x && x < m.x + m.w && y >= m.y && y < m.y + m.h;
    let at = outputs
        .iter()
        .position(|m| holds(m, x + w / 2, y + h / 2))
        .or_else(|| outputs.iter().position(|m| holds(m, x, y)));
    let i = at.unwrap_or(0);
    let m = outputs.get(i)?;
    let (mut left, mut top) = (x - m.x, y - m.y);
    if at.is_none() {
        // its output is gone
        left = left.clamp(0, (m.w - w).max(0));
        top = top.clamp(0, (m.h - h).max(0));
    }
    Some((i, left, top))
}

/// Where a configure event says the window is; `None` when it cannot tell.
pub fn reported_position(event: &gdk::EventConfigure) -> Option<(i32, i32)> {
    (PLACEMENT.get() == Placement::Window).then(|| event.position())
}

/// A drag that moves the window (*Move*). Muffin does not move a desklet window on request (`begin_move_drag` is
/// ignored), so the window follows the pointer.
#[derive(Clone, Copy)]
pub struct MoveDrag {
    /// The pointer at the press: in root coordinates on X11, in the window's own on a layer surface.
    grab: (f64, f64),
    /// The window at the press.
    start: (i32, i32),
}

impl MoveDrag {
    pub fn begin(window: &gtk::ApplicationWindow, event: &gdk::EventButton) -> MoveDrag {
        let (grab, start) = match PLACEMENT.get() {
            Placement::Window => (event.root(), window.position()),
            Placement::Requested => (event.root(), PLACED.get()),
            // from where it is seen: `PLACED` may be on an output that is gone
            Placement::Layer => (event.position(), SHOWN.get()),
        };
        MoveDrag { grab, start }
    }

    /// Follow the pointer. Returns the new position when the caller has to save it (no configure event will).
    ///
    /// A layer surface stays put until the release: compositors disagree on where the pointer is inside a surface
    /// that moves under a held button (sway counts from where it was at the press, labwc from where it is now).
    pub fn motion(&self, window: &gtk::ApplicationWindow, event: &gdk::EventMotion) -> Option<(i32, i32)> {
        if PLACEMENT.get() == Placement::Layer {
            return None;
        }
        let new = self.follow(event.root());
        window.move_(new.0, new.1);
        PLACED.set(new);
        (PLACEMENT.get() == Placement::Requested).then_some(new)
    }

    /// The button was released: a layer surface moves now, by the way the pointer went. Returns the position to save,
    /// as `motion` does.
    pub fn end(&self, window: &gtk::ApplicationWindow, event: &gdk::EventButton) -> Option<(i32, i32)> {
        if PLACEMENT.get() != Placement::Layer {
            return None;
        }
        let new = self.follow(event.position());
        if new == self.start {
            return None;
        }
        place(window, new.0, new.1);
        Some(new)
    }

    /// Where the window goes when the pointer is at `pointer` (in the same coordinates as `grab`).
    fn follow(&self, pointer: (f64, f64)) -> (i32, i32) {
        (
            self.start.0 + (pointer.0 - self.grab.0).round() as i32,
            self.start.1 + (pointer.1 - self.grab.1).round() as i32,
        )
    }
}

/// SIGINT and SIGTERM (a logout, `kill`) run `f`.
pub fn on_terminate(_window: &gtk::ApplicationWindow, f: Rc<dyn Fn()>) {
    // POSIX signal numbers (glib's unix signal sources take the raw number)
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    for sig in [SIGINT, SIGTERM] {
        let f = f.clone();
        glib::unix_signal_add_local(sig, move || {
            f();
            glib::ControlFlow::Break
        });
    }
}

pub fn before_present() {}

pub fn before_menu(_window: &gtk::ApplicationWindow, _menu: &gtk::Menu) {}

/// Give freed heap pages back to the system: glibc keeps them otherwise, and the widget's memory budget is measured
/// with the decorator closed.
pub fn release_freed_memory() {
    #[cfg(target_env = "gnu")]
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

/// Give Pango `fonts` (file name, contents) for this process, through fontconfig. That only takes paths, so each font is
/// a file in memory, reached through `/proc` and open for as long as the process runs: nothing is left on the disk.
pub fn add_fonts(fonts: &[(&str, &[u8])]) -> io::Result<()> {
    use std::ffi::{CString, c_char, c_int, c_uint, c_void};
    use std::io::Write;
    use std::os::fd::{FromRawFd, IntoRawFd};

    #[link(name = "fontconfig")]
    unsafe extern "C" {
        fn FcConfigAppFontAddFile(config: *mut c_void, file: *const c_char) -> c_int;
    }
    #[link(name = "pangoft2-1.0")]
    unsafe extern "C" {
        fn pango_fc_font_map_config_changed(map: *mut gtk::pango::ffi::PangoFontMap);
    }
    unsafe extern "C" {
        fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
        // libpangocairo (already linked through gtk)
        fn pango_cairo_font_map_get_default() -> *mut gtk::pango::ffi::PangoFontMap;
    }
    const MFD_CLOEXEC: c_uint = 1;

    for (name, bytes) in fonts {
        let name = CString::new(*name)?;
        // SAFETY: `name` is a C string that lives through the call
        let fd = unsafe { memfd_create(name.as_ptr(), MFD_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a new descriptor that nothing else owns
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        file.write_all(bytes)?;
        let path = CString::new(format!("/proc/self/fd/{fd}"))?;
        // SAFETY: a null config is the current one, and `path` is a C string that lives through the call
        if unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), path.as_ptr()) } == 0 {
            return Err(io::Error::other("fontconfig did not take it"));
        }
        let _ = file.into_raw_fd(); // stays open: FreeType opens the path again whenever it needs the font
    }
    // SAFETY: Pango's default Cairo font map is the fontconfig one here; it is borrowed, on the thread that uses it, and
    // only told to list its fonts again
    unsafe { pango_fc_font_map_config_changed(pango_cairo_font_map_get_default()) };
    Ok(())
}

/// `autostart/xmas-tree.desktop` under the config home: the entry `install.sh` writes.
fn autostart_entry() -> PathBuf {
    let mut dir = config_dir();
    dir.pop();
    dir.join("autostart").join("xmas-tree.desktop")
}

pub fn autostart_enabled() -> bool {
    std::fs::read_to_string(autostart_entry()).is_ok_and(|t| entry_starts(&t))
}

/// The entry is switched on and its program is there. An `Exec` without a path is looked up by the session, so it counts.
fn entry_starts(text: &str) -> bool {
    autostart::desktop_entry_enabled(text)
        && autostart::desktop_entry_target(text).is_none_or(|exe| {
            let exe = Path::new(&exe);
            !exe.is_absolute() || exe.is_file()
        })
}

pub fn set_autostart(on: bool) -> io::Result<()> {
    if on {
        autostart::write_entry(&autostart_entry(), &autostart::desktop_entry(&autostart::exe_path()?))
    } else {
        autostart::remove_entry(&autostart_entry())
    }
}

#[cfg(test)]
pub const GTK_TESTS_RUN: bool = true;

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gdk::WindowTypeHint;

    /// Cinnamon's recipe, the one the widget was built and measured with.
    const CINNAMON: Recipe = Recipe {
        type_hint: WindowTypeHint::Dock, // not `Desktop`: see `recipe`
        keep_below: true,
        skip_taskbar: true,
        skip_pager: true,
        stick: true,
        raise_over_desktop: false,
    };

    #[test]
    fn muffin_and_unknown_window_managers_get_the_dock() {
        for wm in [
            "Mutter (Muffin)",
            "Muffin",
            "Mutter",
            "GNOME Shell",
            "Xfwm4",
            "Metacity (Marco)",
            "Weston WM",
            "something new",
        ] {
            // whatever the session calls itself: the running window manager decides
            for desktop in ["X-Cinnamon", "KDE", ""] {
                assert_eq!(recipe(Some(wm), desktop), CINNAMON, "{wm} {desktop}");
            }
        }
        assert_eq!(recipe(None, "X-Cinnamon"), CINNAMON);
        assert_eq!(recipe(None, ""), CINNAMON);
    }

    #[test]
    fn kwin_and_openbox_get_a_raised_desktop_window() {
        for r in [
            recipe(Some("KWin"), ""),
            recipe(Some("Openbox"), "LXQt"),
            recipe(None, "KDE"),
        ] {
            assert_eq!(r.type_hint, WindowTypeHint::Desktop);
            assert!(r.raise_over_desktop && r.keep_below && r.stick && r.skip_taskbar && r.skip_pager);
        }
    }

    #[test]
    fn a_layer_surface_whose_output_is_gone_is_shown_on_one_that_is_left() {
        let one = Rect::new(0, 0, 1920, 1080);
        let two = Rect::new(1920, 0, 1920, 1080);
        let size = (800, 833);
        assert_eq!(on_output(&[one, two], (2900, 100), size), Some((1, 980, 100)));
        assert_eq!(on_output(&[one], (2900, 100), size), Some((0, 1120, 100)));
        // partly off an output that has it: left where it is
        assert_eq!(on_output(&[one], (1400, 100), size), Some((0, 1400, 100)));
        assert_eq!(on_output(&[], (0, 0), size), None);
    }

    /// An AppImage that was moved, a program that was uninstalled: the menu must not say it starts.
    #[test]
    fn an_entry_whose_program_is_gone_is_off() {
        let here = std::env::current_exe().unwrap();
        assert!(entry_starts(&autostart::desktop_entry(here.to_str().unwrap())));
        assert!(!entry_starts(&autostart::desktop_entry("/no/such/Xmas Tree.AppImage")));
        assert!(entry_starts("[Desktop Entry]\nExec=xmas-tree\n"), "found on PATH");
    }

    #[test]
    fn the_lock_keeps_out_a_second_copy_with_or_without_a_bus() {
        let dir = std::env::temp_dir().join(format!("xt-claim-{}", std::process::id()));
        let guard = claim_instance(super::super::APP_ID).unwrap();
        for (first, second) in [(false, false), (false, true), (true, false), (true, true)] {
            let held = guard.claim(&dir, first).unwrap();
            assert!(held.is_some(), "{first} {second}");
            assert!(guard.claim(&dir, second).unwrap().is_none(), "{first} {second}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tiling_window_managers_never_get_the_dock() {
        for wm in TILING {
            let r = recipe(Some(wm), "");
            assert_eq!(r.type_hint, WindowTypeHint::Utility, "{wm}");
            assert!(!r.raise_over_desktop);
        }
    }
}
