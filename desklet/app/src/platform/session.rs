//! Which GDK backend the widget uses in a Wayland session.
//!
//! A plain Wayland window cannot be kept below the others, so the widget needs either wlr-layer-shell (with
//! libgtk-layer-shell installed) or XWayland. The backend has to be picked before GTK opens a display, so the
//! compositor is asked directly: a few bytes of the Wayland wire protocol list its globals.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// The global a compositor with wlr-layer-shell advertises.
pub const LAYER_SHELL: &str = "zwlr_layer_shell_v1";

/// The value `GDK_BACKEND` gets, `None` to leave the environment as it is.
///
/// `user` is the `GDK_BACKEND` the session already has. One single backend there is the user's choice and is kept;
/// a list (some sessions export `wayland,x11` globally) only states a preference, which is overridden. A list is also
/// what is returned, so GTK falls back to the other backend when the first cannot be opened.
pub fn choose_backend(
    wayland: bool,
    x11: bool,
    user: Option<&str>,
    layer_shell: impl FnOnce() -> bool,
) -> Option<&'static str> {
    let pinned = user.is_some_and(|v| !v.is_empty() && v != "*" && !v.contains(','));
    if !wayland || pinned {
        None
    } else if layer_shell() {
        Some("wayland,x11")
    } else if x11 {
        Some("x11,wayland")
    } else {
        None
    }
}

/// The compositor's socket, from the values of `WAYLAND_DISPLAY` and `XDG_RUNTIME_DIR`.
pub fn socket_path(display: PathBuf, runtime_dir: Option<PathBuf>) -> Option<PathBuf> {
    if display.is_absolute() {
        Some(display)
    } else {
        Some(runtime_dir?.join(display))
    }
}

/// Whether the compositor at `socket` advertises the global `interface`. Any trouble counts as no.
pub fn compositor_has(socket: PathBuf, interface: &str) -> bool {
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return false;
    };
    let limit = Some(Duration::from_secs(2));
    if stream.set_read_timeout(limit).is_err() || stream.set_write_timeout(limit).is_err() {
        return false;
    }
    has_global(&mut stream, interface).unwrap_or(false)
}

const DISPLAY_ID: u32 = 1;
const REGISTRY_ID: u32 = 2;
const CALLBACK_ID: u32 = 3;

/// `wl_display.get_registry` and `wl_display.sync`, then read events until the sync is done.
fn has_global(stream: &mut (impl Read + Write), interface: &str) -> io::Result<bool> {
    // a request is: object id, (size << 16 | opcode), arguments
    let mut request = Vec::new();
    for word in [DISPLAY_ID, 12 << 16 | 1, REGISTRY_ID, DISPLAY_ID, 12 << 16, CALLBACK_ID] {
        request.extend_from_slice(&word.to_ne_bytes());
    }
    stream.write_all(&request)?;
    loop {
        let mut head = [0u8; 8];
        stream.read_exact(&mut head)?;
        let object = word(&head, 0);
        let (size, opcode) = (word(&head, 4) >> 16, word(&head, 4) & 0xffff);
        let mut body = vec![0u8; (size as usize).saturating_sub(8)];
        stream.read_exact(&mut body)?;
        match (object, opcode) {
            // wl_registry.global: name, interface (length with NUL, bytes), version
            (REGISTRY_ID, 0) if body.len() >= 8 => {
                let len = word(&body, 4) as usize;
                if len > 0 && body.get(8..8 + len - 1) == Some(interface.as_bytes()) {
                    return Ok(true);
                }
            }
            // wl_callback.done: every global has been listed; wl_display.error
            (CALLBACK_ID, 0) | (DISPLAY_ID, 0) => return Ok(false),
            _ => {}
        }
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x11_sessions_are_left_alone_without_asking_anything() {
        for user in [None, Some("x11"), Some("wayland,x11")] {
            let asked = || panic!("no Wayland session: nothing is probed or loaded");
            assert_eq!(choose_backend(false, true, user, asked), None);
        }
    }

    #[test]
    fn layer_shell_then_xwayland_then_a_plain_window() {
        assert_eq!(choose_backend(true, true, None, || true), Some("wayland,x11"));
        assert_eq!(choose_backend(true, false, None, || true), Some("wayland,x11"));
        assert_eq!(choose_backend(true, true, None, || false), Some("x11,wayland"));
        assert_eq!(choose_backend(true, false, None, || false), None);
    }

    #[test]
    fn a_single_backend_set_by_the_user_is_kept_a_list_is_not() {
        for one in ["x11", "wayland", "broadway"] {
            assert_eq!(choose_backend(true, true, Some(one), || false), None, "{one}");
        }
        for list in ["wayland,x11", "*", ""] {
            assert_eq!(
                choose_backend(true, true, Some(list), || false),
                Some("x11,wayland"),
                "{list:?}"
            );
        }
    }

    #[test]
    fn the_socket_is_in_the_runtime_dir_unless_absolute() {
        let run = Some(PathBuf::from("/run/u"));
        assert_eq!(
            socket_path("wayland-1".into(), run.clone()),
            Some("/run/u/wayland-1".into())
        );
        assert_eq!(socket_path("/tmp/w".into(), run), Some("/tmp/w".into()));
        assert_eq!(socket_path("wayland-1".into(), None), None);
    }

    /// A compositor that answers with `globals`, then `wl_callback.done`.
    struct Fake {
        reply: io::Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.reply.read(buf)
        }
    }

    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.sent.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn fake(globals: &[&str]) -> Fake {
        let mut reply = Vec::new();
        let mut event = |object: u32, body: &[u8]| {
            reply.extend_from_slice(&object.to_ne_bytes());
            reply.extend_from_slice(&((body.len() as u32 + 8) << 16).to_ne_bytes());
            reply.extend_from_slice(body);
        };
        for (i, name) in globals.iter().enumerate() {
            let mut body = Vec::new();
            body.extend_from_slice(&(i as u32 + 1).to_ne_bytes());
            body.extend_from_slice(&(name.len() as u32 + 1).to_ne_bytes());
            body.extend_from_slice(name.as_bytes());
            body.resize(8 + (name.len() + 1).div_ceil(4) * 4, 0);
            body.extend_from_slice(&1u32.to_ne_bytes());
            event(REGISTRY_ID, &body);
        }
        event(CALLBACK_ID, &0u32.to_ne_bytes());
        Fake {
            reply: io::Cursor::new(reply),
            sent: Vec::new(),
        }
    }

    #[test]
    fn the_registry_is_searched_for_the_global() {
        let mut with = fake(&["wl_compositor", LAYER_SHELL, "wl_seat"]);
        assert!(has_global(&mut with, LAYER_SHELL).unwrap());
        assert_eq!(with.sent.len(), 24);
        let mut without = fake(&["wl_compositor", "zwlr_layer_shell_v10", "xdg_wm_base"]);
        assert!(!has_global(&mut without, LAYER_SHELL).unwrap());
    }

    #[test]
    fn a_compositor_that_hangs_up_counts_as_no() {
        let mut cut = fake(&[]);
        cut.reply = io::Cursor::new(vec![0; 5]);
        assert!(has_global(&mut cut, LAYER_SHELL).is_err());
    }
}
