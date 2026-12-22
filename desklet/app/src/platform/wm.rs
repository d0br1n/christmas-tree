//! The window manager can appear after the widget (a session that starts both at once), or be replaced. The widget's
//! hints depend on which one it is, so it is looked for again then.
//!
//! Nothing is watched while a window manager is known: GDK says when that one goes away
//! (`window-manager-changed`), and only until the next one has named itself are the root window's property changes
//! listened to.

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_long, c_uchar, c_ulong, c_void};
use std::ptr;
use std::rc::Rc;
use std::time::Duration;

use glib::translate::ToGlibPtr;
use gtk::gdk;
use gtk::prelude::*;

use super::xroot;

/// A window manager sets its properties one after the other: they are read this long after a change.
const SETTLE: Duration = Duration::from_millis(500);
/// How often a window manager that has announced itself without a name is asked again.
const RETRIES: u8 = 10;

type FilterFunc = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> c_int;

#[repr(C)]
struct XPropertyEvent {
    kind: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    window: c_ulong,
    atom: c_ulong,
}
const PROPERTY_NOTIFY: c_int = 28;

#[link(name = "X11")]
unsafe extern "C" {
    fn XInternAtom(dpy: *mut c_void, name: *const c_char, only_if_exists: c_int) -> c_ulong;
    fn XGetWindowProperty(
        dpy: *mut c_void,
        w: c_ulong,
        property: c_ulong,
        offset: c_long,
        length: c_long,
        delete: c_int,
        kind: c_ulong,
        kind_return: *mut c_ulong,
        format_return: *mut c_int,
        items_return: *mut c_ulong,
        after_return: *mut c_ulong,
        data: *mut *mut c_uchar,
    ) -> c_int;
    fn XFree(data: *mut c_void) -> c_int;
}

unsafe extern "C" {
    fn gdk_window_add_filter(window: *mut gdk::ffi::GdkWindow, function: FilterFunc, data: *mut c_void);
    fn gdk_x11_window_get_xid(window: *mut gdk::ffi::GdkWindow) -> c_ulong;
    fn gdk_x11_display_get_xdisplay(display: *mut gdk::ffi::GdkDisplay) -> *mut c_void;
    fn gdk_x11_display_error_trap_push(display: *mut gdk::ffi::GdkDisplay);
    fn gdk_x11_display_error_trap_pop(display: *mut gdk::ffi::GdkDisplay) -> c_int;
}

struct Watch {
    display: gdk::Display,
    dpy: *mut c_void,
    root: c_ulong,
    /// `_NET_SUPPORTING_WM_CHECK`, `_NET_WM_NAME`.
    check_atom: c_ulong,
    name_atom: c_ulong,
    listening: Cell<bool>,
    filtering: Cell<bool>,
    queued: Cell<bool>,
    retries: Cell<u8>,
    found: Box<dyn Fn(&str)>,
}

/// What the root window says about the window manager.
enum Wm {
    None,
    /// It is there but has no name (yet).
    Unnamed,
    Named(String),
}

impl Watch {
    /// Up to 1024 items of a property, with its format; empty if the window or the property is gone.
    fn property(&self, w: c_ulong, property: c_ulong) -> (c_int, Vec<u8>) {
        let (mut kind, mut format, mut items, mut after) = (0, 0, 0, 0);
        let mut data = ptr::null_mut();
        // SAFETY: live connection, out pointers to locals; `data` is copied and freed. Called inside an error trap.
        unsafe {
            let status = XGetWindowProperty(
                self.dpy,
                w,
                property,
                0,
                256,
                0,
                0,
                &mut kind,
                &mut format,
                &mut items,
                &mut after,
                &mut data,
            );
            let mut bytes = Vec::new();
            if status == 0 && !data.is_null() {
                // format 32 data is an array of C longs
                let size = match format {
                    32 => size_of::<c_ulong>(),
                    16 => 2,
                    _ => 1,
                };
                bytes = std::slice::from_raw_parts(data, items as usize * size).to_vec();
            }
            if !data.is_null() {
                XFree(data.cast());
            }
            (format, bytes)
        }
    }

    fn window_in(&self, w: c_ulong) -> Option<c_ulong> {
        let (format, bytes) = self.property(w, self.check_atom);
        let first = bytes.get(..size_of::<c_ulong>())?;
        (format == 32).then(|| c_ulong::from_ne_bytes(first.try_into().unwrap_or_default()))
    }

