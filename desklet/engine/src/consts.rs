//! Engine constants (`tree_xl.js:28-142`).
//!
//! Plain numbers are `const`. Values the JS computes with `Math.cos` / `Math.sin` / `norm3` (`CA`, `SA`, `LKEY`,
//! `LRIM`, `VIEW`) are `LazyLock` statics so they use the same fdlibm-lineage functions as V8: dereference them
//! (`*CA`). Palettes and name tables keep the JS insertion order (they are slices, not maps).

use std::f64::consts::PI;
use std::sync::LazyLock;

use crate::color::hex_const;
use crate::jsmath::{cos, norm3, sin};

pub const COLS: usize = 160;
pub const ROWS: usize = 100;
pub const N: usize = COLS * ROWS;
/// Cell height / width (JetBrains Mono: 0.6em advance, 1.0em line).
pub const ASP: f64 = 5.0 / 3.0;
pub const CX: f64 = 80.0;
/// Camera tilt, 8 degrees (`8 * Math.PI / 180`).
pub const TILT: f64 = 8.0 * PI / 180.0;
pub static CA: LazyLock<f64> = LazyLock::new(|| cos(TILT));
pub static SA: LazyLock<f64> = LazyLock::new(|| sin(TILT));
/// Ground plane (world Y).
pub const YG: f64 = 92.0;
pub const APEX: f64 = 12.5;
pub const TAU: f64 = 2.0 * PI;
/// Loop length in seconds (`opts.period` default); the snow generation reads it.
pub const PERIOD: f64 = 12.0;
/// Frames per second (`opts.fps` default).
pub const FPS: f64 = 20.0;
/// Frames in one loop (`NFRAMES = Math.round(FPS * PERIOD)`).
pub const NFRAMES: i64 = 240;

/// Warm key light, upper left front.
pub static LKEY: LazyLock<[f64; 3]> = LazyLock::new(|| norm3([-0.58, -0.52, 0.63]));
/// Cool moon rim, upper right back.
pub static LRIM: LazyLock<[f64; 3]> = LazyLock::new(|| norm3([0.80, -0.35, -0.48]));
pub const KEY: [f64; 3] = [1.00, 0.80, 0.56];
pub const RIM: [f64; 3] = [0.55, 0.75, 1.00];
pub static VIEW: LazyLock<[f64; 3]> = LazyLock::new(|| [0.0, -*SA, *CA]);

pub type Palette<const K: usize> = [(f64, [f64; 3]); K];

const fn stop(pos: f64, h: &str) -> (f64, [f64; 3]) {
    (pos, hex_const(h))
}

pub const FOL_PAL: Palette<7> = [
    stop(0.0, "#020c09"),
    stop(0.15, "#06281a"),
    stop(0.32, "#0d4a29"),
    stop(0.5, "#1b7a3a"),
    stop(0.68, "#3aa548"),
    stop(0.84, "#8acb5c"),
    stop(1.0, "#eef5aa"),
];
pub const SNOW_PAL: Palette<5> = [
    stop(0.0, "#0b1430"),
    stop(0.3, "#1e3266"),
    stop(0.55, "#5a73b2"),
    stop(0.75, "#b8c6e8"),
    stop(1.0, "#fff3e0"),
];

/// Ornament colour names in JS insertion order.
pub const ORN_COLORS: [(&str, [f64; 3]); 12] = [
    ("red", hex_const("#d7182a")),
    ("gold", hex_const("#e7b53c")),
    ("blue", hex_const("#2a62e0")),
    ("silver", hex_const("#b9c3d6")),
    ("purple", hex_const("#8a3cc9")),
    ("teal", hex_const("#18a8a0")),
    ("copper", hex_const("#c9652c")),
    ("pink", hex_const("#e0508f")),
    ("white", hex_const("#e9eef5")),
    ("brown", hex_const("#9a5a2a")),
    ("green", hex_const("#1f9a4a")),
    ("ice", hex_const("#bfe4ff")),
];

/// Look up an ornament colour by name.
pub fn orn_color(name: &str) -> Option<[f64; 3]> {
    ORN_COLORS.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
}

/// A glyph template for a non-spherical ornament. `roles` maps every glyph of `rows` to a colour role:
/// `a` main, `b` secondary, `w` white, digits are candy stripes.
#[derive(Debug, Clone, Copy)]
pub struct Template {
    pub name: &'static str,
    pub rows: &'static [&'static str],
    pub roles: &'static [&'static str],
    /// JS `kind`: `star`, `ginger` or `cane` get special handling.
    pub kind: Option<&'static str>,
    /// JS `cyl`.
    pub cyl: bool,
    /// JS `noFill`.
    pub no_fill: bool,
    /// Default main colour name.
    pub a: &'static str,
    /// Default secondary colour name.
    pub b: &'static str,
}

