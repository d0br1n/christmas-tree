//! Linux (and other X11 / Wayland Unixes).

use std::io;
use std::path::PathBuf;
use std::rc::Rc;

use gtk::gdk;
use gtk::prelude::*;

use super::{autostart, paths};

pub use super::xshm::Shm as Direct;

/// Nothing to prepare.
pub fn init_process() {}

/// GApplication on the session bus keeps one instance and forwards a second launch as another `activate`.
pub const APP_FLAGS: gtk::gio::ApplicationFlags = gtk::gio::ApplicationFlags::empty();

/// Held by `main` while the app runs (GApplication does the work here).
pub struct InstanceGuard;

impl InstanceGuard {
    pub fn on_second_launch(&self, _: Rc<dyn Fn()>) {}
}

pub fn claim_instance(_id: &str) -> Option<InstanceGuard> {
    Some(InstanceGuard)
}

pub fn config_dir() -> PathBuf {
    paths::config_dir(paths::Os::Linux, |name| std::env::var_os(name))
}

/// What the session says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Environment {
    /// `XDG_CURRENT_DESKTOP`, e.g. `X-Cinnamon`, `ubuntu:GNOME`, `KDE`.
    pub desktop: String,
    /// `XDG_SESSION_TYPE`: `x11`, `wayland`, ...
    pub session: String,
}

impl Environment {
    fn current() -> Environment {
        let var = |name| std::env::var(name).unwrap_or_default();
        Environment {
            desktop: var("XDG_CURRENT_DESKTOP"),
            session: var("XDG_SESSION_TYPE"),
        }
    }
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
}

/// The recipe for a window manager. One recipe for now, measured on Cinnamon (see
/// `docs/superpowers/specs/2026-12-18-window-spike-results.md` and its Task 16b addendum): `Dock` with `keep_below`
/// puts the window in Muffin's bottom layer, above the `Desktop` layer that `nemo-desktop` (the desktop icons) lives
/// in. With the `Desktop` type both share a layer and Muffin raises `nemo-desktop` above the widget whenever the empty
/// desktop is clicked, hiding the tree. No struts are set, so the dock reserves no screen space.
pub fn recipe(_env: &Environment) -> Recipe {
    Recipe {
        type_hint: gdk::WindowTypeHint::Dock,
        keep_below: true,
        skip_taskbar: true,
        skip_pager: true,
        stick: true,
    }
}

/// Set the hints on the not yet shown `window`.
pub fn setup_window(window: &gtk::ApplicationWindow) {
    let r = recipe(&Environment::current());
    window.set_type_hint(r.type_hint);
    window.set_skip_taskbar_hint(r.skip_taskbar);
    window.set_skip_pager_hint(r.skip_pager);
    if r.stick {
        window.stick();
    }
    window.set_keep_below(r.keep_below);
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

pub fn before_menu(_window: &gtk::ApplicationWindow) {}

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

/// `autostart/xmas-tree.desktop` under the config home: the entry `install.sh` writes.
fn autostart_entry() -> PathBuf {
    let mut dir = config_dir();
    dir.pop();
    dir.join("autostart").join("xmas-tree.desktop")
}

pub fn autostart_enabled() -> bool {
    std::fs::read_to_string(autostart_entry()).is_ok_and(|t| autostart::desktop_entry_enabled(&t))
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

    #[test]
    fn every_session_gets_the_cinnamon_recipe_for_now() {
        let today = Recipe {
            type_hint: gdk::WindowTypeHint::Dock, // not `Desktop`: see `recipe`
            keep_below: true,
            skip_taskbar: true,
            skip_pager: true,
            stick: true,
        };
        for (desktop, session) in [("X-Cinnamon", "x11"), ("KDE", "wayland"), ("XFCE", "x11"), ("", "")] {
            let env = Environment {
                desktop: desktop.into(),
                session: session.into(),
            };
            assert_eq!(recipe(&env), today, "{env:?}");
        }
    }
}