    fn read(&self) -> Wm {
        let dsp: *mut gdk::ffi::GdkDisplay = self.display.to_glib_none().0;
        // SAFETY: the display of this connection; the trap covers a check window that is gone
        unsafe { gdk_x11_display_error_trap_push(dsp) };
        let check = self.window_in(self.root).filter(|&w| self.window_in(w) == Some(w));
        let wm = match check {
            None => Wm::None,
            Some(w) => match self.property(w, self.name_atom) {
                (8, name) if !name.is_empty() => Wm::Named(String::from_utf8_lossy(&name).into_owned()),
                _ => Wm::Unnamed,
            },
        };
        // SAFETY: pops the trap pushed above
        unsafe { gdk_x11_display_error_trap_pop(dsp) };
        wm
    }

    fn listen(self: &Rc<Self>, on: bool) {
        self.listening.set(on);
        // SAFETY: the connection and root window the watch was made with; the filter is added once, with a `Watch`
        // that is leaked and so outlives it
        unsafe {
            if !on {
                xroot::unlisten(self.dpy, self.root, xroot::WM);
                return;
            }
            xroot::listen(self.dpy, self.root, xroot::WM);
            if !self.filtering.replace(true) {
                gdk_window_add_filter(ptr::null_mut(), filter, Box::into_raw(Box::new(self.clone())).cast());
            }
        }
    }

    fn queue(self: &Rc<Self>) {
        if !self.queued.replace(true) {
            let watch = self.clone();
            glib::timeout_add_local_once(SETTLE, move || watch.check());
        }
    }

    fn check(self: &Rc<Self>) {
        self.queued.set(false);
        match self.read() {
            Wm::Named(name) => {
                self.retries.set(0);
                self.listen(false);
                (self.found)(&name);
            }
            other => {
                if !self.listening.get() {
                    self.listen(true);
                }
                // the name is on another window, whose changes are not heard
                if matches!(other, Wm::Unnamed) && self.retries.get() < RETRIES {
                    self.retries.set(self.retries.get() + 1);
                    self.queue();
                }
            }
        }
    }
}

unsafe extern "C" fn filter(xevent: *mut c_void, _: *mut c_void, data: *mut c_void) -> c_int {
    // SAFETY: GDK passes an `XEvent`; `data` is the `Rc<Watch>` leaked by `listen`; the property event's fields are
    // read only when the type says it is one.
    unsafe {
        let event = &*xevent.cast::<XPropertyEvent>();
        if event.kind == PROPERTY_NOTIFY {
            let watch = &*data.cast::<Rc<Watch>>();
            if watch.listening.get() && event.window == watch.root && event.atom == watch.check_atom {
                watch.retries.set(0);
                watch.queue();
            }
        }
    }
    0 // GDK_FILTER_CONTINUE
}

/// Call `found` with the name of each window manager that shows up from now on. `known`: there is one now. X11 only.
pub fn watch(screen: &gdk::Screen, known: bool, found: impl Fn(&str) + 'static) {
    let display = screen.display();
    let Some(root) = screen.root_window() else { return };
    let dsp: *mut gdk::ffi::GdkDisplay = display.to_glib_none().0;
    // SAFETY: an X11 display (the caller's contract); the atom names are NUL terminated
    let watch = unsafe {
        let dpy = gdk_x11_display_get_xdisplay(dsp);
        let atom = |name: &std::ffi::CStr| XInternAtom(dpy, name.as_ptr(), 0);
        Rc::new(Watch {
            display,
            dpy,
            root: gdk_x11_window_get_xid(root.to_glib_none().0),
            check_atom: atom(c"_NET_SUPPORTING_WM_CHECK"),
            name_atom: atom(c"_NET_WM_NAME"),
            listening: Cell::new(false),
            filtering: Cell::new(false),
            queued: Cell::new(false),
            retries: Cell::new(0),
            found: Box::new(found),
        })
    };
    // GDK says this when the window manager it knows goes away (and when it first learns of one)
    let changed = RefCell::new(watch.clone());
    screen.connect_local("window-manager-changed", false, move |_| {
        changed.borrow().queue();
        None
    });
    if !known {
        watch.listen(true);
        watch.check(); // it may have come since it was asked for
    }
}
