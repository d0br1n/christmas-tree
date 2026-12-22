//! Everything that depends on the operating system. The rest of the app has no `cfg(target_os)`.
//!
//! `linux`, `windows` and `macos` provide the same set of items:
//!
//! - `init_process()`: first thing in `main`, before any thread or GTK call.
//! - `APP_FLAGS`, `claim_instance(id) -> Option<InstanceGuard>` (`None`: another copy runs and was told to open the
//!   decorator) and `InstanceGuard::on_second_launch`.
//! - `config_dir()`: where `tree.json` lives.
//! - `setup_window(window)`: keep the widget below normal windows; called before it is shown.
//! - `place(window, x, y)`, `reported_position(configure_event)` and `MoveDrag`: where the window is and moving it
//!   (on Windows and macOS: below, plain GTK).
//! - `Direct`: a way to put frames on screen without GTK's redraw (MIT-SHM on X11, nothing elsewhere).
//! - `on_terminate(window, f)`: run `f` on a signal (Linux, macOS) or when the session ends (Windows). A macOS logout
//!   sends neither; the save 0.9 s after each change covers it.
//! - `before_menu(window)`, `before_present()`, `release_freed_memory()`.
//! - `autostart_enabled()`, `set_autostart(on)`: start at login, read from and written to where the system keeps it.
//! - `GTK_TESTS_RUN`: whether GTK can be initialised on the test harness's worker thread.

pub mod autostart;
pub mod paths;

#[cfg(any(windows, target_os = "macos", test))]
mod lock;
#[cfg(any(windows, target_os = "macos"))]
mod second_launch;
#[cfg(all(unix, any(target_os = "macos", test)))]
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
mod xshm;

#[cfg(all(unix, not(target_os = "macos")))]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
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

/// Put the window at `(x, y)`.
#[cfg(any(windows, target_os = "macos"))]
pub fn place(window: &gtk::ApplicationWindow, x: i32, y: i32) {
    use gtk::prelude::*;
    window.move_(x, y);
}

/// Where a configure event says the window is.
#[cfg(any(windows, target_os = "macos"))]
pub fn reported_position(event: &gtk::gdk::EventConfigure) -> Option<(i32, i32)> {
    Some(event.position())
}

/// A drag that moves the window (*Move*): it follows the pointer.
#[cfg(any(windows, target_os = "macos"))]
#[derive(Clone, Copy)]
pub struct MoveDrag {
    grab: (f64, f64),
    start: (i32, i32),
}

#[cfg(any(windows, target_os = "macos"))]
impl MoveDrag {
    pub fn begin(window: &gtk::ApplicationWindow, event: &gtk::gdk::EventButton) -> MoveDrag {
        use gtk::prelude::*;
        MoveDrag {
            grab: event.root(),
            start: window.position(),
        }
    }

    /// `None`: the configure events report the position.
    pub fn motion(&self, window: &gtk::ApplicationWindow, event: &gtk::gdk::EventMotion) -> Option<(i32, i32)> {
        use gtk::prelude::*;
        let (rx, ry) = event.root();
        window.move_(
            self.start.0 + (rx - self.grab.0).round() as i32,
            self.start.1 + (ry - self.grab.1).round() as i32,
        );
        None
    }

    pub fn end(&self, _: &gtk::ApplicationWindow, _: &gtk::gdk::EventButton) -> Option<(i32, i32)> {
        None
    }
}