/// Ornament glyph templates in JS insertion order.
pub const TEMPLATES: [Template; 8] = [
    Template {
        name: "bell",
        rows: &[" (∞) ", " /\"\\ ", "(   )", "/___\\", "  o  "],
        roles: &[" bbb ", " aaa ", "aaaaa", "aaaaa", "  a  "],
        kind: None,
        cyl: true,
        no_fill: false,
        a: "gold",
        b: "red",
    },
    Template {
        name: "star",
        rows: &["    ^    ", "___/#\\___", "\\#######/", " /##^##\\ ", "/_/   \\_\\"],
        roles: &["    a    ", "aaaafaaaa", "afffffffa", " affaffa ", "aaa   aaa"],
        kind: Some("star"),
        cyl: false,
        no_fill: false,
        a: "gold",
        b: "gold",
    },
    Template {
        name: "flake",
        rows: &["\\ | /", " \\|/ ", "--*--", " /|\\ ", "/ | \\"],
        roles: &["aaaaa", "aaaaa", "aawaa", "aaaaa", "aaaaa"],
        kind: None,
        cyl: false,
        no_fill: true,
        a: "ice",
        b: "white",
    },
    Template {
        name: "ginger",
        rows: &[
            "   ,-.   ",
            "  (o#o)  ",
            " ~)\\_/(~ ",
            "(~##o##~)",
            "  )#o#(  ",
            " (~/ \\~) ",
        ],
        roles: &[
            "   aaa   ",
            "  awfwa  ",
            " wawwwaw ",
            "awffrffwa",
            "  afgfa  ",
            " awa awa ",
        ],
        kind: Some("ginger"),
        cyl: false,
        no_fill: false,
        a: "brown",
        b: "white",
    },
    Template {
        name: "cane",
        rows: &[" .--. ", "//  \\\\", "//  ''", "//    ", "//    ", "''    "],
        roles: &[" 2121 ", "11  22", "22  11", "11    ", "22    ", "11    "],
        kind: Some("cane"),
        cyl: false,
        no_fill: false,
        a: "red",
        b: "white",
    },
    Template {
        name: "heart",
        rows: &["(\\/)", " \\/ "],
        roles: &["aaaa", " aa "],
        kind: None,
        cyl: false,
        no_fill: false,
        a: "red",
        b: "red",
    },
    Template {
        name: "drum",
        rows: &[" _=_ ", "|XXX|", "|___|"],
        roles: &[" bbb ", "abbba", "aaaaa"],
        kind: None,
        cyl: false,
        no_fill: false,
        a: "red",
        b: "gold",
    },
    Template {
        name: "pine",
        rows: &[" ,^, ", "(###)", " `\"` "],
        roles: &[" aaa ", "aaaaa", " aaa "],
        kind: None,
        cyl: false,
        no_fill: false,
        a: "copper",
        b: "brown",
    },
];

/// Look up a template by ornament type name.
pub fn template(name: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|t| t.name == name)
}

/// `['bauble'].concat(Object.keys(TEMPLATES))`.
pub const ORNAMENT_TYPES: [&str; 9] = [
    "bauble", "bell", "star", "flake", "ginger", "cane", "heart", "drum", "pine",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ornament_types_follow_templates() {
        assert_eq!(ORNAMENT_TYPES[0], "bauble");
        for (i, t) in TEMPLATES.iter().enumerate() {
            assert_eq!(ORNAMENT_TYPES[i + 1], t.name);
            assert_eq!(t.rows.len(), t.roles.len(), "{}", t.name);
            for (r, ro) in t.rows.iter().zip(t.roles) {
                assert_eq!(r.chars().count(), ro.chars().count(), "{}: row {r:?}", t.name);
            }
            assert!(orn_color(t.a).is_some() && orn_color(t.b).is_some(), "{}", t.name);
        }
    }

    #[test]
    fn derived_constants() {
        assert!((TILT - 0.13962634015954636).abs() < 1e-17);
        let l = norm3([-0.58, -0.52, 0.63]);
        assert_eq!(*LKEY, l);
        assert_eq!(VIEW[1], -*SA);
        assert_eq!(N, 16_000);
    }
}
