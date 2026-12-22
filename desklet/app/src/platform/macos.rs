//! macOS.

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glib::translate::ToGlibPtr;
use gtk::gdk;
use gtk::prelude::*;
use objc2::encode::{Encode, Encoding};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};

use super::socket_instance::{self, Claim};
use super::{APP_ID, autostart, font_files, lock, paths, second_launch};

/// The title bar keeps the system's look.
pub const TITLE_BAR_CSS: &str = "";

/// In the app bundle GTK's data is under `Contents/Resources`, not where the libraries were built to look.
fn use_bundled_data() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(contents) = exe.parent().and_then(Path::parent) else {
        return;
    };
    let res = contents.join("Resources");
    if !res.join("share").join("glib-2.0").is_dir() {
        return; // not the bundle
    }
    let vars = [
        ("XDG_DATA_DIRS", "share"),
        ("GSETTINGS_SCHEMA_DIR", "share/glib-2.0/schemas"),
        ("GTK_DATA_PREFIX", ""),
        ("GTK_EXE_PREFIX", ""),
        ("GTK_PATH", "lib/gtk-3.0"),
        ("GIO_MODULE_DIR", "lib/gio/modules"),
        ("GDK_PIXBUF_MODULE_FILE", "lib/gdk-pixbuf-2.0/loaders.cache"),
    ];
    for (name, path) in vars {
        // SAFETY: called first in `main`, before any other thread exists
        unsafe { std::env::set_var(name, res.join(path)) };
    }
}

/// There is no session bus: tell GLib so, or it looks for one (`dbus-launch`).
pub fn init_process() {
    use_bundled_data();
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
    /// The lock was taken before GTK started.
    pub fn confirm(&self, _: &gtk::Application) -> bool {
        true
    }

    pub fn on_second_launch(&self, f: Rc<dyn Fn()>) {
        second_launch::set(f);
        handle_reopen();
    }
}

/// Opening the running app again (Finder, Launchpad, the Dock) starts no second process: AppKit asks the application's
/// delegate instead.
unsafe extern "C-unwind" fn reopen(_: *mut AnyObject, _: Sel, _app: *mut AnyObject, _visible: Bool) -> Bool {
    second_launch::post();
    Bool::NO // nothing else for AppKit to do
}

