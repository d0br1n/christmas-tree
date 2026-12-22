//! The panel's font: Gabarito in three static weights, embedded in the binary and registered for this process only.
//!
//! [`register`] is the whole interface. When it fails, or on a system it does not support yet, the style sheet's
//! `font-family` falls back to the system's sans-serif font and the panel still works.
//!
//! What each system needs ([`add_files`]):
//! - **Linux and the other Unixes:** fontconfig (`FcConfigAppFontAddFile`), then telling Pango its font list changed.
//! - **Windows:** Pango 1.52 or newer has `pango_win32_font_map_add_font_file` (libpangowin32); older ones need
//!   `AddFontResourceExW(path, FR_PRIVATE, 0)` (gdi32) before Pango first lists the fonts.
//! - **macOS:** `CTFontManagerRegisterFontsForURL(url, kCTFontManagerScopeProcess, NULL)` (CoreText).
//! - **Any system with Pango 1.56 or newer:** `pango_font_map_add_font_file` does it all.

use std::cell::Cell;
use std::path::{Path, PathBuf};

/// The family name the style sheet asks for first.
#[cfg(test)]
pub const FAMILY: &str = "Gabarito";

const FILES: [(&str, &[u8]); 3] = [
    ("Gabarito-Medium.ttf", include_bytes!("../../fonts/Gabarito-Medium.ttf")),
    ("Gabarito-Bold.ttf", include_bytes!("../../fonts/Gabarito-Bold.ttf")),
    (
        "Gabarito-ExtraBold.ttf",
        include_bytes!("../../fonts/Gabarito-ExtraBold.ttf"),
    ),
];

thread_local!(static DONE: Cell<Option<bool>> = const { Cell::new(None) });

/// Make the font available to GTK in this process. Call it on the GTK thread before the panel is built; it does its
/// work once. False when the panel will show the system's font instead.
pub fn register() -> bool {
    if let Some(ok) = DONE.get() {
        return ok;
    }
    let ok = match write_files(&glib::user_cache_dir().join("xmas-tree").join("fonts")) {
        Ok(paths) => add_files(&paths),
        Err(e) => {
            eprintln!("xmas-tree: panel font: {e}");
            false
        }
    };
    DONE.set(Some(ok));
    ok
}

/// Every system's font API wants files, so the fonts are written to the cache directory (once).
fn write_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    FILES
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

#[cfg(all(unix, not(target_os = "macos")))]
fn add_files(paths: &[PathBuf]) -> bool {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::os::unix::ffi::OsStrExt;

    #[link(name = "fontconfig")]
    unsafe extern "C" {
        fn FcConfigAppFontAddFile(config: *mut c_void, file: *const c_char) -> c_int;
    }
    #[link(name = "pangocairo-1.0")]
    unsafe extern "C" {
        fn pango_cairo_font_map_get_default() -> *mut c_void;
    }
    #[link(name = "pangoft2-1.0")]
    unsafe extern "C" {
        fn pango_fc_font_map_config_changed(map: *mut c_void);
    }

    let added = paths.iter().all(|p| {
        CString::new(p.as_os_str().as_bytes()).is_ok_and(|c| {
            // SAFETY: a null config is the current one, and `c` is a C string that lives through the call
            unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), c.as_ptr()) != 0 }
        })
    });
    // SAFETY: on these systems Pango's default Cairo font map is the fontconfig one (GTK is initialised, on this
    // thread); it is borrowed, and only told to list its fonts again
    unsafe {
        let map = pango_cairo_font_map_get_default();
        if !map.is_null() {
            pango_fc_font_map_config_changed(map);
        }
    }
    added
}

/// Not done yet on Windows and macOS (see the module's notes): the panel uses the system's font there.
#[cfg(not(all(unix, not(target_os = "macos"))))]
fn add_files(_paths: &[PathBuf]) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gtk_test::on_gtk_thread;
    use gtk::prelude::*;

    #[test]
    fn files_are_written_once_and_repaired() {
        let dir = std::env::temp_dir().join(format!("xmas-tree-font-test-{}", std::process::id()));
        let paths = write_files(&dir).expect("written");
        assert_eq!(paths.len(), 3);
        std::fs::write(&paths[1], b"half a font").expect("damage one");
        write_files(&dir).expect("again");
        for (path, (_, bytes)) in paths.iter().zip(FILES) {
            assert_eq!(std::fs::read(path).expect("read"), bytes);
        }
        assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 3, "no parts left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn pango_finds_the_family() {
        on_gtk_thread(|| {
            // Pango has already listed the fonts when the desklet has shown a menu
            let ctx = gtk::Label::new(Some("x")).pango_context();
            assert!(!ctx.list_families().is_empty());
            assert!(register());
            let ctx = gtk::Label::new(None).pango_context();
            assert!(ctx.list_families().iter().any(|f| f.name() == FAMILY));
        });
    }
}
