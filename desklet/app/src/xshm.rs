//! Per-frame upload of the picture straight to the desklet's X window through the MIT-SHM extension.
//!
//! GTK's own path (queue a redraw, then paint the picture with Cairo in the draw handler) costs every frame: GTK's
//! frame clock and layout pass, the CSS background fill, an offscreen pixmap the size of the redrawn area, Cairo's
//! upload of the picture into it and a copy to the window. Here the renderer draws straight into a shared-memory
//! image ([`render::Renderer::lend_output`]) and a frame is one `XShmPutImage` per damage rectangle and one `XSync`:
//! Xorg copies them into the window's pixmap and the compositor gets the damage as usual. GTK still paints the window on exposes
//! (the draw handler stays).
//!
//! Only used on X11 with MIT-SHM on a local display, for a depth-24 window at scale factor 1; otherwise [`Shm::new`]
//! returns `None` and the widget uses GTK's path.

use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::ptr;

use glib::translate::ToGlibPtr;
use gtk::prelude::*;
use render::Rect;

#[repr(C)]
struct XShmSegmentInfo {
    shmseg: c_ulong,
    shmid: c_int,
    shmaddr: *mut c_char,
    read_only: c_int,
}

/// The head of Xlib's `XImage` (only these fields are read; the struct is never built or moved by Rust).
#[repr(C)]
struct XImage {
    width: c_int,
    height: c_int,
    xoffset: c_int,
    format: c_int,
    data: *mut c_char,
    byte_order: c_int,
    bitmap_unit: c_int,
    bitmap_bit_order: c_int,
    bitmap_pad: c_int,
    depth: c_int,
    bytes_per_line: c_int,
    bits_per_pixel: c_int,
}

const ZPIXMAP: c_int = 2;
const IPC_PRIVATE: c_int = 0;
const IPC_CREAT: c_int = 0o1000;
const IPC_RMID: c_int = 0;
/// `LSBFirst`: the byte order of the image data (x86 is little-endian, as the renderer's `u32` pixels).
const LSB_FIRST: c_int = 0;

#[link(name = "X11")]
unsafe extern "C" {
    fn XCreateGC(dpy: *mut c_void, d: c_ulong, mask: c_ulong, values: *mut c_void) -> *mut c_void;
    fn XFreeGC(dpy: *mut c_void, gc: *mut c_void) -> c_int;
    fn XSync(dpy: *mut c_void, discard: c_int) -> c_int;
    fn XFree(data: *mut c_void) -> c_int;
}

#[link(name = "Xext")]
unsafe extern "C" {
    fn XShmQueryExtension(dpy: *mut c_void) -> c_int;
    fn XShmCreateImage(
        dpy: *mut c_void,
        visual: *mut c_void,
        depth: c_uint,
        format: c_int,
        data: *mut c_char,
        shminfo: *mut XShmSegmentInfo,
        width: c_uint,
        height: c_uint,
    ) -> *mut XImage;
    fn XShmAttach(dpy: *mut c_void, shminfo: *mut XShmSegmentInfo) -> c_int;
    fn XShmDetach(dpy: *mut c_void, shminfo: *mut XShmSegmentInfo) -> c_int;
    #[allow(clippy::too_many_arguments)]
    fn XShmPutImage(
        dpy: *mut c_void,
        d: c_ulong,
        gc: *mut c_void,
        image: *mut XImage,
        src_x: c_int,
        src_y: c_int,
        dst_x: c_int,
        dst_y: c_int,
        width: c_uint,
        height: c_uint,
        send_event: c_int,
    ) -> c_int;
}

// libgdk-3 (already linked through gtk) and libc
unsafe extern "C" {
    fn gdk_x11_window_get_xid(window: *mut gtk::gdk::ffi::GdkWindow) -> c_ulong;
    fn gdk_x11_display_get_xdisplay(display: *mut gtk::gdk::ffi::GdkDisplay) -> *mut c_void;
    fn gdk_x11_visual_get_xvisual(visual: *mut gtk::gdk::ffi::GdkVisual) -> *mut c_void;
    fn gdk_x11_display_error_trap_push(display: *mut gtk::gdk::ffi::GdkDisplay);
    fn gdk_x11_display_error_trap_pop(display: *mut gtk::gdk::ffi::GdkDisplay) -> c_int;
    fn shmget(key: c_int, size: usize, flags: c_int) -> c_int;
    fn shmat(id: c_int, addr: *const c_void, flags: c_int) -> *mut c_void;
    fn shmdt(addr: *const c_void) -> c_int;
    fn shmctl(id: c_int, cmd: c_int, buf: *mut c_void) -> c_int;
}

/// A shared-memory image as big as the window, attached to the X server.
pub struct Shm {
    /// Keeps the GDK display, and with it the Xlib connection `dpy`, alive as long as the image; also used for
    /// GDK's X error traps.
    display: gtk::gdk::Display,
    dpy: *mut c_void,
    xid: c_ulong,
    gc: *mut c_void,
    image: *mut XImage,
    info: Box<XShmSegmentInfo>,
    w: usize,
    h: usize,
}

