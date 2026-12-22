//! Windows.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::io;
use std::path::PathBuf;
use std::ptr;
use std::rc::Rc;

use glib::translate::ToGlibPtr;
use gtk::gdk;
use gtk::prelude::*;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, FALSE, HWND, POINT, RECT, WAIT_OBJECT_0};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, EVENT_SYSTEM_FOREGROUND, GA_ROOT, GetAncestor, GetCursorPos,
    GetForegroundWindow, GetShellWindow, GetWindowRect, HWND_BOTTOM, IsIconic, IsWindow, IsWindowVisible, MSG,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, WINDOWPOS,
    WINEVENT_OUTOFCONTEXT, WM_ENDSESSION, WM_WINDOWPOSCHANGING, WindowFromPoint,
};

use super::{autostart, font_files, lock, paths, second_launch};

/// GTK draws the decorator's title bar here, so it can take the chest's colours.
pub const TITLE_BAR_CSS: &str = include_str!("../title_bar.css");

/// GTK's GApplication would start a D-Bus daemon (`gdbus.exe`) for a bus nothing else uses: point it at no bus.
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
    /// The lock was taken before GTK started.
    pub fn confirm(&self, _: &gtk::Application) -> bool {
        true
    }

    pub fn on_second_launch(&self, f: Rc<dyn Fn()>) {
        second_launch::set(f);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// One copy per user: the lock file. A second launch sets a named event the first one waits on.
pub fn claim_instance(id: &str) -> Option<InstanceGuard> {
    let name = lock::instance_name(id);
    let event = wide(&format!("Local\\xmas-tree-{name}"));
    // Made before the lock is tried, so there is never a lock holder without an event: auto-reset, unsignalled (or the
    // first copy's, which this opens). A signal waits there until the first copy's thread takes it.
    // SAFETY: a NUL-terminated name; the handle lives as long as the process
    let handle = unsafe { CreateEventW(ptr::null(), FALSE, FALSE, event.as_ptr()) };
    let file = match lock::try_lock(&config_dir().join(format!("{name}.lock"))) {
        Ok(Some(file)) => file,
        Ok(None) => {
            // SAFETY: the handle made above (a null one only fails the call)
            unsafe {
                // this process was just launched by the user: let the first one raise its window
                AllowSetForegroundWindow(ASFW_ANY);
                SetEvent(handle);
            }
            return None;
        }
        Err(e) => {
            eprintln!("xmas-tree: cannot lock: {e}");
            return Some(InstanceGuard(None));
        }
    };
    if !handle.is_null() {
        let handle = handle as usize;
        std::thread::spawn(move || {
            // SAFETY: the handle is never closed
            while unsafe { WaitForSingleObject(handle as *mut c_void, INFINITE) } == WAIT_OBJECT_0 {
                second_launch::post();
            }
        });
    }
    Some(InstanceGuard(Some(file)))
}

pub fn config_dir() -> PathBuf {
    paths::config_dir(paths::Os::Windows, |name| std::env::var_os(name))
}

// libgdk-3 (already linked through gtk)
unsafe extern "C" {
    fn gdk_win32_window_get_impl_hwnd(window: *mut gdk::ffi::GdkWindow) -> HWND;
}

thread_local!(static SESSION_END: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) });

/// Sees the widget window's messages before GDK does.
unsafe extern "C" fn filter(
    xevent: *mut gdk::ffi::GdkXEvent,
    _event: *mut gdk::ffi::GdkEvent,
    _data: glib::ffi::gpointer,
) -> gdk::ffi::GdkFilterReturn {
    // SAFETY: on Windows GDK passes the `MSG` being handled; for WM_WINDOWPOSCHANGING its lParam is the `WINDOWPOS`
    // the system reads back after the window procedure returns.
    unsafe {
        let msg = &*(xevent as *const MSG);
        match msg.message {
            // whatever wants to move the window in the z-order (a click, Alt-Tab): it goes to the bottom
            WM_WINDOWPOSCHANGING => {
                let pos = &mut *(msg.lParam as *mut WINDOWPOS);
                if pos.flags & SWP_NOZORDER == 0 {
                    pos.hwndInsertAfter = HWND_BOTTOM;
                }
            }
            WM_ENDSESSION if msg.wParam != 0 => {
                if let Some(f) = SESSION_END.with(|s| s.borrow().clone()) {
                    f();
                }
            }
            _ => {}
        }
    }
    gdk::ffi::GDK_FILTER_CONTINUE
}

