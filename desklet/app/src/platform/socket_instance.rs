//! Single instance over a lock file and a Unix socket (macOS, and Linux without a session bus): a second launch connects
//! to the first and leaves. The listener blocks in `accept`, so nothing polls.

use std::fs::File;
use std::io;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::Duration;

use super::lock;

pub enum Claim {
    /// This is the only copy; keep the file open for as long as it runs.
    First(#[allow(dead_code)] File), // held, never read
    /// Another copy holds the lock, and has been told.
    Second,
}

/// Tell the copy that holds the lock of a second launch. Connecting is the whole message; if that copy is not listening
/// there is nothing to ask of it.
pub fn tell(dir: &Path, name: &str) {
    let _ = UnixStream::connect(dir.join(format!("{name}.sock")));
}

/// `notify` for every connection. A failure (out of file descriptors, say) is said once and waited out, so that one
/// that stays does not spin the thread.
fn serve<T>(incoming: impl Iterator<Item = io::Result<T>>, notify: impl Fn(), pause: impl Fn()) {
    let mut said = false;
    for connection in incoming {
        match connection {
            Ok(_) => notify(),
            Err(e) => {
                if !std::mem::replace(&mut said, true) {
                    eprintln!("xmas-tree: a second launch may not open the decorator: {e}");
                }
                pause();
            }
        }
    }
}

/// Claim `dir/<name>.lock`. As the first copy, call `notify` (on the listener's thread) for every later launch.
pub fn claim(dir: &Path, name: &str, notify: impl Fn() + Send + 'static) -> io::Result<Claim> {
    let socket = dir.join(format!("{name}.sock"));
    let Some(file) = lock::try_lock(&dir.join(format!("{name}.lock")))? else {
        tell(dir, name);
        return Ok(Claim::Second);
    };
    // the lock is ours, so a socket left there is from a copy that is gone
    let _ = std::fs::remove_file(&socket);
    match UnixListener::bind(&socket) {
        Ok(listener) => {
            std::thread::Builder::new()
                .name("second-launch".into())
                .spawn(move || {
                    serve(listener.incoming(), notify, || {
                        std::thread::sleep(Duration::from_secs(1))
                    })
                })?;
        }
        Err(e) => eprintln!("xmas-tree: a second launch will not open the decorator: {e}"),
    }
    Ok(Claim::First(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_failing_accept_is_waited_out_and_is_no_launch() {
        let (launches, pauses) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
        let incoming = [
            Ok(()),
            Err(io::Error::other("full")),
            Err(io::Error::other("full")),
            Ok(()),
        ];
        serve(
            incoming.into_iter(),
            || launches.set(launches.get() + 1),
            || pauses.set(pauses.get() + 1),
        );
        assert_eq!((launches.get(), pauses.get()), (2, 2));
    }

    #[test]
    fn the_second_claim_reaches_the_first() {
        let dir = std::env::temp_dir().join(format!("xt-sock-{}", std::process::id()));
        let (tx, rx) = mpsc::channel();
        let first = claim(&dir, "i", move || {
            let _ = tx.send(());
        })
        .unwrap();
        assert!(matches!(first, Claim::First(_)));
        assert!(matches!(claim(&dir, "i", || {}).unwrap(), Claim::Second));
        rx.recv_timeout(Duration::from_secs(5))
            .expect("the first copy was told");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
