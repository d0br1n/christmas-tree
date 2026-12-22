//! The single-instance lock of the systems without a session bus: an exclusive lock on a file next to the save file.
//! The system drops it when the process ends, however it ends.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

use super::APP_ID;

/// `instance`, or `instance.dev_<name>` under `XMAS_INSTANCE` (short: a Unix socket path has about 100 bytes).
pub fn instance_name(id: &str) -> String {
    format!("instance{}", id.strip_prefix(APP_ID).unwrap_or(id))
}

/// Take the lock at `path`: `Some` while the returned file is open, `None` when another holder has it.
pub fn try_lock(path: &Path) -> io::Result<Option<File>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = OpenOptions::new().create(true).write(true).truncate(false).open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_holder_at_a_time() {
        let dir = std::env::temp_dir().join(format!("xmas-tree-lock-test-{}", std::process::id()));
        let path = dir.join("instance.lock");
        let first = try_lock(&path).unwrap();
        assert!(first.is_some());
        assert!(try_lock(&path).unwrap().is_none(), "held");
        drop(first);
        assert!(try_lock(&path).unwrap().is_some(), "free again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dev_instances_have_their_own_lock() {
        assert_eq!(instance_name(APP_ID), "instance");
        assert_eq!(instance_name(&format!("{APP_ID}.dev_a")), "instance.dev_a");
    }
}