impl Shm {
    /// Set up for the realized `window` (`w × h` px), or `None` when the display cannot take shared-memory images
    /// of the renderer's layout: not X11, a scale factor, no MIT-SHM, not a 24-bit `xRGB` little-endian visual, or
    /// an X server that cannot attach the segment. That last one covers remote displays: there is no explicit check,
    /// the server on another host cannot attach our `0600` SysV segment and `XShmAttach` fails (trapped).
    pub fn new(window: &gtk::gdk::Window, w: usize, h: usize) -> Option<Shm> {
        let display = window.display();
        // the image is in device pixels: with a scale factor GTK's path (which scales) has to stay
        if !display.type_().name().contains("X11") || window.scale_factor() != 1 {
            return None;
        }
        let visual = window.visual();
        if visual.depth() != 24 || visual.red_pixel_details().0 != 0xff_0000 || visual.blue_pixel_details().0 != 0xff {
            return None;
        }
        let dsp: *mut gtk::gdk::ffi::GdkDisplay = display.to_glib_none().0;
        let win: *mut gtk::gdk::ffi::GdkWindow = window.to_glib_none().0;
        let vis: *mut gtk::gdk::ffi::GdkVisual = visual.to_glib_none().0;
        // SAFETY: plain Xlib / SysV calls on the live display connection of a realized X11 window, all on the GTK
        // thread. Every pointer passed is either from GDK (valid while `display` / `window` live) or allocated here
        // and checked; errors from the server are trapped (GDK would abort on them).
        unsafe {
            let dpy = gdk_x11_display_get_xdisplay(dsp);
            if dpy.is_null() || XShmQueryExtension(dpy) == 0 {
                return None;
            }
            let mut info = Box::new(XShmSegmentInfo {
                shmseg: 0,
                shmid: -1,
                shmaddr: ptr::null_mut(),
                read_only: 0,
            });
            let image = XShmCreateImage(
                dpy,
                gdk_x11_visual_get_xvisual(vis),
                24,
                ZPIXMAP,
                ptr::null_mut(),
                &mut *info,
                w as c_uint,
                h as c_uint,
            );
            if image.is_null() {
                return None;
            }
            let im = &mut *image;
            if im.bits_per_pixel != 32 || im.bytes_per_line != (w * 4) as c_int || im.byte_order != LSB_FIRST {
                XFree(image.cast());
                return None;
            }
            info.shmid = shmget(IPC_PRIVATE, w * h * 4, IPC_CREAT | 0o600);
            if info.shmid < 0 {
                XFree(image.cast());
                return None;
            }
            let addr = shmat(info.shmid, ptr::null(), 0);
            if addr as isize == -1 {
                shmctl(info.shmid, IPC_RMID, ptr::null_mut());
                XFree(image.cast());
                return None;
            }
            info.shmaddr = addr.cast();
            im.data = addr.cast();
            gdk_x11_display_error_trap_push(dsp);
            let attached = XShmAttach(dpy, &mut *info) != 0;
            XSync(dpy, 0);
            let failed = gdk_x11_display_error_trap_pop(dsp) != 0;
            // the segment goes away with the last detach, even if the process is killed
            shmctl(info.shmid, IPC_RMID, ptr::null_mut());
            if !attached || failed {
                shmdt(addr);
                XFree(image.cast());
                return None;
            }
            let xid = gdk_x11_window_get_xid(win);
            let gc = XCreateGC(dpy, xid, 0, ptr::null_mut());
            Some(Shm {
                display,
                dpy,
                xid,
                gc,
                image,
                info,
                w,
                h,
            })
        }
    }

    /// The image's pixels (`w × h` `u32`s, `0x__RRGGBB`), mapped while `self` lives.
    pub fn pixels(&self) -> std::ptr::NonNull<u32> {
        std::ptr::NonNull::new(self.info.shmaddr.cast::<u32>()).expect("attached segment")
    }

    /// Show `rects` of the image in the window: one `XShmPutImage` each, then one `XSync`, so this returns when the
    /// X server has read them and the image may be drawn into again. `false` when the server reported an error (the
    /// caller should stop using the image).
    pub fn put(&mut self, rects: &[Rect]) -> bool {
        let dsp: *mut gtk::gdk::ffi::GdkDisplay = self.display.to_glib_none().0;
        // SAFETY: Xlib calls on the live connection with the GC and image made in `new`, clipped to the image;
        // errors are trapped (GDK would abort on them), and the sync makes them arrive before the pop.
        unsafe {
            gdk_x11_display_error_trap_push(dsp);
            for r in rects {
                let (x0, y0) = (r.x.max(0), r.y.max(0));
                let (x1, y1) = ((r.x + r.w).min(self.w as i32), (r.y + r.h).min(self.h as i32));
                if x0 >= x1 || y0 >= y1 {
                    continue;
                }
                XShmPutImage(
                    self.dpy,
                    self.xid,
                    self.gc,
                    self.image,
                    x0,
                    y0,
                    x0,
                    y0,
                    (x1 - x0) as c_uint,
                    (y1 - y0) as c_uint,
                    0,
                );
            }
            XSync(self.dpy, 0);
            gdk_x11_display_error_trap_pop(dsp) == 0
        }
    }
}

impl Drop for Shm {
    fn drop(&mut self) {
        // SAFETY: undo `new` in reverse order on the same live connection; the image struct is freed without its
        // data (the shared segment), which is detached here.
        unsafe {
            XFreeGC(self.dpy, self.gc);
            XShmDetach(self.dpy, &mut *self.info);
            XSync(self.dpy, 0);
            shmdt(self.info.shmaddr.cast());
            (*self.image).data = ptr::null_mut();
            XFree(self.image.cast());
        }
    }
}
