//! Keep the widget above the desktop-icons window on window managers where both are of the `Desktop` type (KWin,
//! Openbox): a click on the empty desktop raises the icons window over the widget, so it is raised again.
//!
//! Event driven: the window manager announces every restack in the root property `_NET_CLIENT_LIST_STACKING`. A raise
//! only reorders the window inside the desktop layer, so it never goes over a normal window.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_long, c_uchar, c_ulong, c_void};
use std::ptr;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glib::translate::ToGlibPtr;
use gtk::gdk;
use gtk::prelude::*;

use super::xroot;

/// At most this many raises in [`BURST_WINDOW`], against another program that raises itself after every raise.
const BURST: usize = 8;
const BURST_WINDOW: Duration = Duration::from_secs(2);
/// Raising stops after the limit has been hit this often without a pause of [`QUIET`].
const HITS: u8 = 2;
/// This long without the widget being covered forgets what happened before.
const QUIET: Duration = Duration::from_secs(10);
/// A retry is timed this much after the window's end, so that it is not early.
const MARGIN: Duration = Duration::from_millis(50);

/// What to do about a stacking order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Raise,
    /// Look again after this long: the widget is covered, but the limit is used up.
    Later(Duration),
    Leave,
}

/// Decides when to raise. It cannot loop: an arrangement in which the widget is not covered asks for nothing (that is
/// what a successful raise produces), and an arrangement that is unchanged by a raise (the window manager refused) is
/// not answered twice. At the limit of [`BURST`] raises a covering gets its raise when the window has passed (a user
/// clicking fast); a program that fights on to the limit again is given up on, until it has left the widget alone for
/// [`QUIET`].
#[derive(Default)]
pub struct Raiser {
    /// The stacking list the last raise answered, until an uncovered one is seen.
    answered: Option<Vec<c_ulong>>,
    recent: VecDeque<Instant>,
    last_covered: Option<Instant>,
    hits: u8,
    /// A [`Verdict::Later`] is out until then.
    held_until: Option<Instant>,
}

impl Raiser {
    /// `stacking` is bottom to top; `covered`: a foreign desktop window is above the widget.
    pub fn should_raise(&mut self, stacking: &[c_ulong], covered: bool, now: Instant) -> Verdict {
        if !covered {
            self.answered = None;
            return Verdict::Leave;
        }
        if self.last_covered.is_none_or(|t| now.duration_since(t) >= QUIET) {
            self.recent.clear();
            self.hits = 0;
            self.held_until = None;
        }
        self.last_covered = Some(now);
        if self.hits >= HITS || self.held_until.is_some_and(|t| now < t) || self.answered.as_deref() == Some(stacking) {
            return Verdict::Leave;
        }
        while self
            .recent
            .front()
            .is_some_and(|t| now.duration_since(*t) >= BURST_WINDOW)
        {
            self.recent.pop_front();
        }
        if let Some(&oldest) = self.recent.front()
            && self.recent.len() >= BURST
        {
            self.hits += 1;
            if self.hits >= HITS {
                return Verdict::Leave;
            }
            let until = oldest + BURST_WINDOW;
            self.held_until = Some(until);
            return Verdict::Later(until.saturating_duration_since(now) + MARGIN);
        }
        self.recent.push_back(now);
        self.answered = Some(stacking.to_vec());
        Verdict::Raise
    }
}

/// Is one of the windows above `ours` another program's desktop window?
pub fn covered(stacking: &[c_ulong], ours: c_ulong, is_foreign_desktop: impl Fn(c_ulong) -> bool) -> bool {
    let above = stacking.iter().skip_while(|&&w| w != ours).skip(1);
    above.copied().any(is_foreign_desktop)
}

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

#[repr(C)]
struct XClassHint {
    name: *mut c_char,
    class: *mut c_char,
}

type FilterFunc = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> c_int;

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
    fn XGetClassHint(dpy: *mut c_void, w: c_ulong, hint: *mut XClassHint) -> c_int;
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
    window: gtk::Window,
    display: gdk::Display,
    dpy: *mut c_void,
    root: c_ulong,
    /// `_NET_CLIENT_LIST_STACKING`, `_NET_WM_WINDOW_TYPE`, `_NET_WM_WINDOW_TYPE_DESKTOP`.
    stacking: c_ulong,
    window_type: c_ulong,
    desktop: c_ulong,
    /// The window manager in charge is one that needs this; see [`unwatch`].
    active: Cell<bool>,
    /// A check is queued; several property changes make one check.
    queued: Cell<bool>,
    raiser: RefCell<Raiser>,
    /// Dev knob `XMAS_TRACE_RAISE=1`: one line per raise.
    trace: bool,
}