/// A tool window (no taskbar button, not in Alt-Tab) that never takes the focus and stays at the bottom.
pub fn setup_window(window: &gtk::ApplicationWindow) {
    window.set_type_hint(gdk::WindowTypeHint::Utility);
    window.set_skip_taskbar_hint(true);
    window.set_skip_pager_hint(true);
    window.set_accept_focus(false);
    window.set_focus_on_map(false);
    window.set_keep_below(true);
    window.connect_realize(|w| {
        if let Some(gw) = w.window() {
            // SAFETY: a realized window on the GTK thread; the filter takes no data and lives for the program
            unsafe { gdk::ffi::gdk_window_add_filter(gw.to_glib_none().0, Some(filter), ptr::null_mut()) };
        }
        if let Some(widget) = hwnd_of(w) {
            watch_foreground(widget);
        }
    });
    window.connect_map(|w| {
        if let Some(gw) = w.window() {
            // SAFETY: the HWND of a mapped GDK window on this thread
            unsafe {
                let hwnd = gdk_win32_window_get_impl_hwnd(gw.to_glib_none().0);
                SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    });
}

/// A logoff or shutdown (WM_ENDSESSION to the widget window) runs `f`. Windows has no SIGTERM.
pub fn on_terminate(_window: &gtk::ApplicationWindow, f: Rc<dyn Fn()>) {
    SESSION_END.with(|s| *s.borrow_mut() = Some(f));
}

pub fn before_present() {}

/// The window of a realized GDK window.
fn hwnd_of(window: &impl IsA<gtk::Widget>) -> Option<HWND> {
    // SAFETY: a realized GDK window on this thread
    window
        .window()
        .map(|gw| unsafe { gdk_win32_window_get_impl_hwnd(gw.to_glib_none().0) })
}

thread_local! {
    static WIDGET: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    /// The window other than the widget that had the foreground last.
    static BEFORE_MENU: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
}

fn remember_foreground(front: HWND) {
    if !front.is_null() && front != WIDGET.get() {
        BEFORE_MENU.set(front);
    }
}

/// Runs on the GTK thread, from its message loop.
unsafe extern "system" fn foreground_changed(_: HWINEVENTHOOK, _: u32, front: HWND, _: i32, _: i32, _: u32, _: u32) {
    remember_foreground(front);
}

/// Be told of every foreground change, for [`before_menu`] to know whom the menu takes it from. Asking at the click is
/// too late: the widget can have the foreground by then.
fn watch_foreground(widget: HWND) {
    WIDGET.set(widget);
    // SAFETY: an out-of-context hook with a function that lives as long as the program; never removed
    unsafe {
        remember_foreground(GetForegroundWindow());
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            ptr::null_mut(),
            Some(foreground_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
    }
}

/// GDK's menu grab is `SetCapture`, which for a background window ends at its own thread's windows: a click elsewhere
/// would leave the menu up, and Esc and the arrow keys would go to another program. So the widget is made the
/// foreground window while its menu is open (the z-order filter keeps it at the bottom), and gives that up again when
/// the menu closes: a window another program opens would otherwise go under the tree.
pub fn before_menu(window: &gtk::ApplicationWindow, menu: &gtk::Menu) {
    let Some(widget) = hwnd_of(window) else { return };
    // SAFETY: a plain call
    unsafe { SetForegroundWindow(widget) };
    menu.connect_deactivate(move |menu| {
        let clicked = clicked_outside(menu);
        // after the chosen item has done its work: *Decorate…* brings the decorator to the front
        glib::idle_add_local_once(move || give_foreground_back(widget, clicked));
    });
}

/// The window the user clicked to close the menu; `None` when it was closed otherwise (Esc, an item).
fn clicked_outside(menu: &gtk::Menu) -> Option<HWND> {
    let kind = gtk::current_event()?.event_type();
    if !matches!(kind, gdk::EventType::ButtonPress | gdk::EventType::ButtonRelease) {
        return None;
    }
    let menu = hwnd_of(&menu.toplevel()?)?;
    // SAFETY: out pointers to locals; a window that is gone only makes the calls fail
    unsafe {
        let mut at = POINT { x: 0, y: 0 };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetCursorPos(&mut at) == 0 || GetWindowRect(menu, &mut rect) == 0 {
            return None;
        }
        let inside = at.x >= rect.left && at.x < rect.right && at.y >= rect.top && at.y < rect.bottom;
        (!inside).then(|| GetAncestor(WindowFromPoint(at), GA_ROOT))
    }
}

/// The menu is closed. If the widget still has the foreground, pass it on: to the window that was clicked (the menu's
/// grab took that click, so the window has not been activated by it), else to the one that had it, else to the desktop.
fn give_foreground_back(widget: HWND, clicked: Option<HWND>) {
    // SAFETY: plain calls on any handle value
    unsafe {
        // someone else has it already (the decorator), or a new menu is up and needs it
        if GetForegroundWindow() != widget || gtk::grab_get_current().is_some() {
            return;
        }
        let usable = |w: &HWND| {
            !w.is_null() && *w != widget && IsWindow(*w) != 0 && IsWindowVisible(*w) != 0 && IsIconic(*w) == 0
        };
        let to = clicked
            .filter(usable)
            .or_else(|| Some(BEFORE_MENU.get()).filter(usable))
            .unwrap_or_else(|| GetShellWindow());
        if std::env::var_os("XMAS_TREE_TRACE").is_some() {
            let before = BEFORE_MENU.get();
            eprintln!("xmas-tree: trace: menu closed: clicked {clicked:?}, before {before:?}, foreground to {to:?}");
        }
        SetForegroundWindow(to);
    }
}

pub fn release_freed_memory() {}

/// Give Pango `fonts` (file name, contents) for this process. DirectWrite reads them from files, so they are kept in
/// `%LOCALAPPDATA%\xmas-tree\fonts`.
pub fn add_fonts(fonts: &[(&str, &[u8])]) -> io::Result<()> {
    use std::ffi::{CString, c_char, c_int};

    // libpango and libpangocairo (already linked through gtk); `pango_font_map_add_font_file` is there since 1.56
    unsafe extern "C" {
        fn pango_cairo_font_map_get_default() -> *mut gtk::pango::ffi::PangoFontMap;
        fn pango_font_map_add_font_file(
            map: *mut gtk::pango::ffi::PangoFontMap,
            path: *const c_char,
            error: *mut *mut glib::ffi::GError,
        ) -> c_int;
    }

    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = base.join("xmas-tree").join("fonts");
    for path in font_files::write(&dir, fonts)? {
        let path = path.to_str().ok_or_else(|| io::Error::other("not a Unicode path"))?;
        let path = CString::new(path)?;
        let mut error = ptr::null_mut();
        // SAFETY: Pango's default font map is borrowed, on the thread that uses it; `path` lives through the call, and
        // an error returned is ours to free
        unsafe {
            if pango_font_map_add_font_file(pango_cairo_font_map_get_default(), path.as_ptr(), &mut error) == 0 {
                let why = if error.is_null() {
                    String::from("Pango did not take it")
                } else {
                    let e: glib::Error = glib::translate::from_glib_full(error);
                    e.to_string()
                };
                return Err(io::Error::other(why));
            }
        }
    }
    Ok(())
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE: &str = "xmas-tree";

/// The value's bytes under `HKCU\key`, if it is there with the asked type.
fn reg_read(key: &str, value: &str, kind: u32) -> Option<Vec<u8>> {
    let (key, value) = (wide(key), wide(value));
    let mut data = vec![0u8; 2048];
    let mut len = data.len() as u32;
    // SAFETY: NUL-terminated names and a buffer of `len` bytes
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            kind,
            ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut len,
        )
    };
    (status == ERROR_SUCCESS).then(|| {
        data.truncate(len as usize);
        data
    })
}

fn reg_write_string(key: &str, value: &str, text: &str) -> io::Result<()> {
    let (key, value, text) = (wide(key), wide(value), wide(text));
    // SAFETY: NUL-terminated strings; the size is the data's in bytes, with its NUL
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            REG_SZ,
            text.as_ptr().cast(),
            (text.len() * 2) as u32,
        )
    };
    match status {
        ERROR_SUCCESS => Ok(()),
        e => Err(io::Error::from_raw_os_error(e as i32)),
    }
}

