//! Everything that depends on the operating system. The rest of the app has no `cfg(target_os)`.
//!
//! `linux`, `windows` and `macos` provide the same set of items:
//!
//! - `init_process()`: first thing in `main`, before any thread or GTK call.
//! - `APP_FLAGS`, `claim_instance(id) -> Option<InstanceGuard>` (`None`: another copy runs and was told to open the
//!   decorator), `InstanceGuard::confirm(app)` once GApplication has made this the primary copy (`false`: the same) and
//!   `InstanceGuard::on_second_launch`.
//! - `config_dir()`: where `tree.json` lives.
//! - `setup_window(window)`: keep the widget below normal windows; called before it is shown.
//! - `place(window, x, y)`, `reported_position(configure_event)` and `MoveDrag`: where the window is and moving it
//!   (on Windows and macOS: below, plain GTK).
//! - `Direct`: a way to put frames on screen without GTK's redraw (MIT-SHM on X11, nothing elsewhere).
//! - `on_terminate(window, f)`: run `f` on a signal (Linux, macOS) or when the session ends (Windows). A macOS logout is
//!   not hooked (not tried on a real Mac); the save 0.9 s after each change limits what it could lose.
//! - `before_menu(window, menu)`, `before_present()`, `release_freed_memory()`.
//! - `autostart_enabled()`, `set_autostart(on)`: start at login, read from and written to where the system keeps it.
//! - `add_fonts(files)`: give Pango the panel's embedded font for this process.
//! - `TITLE_BAR_CSS`: colours for the decorator's title bar where GTK draws it, else empty.
//! - `GTK_TESTS_RUN`: whether GTK can be initialised on the test harness's worker thread.

pub mod autostart;
pub mod paths;

#[cfg(any(windows, target_os = "macos", test))]
mod font_files;
mod lock;
#[cfg(any(windows, target_os = "macos", test))]
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
mod plain_place;
mod second_launch;
#[cfg(unix)]
mod socket_instance;

#[cfg(all(unix, not(target_os = "macos")))]
mod layer;
#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(all(unix, not(target_os = "macos")))]
mod raise;
#[cfg(all(unix, not(target_os = "macos")))]
mod session;
#[cfg(windows)]
mod windows;
#[cfg(all(unix, not(target_os = "macos")))]
mod wm;
#[cfg(all(unix, not(target_os = "macos")))]
mod xroot;
#[cfg(all(unix, not(target_os = "macos")))]
mod xshm;

#[cfg(all(unix, not(target_os = "macos")))]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(any(windows, target_os = "macos"))]
pub use plain_place::{MoveDrag, place, reported_position};
#[cfg(windows)]
pub use windows::*;

/// The application id of the widget. The dev knob `XMAS_INSTANCE` appends a suffix to it.
pub const APP_ID: &str = "io.github.xmastree.Desklet";

/// `Direct` where there is no direct way to the screen: it cannot be made, so every frame goes through GTK.
#[cfg(any(windows, target_os = "macos"))]
pub enum Direct {}

#[cfg(any(windows, target_os = "macos"))]
impl Direct {
    pub fn new(_: &gtk::gdk::Window, _: usize, _: usize) -> Option<Direct> {
        None
    }
    pub fn pixels(&self) -> std::ptr::NonNull<u32> {
        match *self {}
    }
    pub fn put(&mut self, _: &[render::Rect]) -> bool {
        match *self {}
    }
}
