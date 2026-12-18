//! Atlas tests against every char the engine can emit (collected from the golden fixtures).

use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

use base64::Engine as _;
use render::{Atlas, FontUsed};
use serde_json::Value;

fn golden_files() -> Vec<std::path::PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/tests/golden");
    let mut v: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".json.gz"))
        .collect();
    v.sort();
    assert!(!v.is_empty(), "no golden fixtures found");
    v
}

/// Sprite objects (anywhere in the JSON) carry `ch` as a one-char string.
fn sprite_chars(v: &Value, out: &mut BTreeSet<char>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                match (k.as_str(), x) {
                    ("ch", Value::String(s)) => out.extend(s.chars()),
                    _ => sprite_chars(x, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| sprite_chars(x, out)),
        _ => {}
    }
}

/// Every char in any fixture: grid `ch` arrays (base64 LE u16) of `static` / `frame` checkpoints + sprite chars.
fn engine_chars() -> BTreeSet<char> {
    let mut set = BTreeSet::new();
    for path in golden_files() {
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(&path).unwrap())
            .read_to_string(&mut text)
            .unwrap();
        let root: Value = serde_json::from_str(&text).unwrap();
        for cp in root["checkpoints"].as_array().unwrap() {
            let data = &cp["data"];
            if !data.is_object() {
                continue;
            }
            if let Some(b64) = data["ch"].as_str() {
                let bytes = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
                for u in bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)) {
                    set.insert(char::from_u32(u32::from(u)).expect("BMP, no surrogates"));
                }
            }
            sprite_chars(&data["sprites"], &mut set);
        }
    }
    set.remove(&'\0');
    set
}

/// Non-ASCII glyph literals in `xl/tree_xl.js` (a char no fixture happens to show must still be drawable).
const JS_ONLY_LITERALS: &str = "¦°·∞●✦";

#[test]
fn every_engine_glyph_has_coverage() {
    let mut chars = engine_chars();
    chars.extend(JS_ONLY_LITERALS.chars());
    chars.extend('!'..='~'); // all printable ASCII (the JS engine builds glyphs from literals scattered over the file)
    assert!(
        chars.len() > 90 && chars.contains(&' ') && chars.contains(&'●'),
        "collected {} chars",
        chars.len()
    );
    let mut atlas = Atlas::new(5.0, 25.0 / 3.0);
    for &ch in &chars {
        for bold in [false, true] {
            for phase in 0..3 {
                let m = atlas.get(ch, bold, 1.0, phase);
                if ch == ' ' {
                    assert!(m.a.iter().all(|&v| v == 0), "space draws nothing");
                    continue;
                }
                assert_ne!(
                    atlas.font_for(ch, bold),
                    FontUsed::Missing,
                    "{ch:?} bold={bold} has no font"
                );
                let m = atlas.get(ch, bold, 1.0, phase);
                assert_eq!(m.a.len(), (m.w * m.h) as usize);
                assert!(
                    m.a.iter().any(|&v| v > 0),
                    "{ch:?} bold={bold} phase={phase}: no coverage"
                );
            }
        }
    }
}

#[test]
fn fallback_glyphs_use_dejavu_only_when_missing() {
    let atlas = Atlas::new(5.0, 25.0 / 3.0);
    // Ground truth (fontconfig `fc-query` charset of the embedded TTFs): JetBrains Mono 2.304 has ● (U+25CF) and
    // ¦ (U+00A6) in both weights, but not ✦ (U+2726); DejaVu Sans Mono has all three.
    for bold in [false, true] {
        assert_eq!(atlas.font_for('A', bold), FontUsed::JetBrainsMono);
        assert_eq!(atlas.font_for('✦', bold), FontUsed::DejaVuSansMono, "bold={bold}");
        for ch in ['●', '¦', '°', '·', '∞'] {
            assert_eq!(atlas.font_for(ch, bold), FontUsed::JetBrainsMono, "{ch:?} bold={bold}");
        }
        // across everything the engine emits, ✦ is the only glyph that needs the fallback
        let fallbacks: BTreeSet<char> = engine_chars()
            .into_iter()
            .chain(JS_ONLY_LITERALS.chars())
            .filter(|&c| atlas.font_for(c, bold) == FontUsed::DejaVuSansMono)
            .collect();
        assert_eq!(fallbacks, BTreeSet::from(['✦']), "bold={bold}");
    }
}
