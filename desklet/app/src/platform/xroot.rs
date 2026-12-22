//! Listening for property changes on the X root window, for the two watchers that need them.

use std::cell::Cell;
use std::ffi::{c_int, c_long, c_ulong, c_void};

/// Who is listening (bits).
pub const RAISE: u8 = 1;
pub const WM: u8 = 2;

const PROPERTY_CHANGE: c_long = 1 << 22;

/// Xlib's `XWindowAttributes`.
#[repr(C)]
struct Attributes {
    x_y_width_height_border_depth: [c_int; 6],
    visual: *mut c_void,
    root: c_ulong,
    class_and_gravities: [c_int; 3],
    backing_store: c_int,
    backing_planes: c_ulong,
    backing_pixel: c_ulong,
    save_under: c_int,
    colormap: c_ulong,
    map_installed: c_int,
    map_state: c_int,
    all_event_masks: c_long,
    your_event_mask: c_long,
    do_not_propagate_mask: c_long,
    override_redirect: c_int,
    screen: *mut c_void,
}

#[link(name = "X11")]
unsafe extern "C" {
    fn XGetWindowAttributes(dpy: *mut c_void, w: c_ulong, attributes: *mut Attributes) -> c_int;
    fn XSelectInput(dpy: *mut c_void, w: c_ulong, mask: c_long) -> c_int;
}

thread_local! {
    static USERS: Cell<u8> = const { Cell::new(0) };
    /// GDK had asked for property changes before anyone here did: they stay selected.
    static BEFORE: Cell<bool> = const { Cell::new(false) };
}

/// This client's event mask on `root`, which other parts of GDK have added to: only the one bit is changed.
///
/// # Safety
/// A live connection and its root window.
unsafe fn mask(dpy: *mut c_void, root: c_ulong) -> Option<c_long> {
    // SAFETY: the struct is plain data that Xlib fills
    unsafe {
        let mut attributes: Attributes = std::mem::zeroed();
        (XGetWindowAttributes(dpy, root, &mut attributes) != 0).then_some(attributes.your_event_mask)
    }
}

/// `who` wants the root window's property changes.
///
/// # Safety
/// A live connection and its root window.
pub unsafe fn listen(dpy: *mut c_void, root: c_ulong, who: u8) {
    // SAFETY: the caller's
    unsafe {
        let Some(have) = mask(dpy, root) else { return };
        if USERS.get() == 0 {
            BEFORE.set(have & PROPERTY_CHANGE != 0);
        }
        USERS.set(USERS.get() | who);
        XSelectInput(dpy, root, have | PROPERTY_CHANGE);
    }
}

/// `who` is done: with no one left the app is not woken by them any more.
///
/// # Safety
/// A live connection and its root window.
pub unsafe fn unlisten(dpy: *mut c_void, root: c_ulong, who: u8) {
    if USERS.get() & who == 0 {
        return;
    }
    USERS.set(USERS.get() & !who);
    if USERS.get() != 0 || BEFORE.get() {
        return;
    }
    // SAFETY: the caller's
    unsafe {
        if let Some(have) = mask(dpy, root) {
            XSelectInput(dpy, root, have & !PROPERTY_CHANGE);
        }
    }
}