/// Answer `applicationShouldHandleReopen:hasVisibleWindows:`. GTK sets an application delegate only when it registers
/// with the session, which this app does not ask for, so the delegate is made here.
fn handle_reopen() {
    // SAFETY: messages to the shared application on the main thread; the method's signature is the selector's; the
    // delegate is never released (NSApplication does not keep it alive)
    unsafe {
        let app = ns_app();
        let there: *mut AnyObject = msg_send![app, delegate];
        if !there.is_null() {
            eprintln!("xmas-tree: opening the app again will not open the decorator: it has a delegate already");
            return;
        }
        let Some(mut builder) = ClassBuilder::new(c"XmasTreeDelegate", class!(NSObject)) else {
            return;
        };
        builder.add_method(
            sel!(applicationShouldHandleReopen:hasVisibleWindows:),
            reopen as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
        let class = builder.register();
        let delegate: Option<Retained<AnyObject>> = msg_send![class, new];
        if let Some(delegate) = delegate {
            let _: () = msg_send![app, setDelegate: &*delegate];
            std::mem::forget(delegate);
        }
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

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

// SAFETY: the layout and encoding of `CGPoint`, which `NSPoint` is on 64-bit
unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Frame {
    origin: Point,
    size: Point,
}

// SAFETY: the layout and encoding of `CGRect`; `CGSize` is two doubles like `Point`
unsafe impl Encode for Frame {
    const ENCODING: Encoding = Encoding::Struct(
        "CGRect",
        &[
            Point::ENCODING,
            Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]),
        ],
    );
}

/// GDK drops a mouse press that arrives while another application is active: it only activates this one
/// (`gdk_event_translate` in `gdkevents-quartz.c`), so the first click on a desktop widget would do nothing. Window
/// filters run before that, so such a press is turned into the button event here.
unsafe extern "C" fn first_click(
    xevent: *mut gdk::ffi::GdkXEvent,
    event: *mut gdk::ffi::GdkEvent,
    data: glib::ffi::gpointer,
) -> gdk::ffi::GdkFilterReturn {
    // SAFETY: on quartz GDK passes the `NSEvent` being translated, on the main thread, and an empty `GdkEvent` that it
    // queues when the filter answers `TRANSLATE`
    unsafe {
        let ns = xevent as *mut AnyObject;
        let kind: usize = msg_send![ns, type];
        // NSEventTypeLeftMouseDown, NSEventTypeRightMouseDown
        let button = match kind {
            1 => 1,
            3 => 3,
            _ => return gdk::ffi::GDK_FILTER_CONTINUE,
        };
        let active: Bool = msg_send![ns_app(), isActive];
        if active.as_bool() {
            return gdk::ffi::GDK_FILTER_CONTINUE;
        }
        let ns_window: *mut AnyObject = msg_send![ns, window];
        let display = gdk::ffi::gdk_display_get_default();
        let seat = gdk::ffi::gdk_display_get_default_seat(display);
        let pointer = gdk::ffi::gdk_seat_get_pointer(seat);
        if ns_window.is_null() || pointer.is_null() {
            return gdk::ffi::GDK_FILTER_CONTINUE;
        }
        let at: Point = msg_send![ns, locationInWindow];
        let frame: Frame = msg_send![ns_window, frame];
        let window = data as *mut gdk::ffi::GdkWindow;
        let _: () = msg_send![ns_app(), activateIgnoringOtherApps: Bool::YES];
        let _: () = msg_send![ns_window, makeKeyWindow];
        if std::env::var_os("XMAS_TREE_TRACE").is_some_and(|v| v == "1") {
            eprintln!("xmas-tree: trace: press passed on to the inactive app");
        }

        // AppKit counts from the bottom left, GDK from the top left
        let (x, y) = (at.x, frame.size.y - at.y);
        let (mut left, mut top) = (0, 0);
        gdk::ffi::gdk_window_get_origin(window, &mut left, &mut top);
        let seconds: f64 = msg_send![ns, timestamp];
        let e = &mut *(event as *mut gdk::ffi::GdkEventButton);
        e.type_ = gdk::ffi::GDK_BUTTON_PRESS;
        // no reference of our own: GDK takes one for a translated event (`done:` in `gdkevents-quartz.c`)
        e.window = window;
        e.send_event = 0;
        e.time = (seconds * 1000.0) as u32;
        (e.x, e.y) = (x, y);
        (e.x_root, e.y_root) = (f64::from(left) + x, f64::from(top) + y);
        e.button = button;
        e.state = 0;
        e.axes = std::ptr::null_mut();
        e.device = pointer;
        gdk::ffi::gdk_event_set_source_device(event, pointer);
    }
    gdk::ffi::GDK_FILTER_TRANSLATE
}

/// Below normal windows, on every Space, and no Dock icon. Call after GTK is initialised (GDK makes the process a
/// foreground application when it opens the display).
pub fn setup_window(window: &gtk::ApplicationWindow) {
    // not `Dock`: on macOS that hint floats the window above every application
    window.set_type_hint(gdk::WindowTypeHint::Normal);
    window.set_keep_below(true);
    // SAFETY: a message to the shared application on the main thread
    let _: Bool = unsafe { msg_send![ns_app(), setActivationPolicy: ACCESSORY] };
    window.connect_realize(|w| {
        if let Some(gw) = w.window() {
            let ptr: *mut gdk::ffi::GdkWindow = gw.to_glib_none().0;
            // SAFETY: a realized window on the main thread; the filter's data is that window, which outlives its filters
            unsafe { gdk::ffi::gdk_window_add_filter(ptr, Some(first_click), ptr.cast()) };
        }
    });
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

/// Give Pango `fonts` (file name, contents) for this process, through Core Text. It also takes fonts from memory, but
/// leaves those out of the list of fonts Pango reads, so they are kept in `~/Library/Caches/xmas-tree/fonts`.
pub fn add_fonts(fonts: &[(&str, &[u8])]) -> io::Result<()> {
    use std::ffi::c_void;
    use std::os::unix::ffi::OsStrExt;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: *const c_void,
            path: *const u8,
            length: isize,
            is_directory: u8,
        ) -> *const c_void;
        fn CFRelease(object: *const c_void);
    }
    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        fn CTFontManagerRegisterFontsForURL(url: *const c_void, scope: u32, error: *mut *const c_void) -> bool;
    }
    // libpangocairo (already linked through gtk)
    unsafe extern "C" {
        fn pango_cairo_font_map_set_default(map: *mut c_void);
    }
    /// `kCTFontManagerScopeProcess`: for this process, until it ends.
    const THIS_PROCESS: u32 = 1;

    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = home.join("Library").join("Caches").join("xmas-tree").join("fonts");
    for path in font_files::write(&dir, fonts)? {
        let bytes = path.as_os_str().as_bytes();
        // SAFETY: the path's bytes live through the call that copies them; the URL is released here; a null error
        // pointer means it is not wanted
        let added = unsafe {
            let url =
                CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, 0);
            let added = !url.is_null() && CTFontManagerRegisterFontsForURL(url, THIS_PROCESS, std::ptr::null_mut());
            if !url.is_null() {
                CFRelease(url);
            }
            added
        };
        if !added {
            return Err(io::Error::other(format!("Core Text did not take {}", path.display())));
        }
    }
    // Pango lists the system's fonts once, when a font map is made: the next one, for the widgets made from now on, has
    // these. SAFETY: null drops this thread's default font map; what still uses it holds its own reference
    unsafe { pango_cairo_font_map_set_default(std::ptr::null_mut()) };
    Ok(())
}

