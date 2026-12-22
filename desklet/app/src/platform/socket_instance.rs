//! Single instance over a lock file and a Unix socket (macOS; also tested on Linux): a second launch connects to the
//! first and leaves. The listener blocks in `accept`, so nothing polls.

use std::fs::File;
use std::io;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

use super::lock;

pub enum Claim {
    /// This is the only copy; keep the file open for as long as it runs.
    First(#[allow(dead_code)] File), // held, never read
    /// Another copy holds the lock, and has been told.
    Second,
}

/// Claim `dir/<name>.lock`. As the first copy, call `notify` (on the listener's thread) for every later launch.
pub fn claim(dir: &Path, name: &str, notify: impl Fn() + Send + 'static) -> io::Result<Claim> {
    let socket = dir.join(format!("{name}.sock"));
    let Some(file) = lock::try_lock(&dir.join(format!("{name}.lock")))? else {
        // connecting is the whole message; if the first copy is not listening yet there is nothing to ask of it
        let _ = UnixStream::connect(&socket);
        return Ok(Claim::Second);
    };
    // the lock is ours, so a socket left there is from a copy that is gone
    let _ = std::fs::remove_file(&socket);
    match UnixListener::bind(&socket) {
        Ok(listener) => {
            std::thread::Builder::new()
                .name("second-launch".into())
                .spawn(move || listener.incoming().flatten().for_each(|_| notify()))?;
        }
        Err(e) => eprintln!("xmas-tree: a second launch will not open the decorator: {e}"),
    }
    Ok(Claim::First(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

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
