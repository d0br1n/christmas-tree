//! The panel's font: Gabarito in three static weights, embedded in the binary and given to Pango for this process only.
//!
//! How that is done differs per system ([`platform::add_fonts`]). Where it fails, the style sheet's `font-family` falls
//! back to the system's sans-serif font and the panel still works.

use std::cell::Cell;

use crate::platform;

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
    let ok = match platform::add_fonts(&FILES) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("xmas-tree: the panel's font: {e}");
            false
        }
    };
    DONE.set(Some(ok));
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use glib::translate::from_glib_none;
    use gtk::pango::{self, FontDescription, FontMap, prelude::*};

    // libpangocairo (already linked through gtk)
    unsafe extern "C" {
        fn pango_cairo_font_map_get_default() -> *mut pango::ffi::PangoFontMap;
    }

    /// Pango (as GTK uses it, but without GTK, so on every system) finds the family after `register`, also when it has
    /// listed the fonts before, and each weight of the style sheet gets a face of its own.
    #[test]
    fn pango_finds_every_weight() {
        // SAFETY: Pango's default font map of this thread, borrowed; the wrapper takes its own reference
        let map = || -> FontMap { unsafe { from_glib_none(pango_cairo_font_map_get_default()) } };
        assert!(!map().list_families().is_empty());
        assert!(register());
        let map = map();
        assert!(map.list_families().iter().any(|f| f.name() == "Gabarito"));
        let context = map.create_context();
        let faces: Vec<String> = [500, 700, 800]
            .iter()
            .map(|weight| {
                let want = FontDescription::from_string(&format!("Gabarito weight={weight} 19"));
                let font = map.load_font(&context, &want).expect("a font");
                let got = font.describe();
                eprintln!("weight {weight}: {got}");
                assert_eq!(got.family().as_deref(), Some("Gabarito"));
                got.to_string()
            })
            .collect();
        assert!(faces[0] != faces[1] && faces[1] != faces[2], "{faces:?}");
    }
}