/// GTK makes the menu transient for the widget, which on quartz makes it a child window: that is stacked with its
/// parent, below every normal window, whatever level it has itself. So once it is up it is taken off the widget again and
/// put at the menus' level.
pub fn before_menu(window: &gtk::ApplicationWindow, _menu: &gtk::Menu) {
    let window = window.clone();
    // runs once `popup_at_pointer`, which follows this call, has shown the menu
    glib::idle_add_local_once(move || {
        let Some(gw) = window.window() else { return };
        // SAFETY: messages to the NSWindow of a realized GDK window and to its child windows, on the main thread
        unsafe {
            let ns = gdk_quartz_window_get_nswindow(gw.to_glib_none().0);
            if !ns.is_null() {
                lift_children(ns);
            }
        }
    });
}

/// `NSPopUpMenuWindowLevel`.
const POPUP_MENU: isize = 101;

/// # Safety
/// `parent` is a live NSWindow, on the main thread.
unsafe fn lift_children(parent: *mut AnyObject) {
    // SAFETY: the caller's; `childWindows` is a copy (or nil), so removing from the window does not change it
    unsafe {
        let children: *mut AnyObject = msg_send![parent, childWindows];
        if children.is_null() {
            return;
        }
        let count: usize = msg_send![children, count];
        for i in 0..count {
            let child: *mut AnyObject = msg_send![children, objectAtIndex: i];
            let level: isize = msg_send![child, level];
            let _: () = msg_send![parent, removeChildWindow: child];
            let _: () = msg_send![child, setLevel: POPUP_MENU];
            let _: () = msg_send![child, orderFront: std::ptr::null_mut::<AnyObject>()];
            if std::env::var_os("XMAS_TREE_TRACE").is_some() {
                eprintln!("xmas-tree: trace: menu taken off the widget, its level was {level}");
            }
        }
    }
}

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

/// The app has no terminal, so a refusal is shown in a window.
fn explain(reason: &str) {
    before_present();
    let dialog = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::empty(),
        gtk::MessageType::Info,
        gtk::ButtonsType::Ok,
        "Start at login was not turned on",
    );
    dialog.set_secondary_text(Some(&format!(
        "The tree cannot start at login because {reason}. Drag \u{201c}Xmas Tree\u{201d} into the Applications \
         folder, open it from there and choose Start at login again."
    )));
    dialog.connect_response(|d, _| d.close());
    dialog.show();
}

/// launchd reads the agent at the next login.
pub fn set_autostart(on: bool) -> io::Result<()> {
    let path = launch_agent()?;
    if on {
        let exe = autostart::exe_path()?;
        let read_only = Path::new(&exe)
            .parent()
            .is_some_and(|dir| is_read_only(&dir.join(".xmas-tree-write-test")));
        if let Some(reason) = autostart::unstable_location(&exe, read_only) {
            explain(reason);
            return Err(io::Error::other(reason));
        }
        autostart::write_entry(&path, &autostart::launch_agent_plist(&exe))
    } else {
        autostart::remove_entry(&path)
    }
}

/// Whether a file cannot be made at `probe` because its volume is read-only.
fn is_read_only(probe: &Path) -> bool {
    match std::fs::OpenOptions::new().write(true).create_new(true).open(probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(probe);
            false
        }
        Err(e) => e.kind() == io::ErrorKind::ReadOnlyFilesystem,
    }
}

/// Cocoa only works on the main thread, and the test harness gives GTK a worker thread.
#[cfg(test)]
pub const GTK_TESTS_RUN: bool = false;
