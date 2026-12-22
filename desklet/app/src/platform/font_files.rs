//! Fonts as files, for the systems whose font lists only take those (Windows and macOS).

use std::io;
use std::path::{Path, PathBuf};

/// Write `fonts` (file name, contents) to `dir`, unless they are there already. Their paths.
pub fn write(dir: &Path, fonts: &[(&str, &[u8])]) -> io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    fonts
        .iter()
        .map(|(name, bytes)| {
            let path = dir.join(name);
            if std::fs::read(&path).ok().as_deref() != Some(*bytes) {
                // written aside and renamed, so another copy starting now never reads half a font
                let part = dir.join(format!("{name}.{}.part", std::process::id()));
                std::fs::write(&part, bytes)?;
                std::fs::rename(&part, &path)?;
            }
            Ok(path)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_written_once_and_repaired() {
        let dir = std::env::temp_dir().join(format!("xmas-tree-font-test-{}", std::process::id()));
        let fonts: [(&str, &[u8]); 2] = [("a.ttf", b"one font"), ("b.ttf", b"another")];
        let paths = write(&dir, &fonts).expect("written");
        std::fs::write(&paths[1], b"half").expect("damage one");
        assert_eq!(write(&dir, &fonts).expect("again"), paths);
        for (path, (_, bytes)) in paths.iter().zip(fonts) {
            assert_eq!(std::fs::read(path).expect("read"), bytes);
        }
        assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 2, "no parts left");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