/// Delete a value; one that is not there is fine.
fn reg_delete(key: &str, value: &str) -> io::Result<()> {
    let (key, value) = (wide(key), wide(value));
    // SAFETY: NUL-terminated names
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        e => Err(io::Error::from_raw_os_error(e as i32)),
    }
}

pub fn autostart_enabled() -> bool {
    reg_read(RUN_KEY, VALUE, RRF_RT_REG_SZ).is_some_and(|b| {
        let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        autostart::run_target_exists(&String::from_utf16_lossy(&units))
    }) && !reg_read(APPROVED_KEY, VALUE, RRF_RT_REG_BINARY).is_some_and(|b| autostart::startup_disabled(&b))
}

pub fn set_autostart(on: bool) -> io::Result<()> {
    if on {
        reg_write_string(RUN_KEY, VALUE, &autostart::run_command(&autostart::exe_path()?))?;
        // a "disabled" mark left by Task Manager would keep it off
        reg_delete(APPROVED_KEY, VALUE)
    } else {
        reg_delete(RUN_KEY, VALUE)
    }
}

#[cfg(test)]
pub const GTK_TESTS_RUN: bool = true;

#[cfg(test)]
mod tests {
    use super::*;

    /// Under a scratch key, not the Run key.
    #[test]
    fn registry_values_round_trip() {
        let key = format!(r"Software\xmas-tree-test-{}", std::process::id());
        assert_eq!(reg_read(&key, "v", RRF_RT_REG_SZ), None);
        reg_write_string(&key, "v", r#""C:\a b\x.exe""#).unwrap();
        let bytes = reg_read(&key, "v", RRF_RT_REG_SZ).expect("written");
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(
            String::from_utf16_lossy(&units).trim_end_matches('\0'),
            r#""C:\a b\x.exe""#
        );
        reg_delete(&key, "v").unwrap();
        assert_eq!(reg_read(&key, "v", RRF_RT_REG_SZ), None);
        reg_delete(&key, "v").unwrap();
        let wide_key = wide(&key);
        // SAFETY: deletes the empty scratch key made above
        unsafe { windows_sys::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, wide_key.as_ptr()) };
    }
}