impl Watch {
    /// A 32-bit property of `w` as a list, empty if the window or the property is gone. Call inside an error trap.
    fn property(&self, w: c_ulong, property: c_ulong) -> Vec<c_ulong> {
        let (mut kind, mut format, mut items, mut after) = (0, 0, 0, 0);
        let mut data = ptr::null_mut();
        // SAFETY: live connection, out pointers to locals; `data` is freed below.
        unsafe {
            let status = XGetWindowProperty(
                self.dpy,
                w,
                property,
                0,
                4096,
                0,
                0,
                &mut kind,
                &mut format,
                &mut items,
                &mut after,
                &mut data,
            );
            let mut list = Vec::new();
            if status == 0 && format == 32 && !data.is_null() {
                // format 32 data is an array of C longs
                list = std::slice::from_raw_parts(data.cast::<c_ulong>(), items as usize).to_vec();
            }
            if !data.is_null() {
                XFree(data.cast());
            }
            list
        }
    }

    /// `WM_CLASS`'s class, so that a second copy of the widget is not taken for the desktop.
    fn class_of(&self, w: c_ulong) -> Option<std::ffi::CString> {
        let mut hint = XClassHint {
            name: ptr::null_mut(),
            class: ptr::null_mut(),
        };
        // SAFETY: live connection; both strings are copied and freed.
        unsafe {
            if XGetClassHint(self.dpy, w, &mut hint) == 0 {
                return None;
            }
            let class = (!hint.class.is_null()).then(|| std::ffi::CStr::from_ptr(hint.class).to_owned());
            XFree(hint.name.cast());
            XFree(hint.class.cast());
            class
        }
    }

    fn check(self: &Rc<Self>) {
        self.queued.set(false);
        if !self.active.get() {
            return;
        }
        let Some(gw) = self.window.window() else { return };
        let dsp: *mut gdk::ffi::GdkDisplay = self.display.to_glib_none().0;
        // SAFETY: a realized X11 window; the traps cover windows that vanish while they are asked about.
        let (ours, stacking, covered) = unsafe {
            let ours = gdk_x11_window_get_xid(gw.to_glib_none().0);
            gdk_x11_display_error_trap_push(dsp);
            let stacking = self.property(self.root, self.stacking);
            let own_class = self.class_of(ours);
            let covered = covered(&stacking, ours, |w| {
                self.property(w, self.window_type).contains(&self.desktop) && self.class_of(w) != own_class
            });
            gdk_x11_display_error_trap_pop(dsp);
            (ours, stacking, covered)
        };
        let verdict = self
            .raiser
            .borrow_mut()
            .should_raise(&stacking, covered, Instant::now());
        match verdict {
            Verdict::Raise => {
                if self.trace {
                    eprintln!("xmas-tree: raise 0x{ours:x} over the desktop window");
                }
                gw.raise();
            }
            Verdict::Later(wait) => {
                let watch = self.clone();
                glib::timeout_add_local_once(wait, move || watch.check());
            }
            Verdict::Leave => {}
        }
    }
}

/// Sees every X event of the app; only a restack of the root's children matters.
unsafe extern "C" fn filter(xevent: *mut c_void, _: *mut c_void, data: *mut c_void) -> c_int {
    // SAFETY: GDK passes an `XEvent`; `data` is the `Rc<Watch>` leaked by `watch`; the property event's fields are
    // read only when the type says it is one.
    unsafe {
        let event = &*xevent.cast::<XPropertyEvent>();
        if event.kind == PROPERTY_NOTIFY {
            let watch = &*data.cast::<Rc<Watch>>();
            if watch.active.get() && event.window == watch.root && event.atom == watch.stacking {
                queue(watch);
            }
        }
    }
    0 // GDK_FILTER_CONTINUE
}

thread_local! {
    /// The one watch of the run: its filter is added once.
    static WATCH: RefCell<Option<Rc<Watch>>> = const { RefCell::new(None) };
}

fn queue(watch: &Rc<Watch>) {
    if !watch.queued.replace(true) {
        let watch = watch.clone();
        glib::idle_add_local_once(move || watch.check());
    }
}

/// Watch the stacking order and keep `window` over the desktop windows, until [`unwatch`]. X11 only.
pub fn watch(window: &gtk::Window) {
    if let Some(watch) = WATCH.with(|w| w.borrow().clone()) {
        watch.active.set(true);
        // SAFETY: the connection and root window the watch was made with; `unwatch` gave the events up
        unsafe { xroot::listen(watch.dpy, watch.root, xroot::RAISE) };
        queue(&watch);
        return;
    }
    let display = window.display();
    let Some(root) = WidgetExt::screen(window).and_then(|s| s.root_window()) else {
        return;
    };
    let dsp: *mut gdk::ffi::GdkDisplay = display.to_glib_none().0;
    // SAFETY: an X11 display (the caller's contract); the atom names are NUL terminated; the leaked `Watch` lives as
    // long as the filter, which is never removed.
    unsafe {
        let dpy = gdk_x11_display_get_xdisplay(dsp);
        let atom = |name: &std::ffi::CStr| XInternAtom(dpy, name.as_ptr(), 0);
        let watch = Rc::new(Watch {
            window: window.clone(),
            display,
            dpy,
            root: gdk_x11_window_get_xid(root.to_glib_none().0),
            stacking: atom(c"_NET_CLIENT_LIST_STACKING"),
            window_type: atom(c"_NET_WM_WINDOW_TYPE"),
            desktop: atom(c"_NET_WM_WINDOW_TYPE_DESKTOP"),
            active: Cell::new(true),
            queued: Cell::new(false),
            raiser: RefCell::default(),
            trace: std::env::var_os("XMAS_TRACE_RAISE").is_some(),
        });
        xroot::listen(dpy, watch.root, xroot::RAISE);
        WATCH.with(|w| *w.borrow_mut() = Some(watch.clone()));
        gdk_window_add_filter(ptr::null_mut(), filter, Box::into_raw(Box::new(watch)).cast());
    }
}

