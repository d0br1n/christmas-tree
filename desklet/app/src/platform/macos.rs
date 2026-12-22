//! macOS.

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glib::translate::ToGlibPtr;
use gtk::gdk;
use gtk::prelude::*;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};

use super::socket_instance::{self, Claim};
use super::{APP_ID, autostart, lock, paths, second_launch};

/// There is no session bus: tell GLib so, or it looks for one (`dbus-launch`).
pub fn init_process() {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        // SAFETY: called first in `main`, before any other thread exists
        unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "disabled:") };
    }
}

/// Uniqueness is the lock file's job here.
pub const APP_FLAGS: gtk::gio::ApplicationFlags = gtk::gio::ApplicationFlags::NON_UNIQUE;

/// Holds the instance lock while the app runs.
pub struct InstanceGuard(#[allow(dead_code)] Option<std::fs::File>);

impl InstanceGuard {
    pub fn on_second_launch(&self, f: Rc<dyn Fn()>) {
        second_launch::set(f);
    }
}

pub fn claim_instance(id: &str) -> Option<InstanceGuard> {
    match socket_instance::claim(&config_dir(), &lock::instance_name(id), second_launch::post) {
        Ok(Claim::First(file)) => Some(InstanceGuard(Some(file))),
        Ok(Claim::Second) => None,
        Err(e) => {
            eprintln!("xmas-tree: cannot lock: {e}");
            Some(InstanceGuard(None))
        }
    }
}

pub fn config_dir() -> PathBuf {
    paths::config_dir(paths::Os::Mac, |name| std::env::var_os(name))
}

// libgdk-3 (already linked through gtk)
unsafe extern "C" {
    fn gdk_quartz_window_get_nswindow(window: *mut gdk::ffi::GdkWindow) -> *mut AnyObject;
}

/// `NSNormalWindowLevel - 1`: below every normal window, above the desktop icons, and it still gets clicks.
const BELOW_NORMAL: isize = -1;
/// `NSWindowCollectionBehavior`: canJoinAllSpaces | stationary | ignoresCycle.
const ALL_SPACES: usize = (1 << 0) | (1 << 4) | (1 << 6);
/// `NSApplicationActivationPolicyAccessory`: no Dock icon, no menu bar.
const ACCESSORY: isize = 1;

fn ns_app() -> *mut AnyObject {
    // SAFETY: `+[NSApplication sharedApplication]` on the main thread
    unsafe { msg_send![class!(NSApplication), sharedApplication] }
}

/// Below normal windows, on every Space, and no Dock icon. Call after GTK is initialised (GDK makes the process a
/// foreground application when it opens the display).
pub fn setup_window(window: &gtk::ApplicationWindow) {
    // not `Dock`: on macOS that hint floats the window above every application
    window.set_type_hint(gdk::WindowTypeHint::Normal);
    window.set_keep_below(true);
    // SAFETY: a message to the shared application on the main thread
    let _: Bool = unsafe { msg_send![ns_app(), setActivationPolicy: ACCESSORY] };
    // after map: GDK edits the collection behaviour itself before that
    window.connect_map(|w| {
        let Some(gw) = w.window() else { return };
        // SAFETY: the NSWindow of a mapped GDK window, on the main thread
        unsafe {
            let ns = gdk_quartz_window_get_nswindow(gw.to_glib_none().0);
            if !ns.is_null() {
                let _: () = msg_send![ns, setCollectionBehavior: ALL_SPACES];
                let _: () = msg_send![ns, setLevel: BELOW_NORMAL];
            }
        }
    });
}

/// SIGINT and SIGTERM run `f`.
pub fn on_terminate(_window: &gtk::ApplicationWindow, f: Rc<dyn Fn()>) {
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

/// An accessory application is not brought forward by showing a window.
pub fn before_present() {
    // SAFETY: a message to the shared application on the main thread
    let _: () = unsafe { msg_send![ns_app(), activateIgnoringOtherApps: Bool::YES] };
}

pub fn release_freed_memory() {}

pub fn before_menu(_window: &gtk::ApplicationWindow) {}

fn launch_agent() -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{APP_ID}.plist")))
}

pub fn autostart_enabled() -> bool {
    launch_agent()
        .and_then(std::fs::read_to_string)
        .is_ok_and(|t| autostart::plist_target(&t).is_some_and(|exe| Path::new(&exe).is_file()))
}

/// launchd reads the agent at the next login.
pub fn set_autostart(on: bool) -> io::Result<()> {
    let path = launch_agent()?;
    if on {
        autostart::write_entry(&path, &autostart::launch_agent_plist(&autostart::exe_path()?))
    } else {
        autostart::remove_entry(&path)
    }
}

/// Cocoa only works on the main thread, and the test harness gives GTK a worker thread.
#[cfg(test)]
pub const GTK_TESTS_RUN: bool = false;
