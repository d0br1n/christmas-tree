//! wlr-layer-shell through `libgtk-layer-shell.so.0`, loaded at run time so the one binary also starts where the
//! library is not installed.

use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

use glib::translate::ToGlibPtr;
use gtk::gdk;
use gtk::prelude::*;

/// `GtkLayerShellLayer` and `GtkLayerShellEdge` values.
const LAYER_BOTTOM: c_int = 1;
const EDGE_LEFT: c_int = 0;
const EDGE_TOP: c_int = 2;

type Window = *mut gtk::ffi::GtkWindow;

pub struct Lib {
    is_supported: unsafe extern "C" fn() -> c_int,
    init_for_window: unsafe extern "C" fn(Window),
    set_layer: unsafe extern "C" fn(Window, c_int),
    set_anchor: unsafe extern "C" fn(Window, c_int, c_int),
    set_margin: unsafe extern "C" fn(Window, c_int, c_int),
    set_exclusive_zone: unsafe extern "C" fn(Window, c_int),
    set_monitor: unsafe extern "C" fn(Window, *mut gdk::ffi::GdkMonitor),
    set_namespace: unsafe extern "C" fn(Window, *const c_char),
}

unsafe extern "C" {
    fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}
const RTLD_NOW: c_int = 2;

/// The library, or `None` when it (or a function of it) is missing.
pub fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(load).as_ref()
}

#[allow(clippy::missing_transmute_annotations)] // each is the type of the field it fills
fn load() -> Option<Lib> {
    // SAFETY: the name is NUL terminated; the handle is never closed, so the functions stay valid.
    let handle = unsafe { dlopen(c"libgtk-layer-shell.so.0".as_ptr(), RTLD_NOW) };
    if handle.is_null() {
        return None;
    }
    macro_rules! symbol {
        ($name:literal) => {{
            // SAFETY: a live handle and a NUL-terminated name.
            let p = unsafe { dlsym(handle, $name.as_ptr()) };
            if p.is_null() {
                return None;
            }
            // SAFETY: the symbol has the C signature of the field it fills (gtk-layer-shell.h).
            unsafe { std::mem::transmute::<*mut c_void, _>(p) }
        }};
    }
    Some(Lib {
        is_supported: symbol!(c"gtk_layer_is_supported"),
        init_for_window: symbol!(c"gtk_layer_init_for_window"),
        set_layer: symbol!(c"gtk_layer_set_layer"),
        set_anchor: symbol!(c"gtk_layer_set_anchor"),
        set_margin: symbol!(c"gtk_layer_set_margin"),
        set_exclusive_zone: symbol!(c"gtk_layer_set_exclusive_zone"),
        set_monitor: symbol!(c"gtk_layer_set_monitor"),
        set_namespace: symbol!(c"gtk_layer_set_namespace"),
    })
}

impl Lib {
    /// Make the not yet realized `window` a layer surface below the normal windows, placed from the top left of its
    /// output, reserving no space. `false` when the display cannot do that. GTK must be initialised.
    pub fn attach(&self, window: &gtk::Window) -> bool {
        let w: Window = window.to_glib_none().0;
        // SAFETY: GTK thread, and a live GtkWindow that is not realized yet.
        unsafe {
            if (self.is_supported)() == 0 {
                return false;
            }
            (self.init_for_window)(w);
            // KWin takes a surface's window type from its namespace, and *Show Desktop* hides all but a few types
            (self.set_namespace)(w, c"desktop".as_ptr());
            (self.set_layer)(w, LAYER_BOTTOM);
            (self.set_anchor)(w, EDGE_LEFT, 1);
            (self.set_anchor)(w, EDGE_TOP, 1);
            // -1: margins count from the output's corner, whatever panels reserve
            (self.set_exclusive_zone)(w, -1);
        }
        true
    }

    /// The distance from the output's left and top edges.
    pub fn set_position(&self, window: &gtk::Window, left: i32, top: i32) {
        let w: Window = window.to_glib_none().0;
        // SAFETY: GTK thread, a live window that `attach` took.
        unsafe {
            (self.set_margin)(w, EDGE_LEFT, left);
            (self.set_margin)(w, EDGE_TOP, top);
        }
    }

    pub fn set_monitor(&self, window: &gtk::Window, monitor: &gdk::Monitor) {
        let w: Window = window.upcast_ref::<gtk::Window>().to_glib_none().0;
        // SAFETY: GTK thread, a live window that `attach` took and a live monitor.
        unsafe { (self.set_monitor)(w, monitor.to_glib_none().0) }
    }
}