/// The window manager changed to one that does not need the raise.
pub fn unwatch() {
    if let Some(watch) = WATCH.with(|w| w.borrow().clone()) {
        watch.active.set(false);
        // SAFETY: the connection and root window the watch was made with
        unsafe { xroot::unlisten(watch.dpy, watch.root, xroot::RAISE) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_foreign_desktop_window_above_us_counts() {
        let desktop = |w| w == 1 || w == 7;
        assert!(!covered(&[1, 2, 3], 2, desktop), "the desktop is below");
        assert!(covered(&[2, 1, 3], 2, desktop));
        assert!(!covered(&[1, 2, 3, 4], 2, desktop), "normal windows above are fine");
        assert!(covered(&[1, 2, 3, 7], 2, desktop));
        assert!(!covered(&[1, 3], 2, desktop), "not listed yet");
    }

    use Verdict::{Later, Leave, Raise};

    #[test]
    fn every_covering_is_answered_once() {
        let mut r = Raiser::default();
        let t = Instant::now();
        for _ in 0..3 {
            assert_eq!(r.should_raise(&[2, 1], true, t), Raise, "the desktop was clicked");
            assert_eq!(r.should_raise(&[1, 2], false, t), Leave, "what the raise produced");
        }
    }

    #[test]
    fn a_refused_raise_is_not_repeated() {
        let mut r = Raiser::default();
        let t = Instant::now();
        assert_eq!(r.should_raise(&[2, 1], true, t), Raise);
        for s in [1, 30, 60] {
            assert_eq!(r.should_raise(&[2, 1], true, t + Duration::from_secs(s)), Leave);
        }
    }

    /// The raiser as `Watch::check` drives it: every `step` the other program covers the widget again if it was raised
    /// (and `covered` stays until a raise), and a `Later` is looked at when it is due. Returns the raises, whether the
    /// widget ends covered, and whether a retry is still asked for.
    fn drive(r: &mut Raiser, t: Instant, step: u64, fights: impl Fn(u64) -> bool, total: u64) -> (u32, bool, bool) {
        let (mut raises, mut covered, mut due) = (0, false, None);
        for ms in (0..total).step_by(10) {
            let now = t + Duration::from_millis(ms);
            let fought = ms % step == 0 && fights(ms) && !covered;
            covered |= fought;
            let timer = due.is_some_and(|d| now >= d);
            if timer {
                due = None;
            }
            if fought || (timer && covered) {
                match r.should_raise(&[2, 1], covered, now) {
                    Raise => {
                        raises += 1;
                        covered = false;
                        r.should_raise(&[1, 2], false, now);
                    }
                    Later(wait) => {
                        assert!(due.is_none(), "one retry at a time");
                        due = Some(now + wait);
                    }
                    Leave => {}
                }
            }
        }
        (raises, covered, due.is_some())
    }

    #[test]
    fn a_program_that_fights_back_is_given_up_on_for_good() {
        let mut r = Raiser::default();
        let t = Instant::now();
        let (raises, _, waiting) = drive(&mut r, t, 10, |_| true, 60_000);
        assert_eq!(raises, 2 * BURST as u32);
        assert!(!waiting, "no timer left");
        // left alone for a while, a covering is answered again
        let later = t + Duration::from_secs(60) + QUIET;
        assert_eq!(r.should_raise(&[2, 1], true, later), Raise);
    }

    /// A program that re-raises on its own clock sends events for ever, and is still given up on.
    #[test]
    fn a_program_that_raises_itself_on_a_timer_is_given_up_on() {
        let mut r = Raiser::default();
        let t = Instant::now();
        let (mut raises, mut covered_events) = (0, 0);
        for i in 0..600u64 {
            let now = t + Duration::from_millis(i * 100);
            covered_events += 1;
            if r.should_raise(&[2, 1], true, now) == Raise {
                raises += 1;
                r.should_raise(&[1, 2], false, now);
            }
        }
        assert_eq!(covered_events, 600);
        assert!(raises <= 2 * BURST, "{raises}");
    }

    /// One click more than the limit: it gets its raise when the window has passed, and nothing is left pending.
    #[test]
    fn a_covering_inside_the_limit_is_raised_after_the_window() {
        let mut r = Raiser::default();
        let t = Instant::now();
        let clicks = |ms| ms < 200 * (BURST as u64 + 1);
        let (raises, covered, waiting) = drive(&mut r, t, 200, clicks, 8_000);
        assert_eq!(raises, BURST as u32 + 1);
        assert!(!covered && !waiting);
    }
}
