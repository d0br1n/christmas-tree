//! Colour helpers (`tree_xl.js:61-103`). Colours are `[r, g, b]` in 0..1; packed colours are 0xRRGGBB.

use crate::jsmath::{clamp, exp, js_max, js_min, js_round, mix3, to_int32};

/// 0..1 triple -> 0xRRGGBB (each channel `clamp(Math.round(c * 255), 0, 255)`).
pub fn pack(c: [f64; 3]) -> u32 {
    let ch = |v: f64| clamp(js_round(v * 255.0), 0.0, 255.0);
    // after the clamp a channel is an integer 0..255 or NaN (NaN `<<` 16 is 0, like to_int32)
    let (r, g, b) = (to_int32(ch(c[0])), to_int32(ch(c[1])), to_int32(ch(c[2])));
    ((r << 16) | (g << 8) | b) as u32
}

/// 0xRRGGBB (low 24 bits) -> 0..1 triple.
pub fn unpack(p: u32) -> [f64; 3] {
    [
        ((p >> 16) & 255) as f64 / 255.0,
        ((p >> 8) & 255) as f64 / 255.0,
        (p & 255) as f64 / 255.0,
    ]
}

/// JS `parseInt(s, 16)` for the strings used here: optional leading whitespace, optional sign, optional `0x`,
/// then the longest run of hex digits; NaN when there is none.
fn parse_int16(s: &str) -> f64 {
    let t = s.trim_start_matches(is_js_space);
    let (neg, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    let mut v = 0.0f64;
    let mut any = false;
    for ch in t.chars() {
        match ch.to_digit(16) {
            Some(d) => {
                v = v * 16.0 + d as f64;
                any = true;
            }
            None => break,
        }
    }
    if !any {
        f64::NAN
    } else if neg {
        -v
    } else {
        v
    }
}

/// `String.prototype.slice(a, b)` on the UTF-16 code units; for the ASCII colour strings used here that is `chars`.
fn slice(s: &str, a: usize, b: usize) -> String {
    s.chars().skip(a).take(b.saturating_sub(a)).collect()
}

/// `'#rrggbb'` -> 0..1 triple (no validation, like the JS: bad digits give NaN).
pub fn hex(h: &str) -> [f64; 3] {
    [
        parse_int16(&slice(h, 1, 3)) / 255.0,
        parse_int16(&slice(h, 3, 5)) / 255.0,
        parse_int16(&slice(h, 5, 7)) / 255.0,
    ]
}

/// `const` twin of [`hex`] for table constants; the input must be a well-formed `#rrggbb` (panics at compile time otherwise).
pub const fn hex_const(h: &str) -> [f64; 3] {
    const fn digit(b: u8) -> u8 {
        match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => panic!("bad hex digit"),
        }
    }
    let b = h.as_bytes();
    assert!(b.len() == 7 && b[0] == b'#');
    [
        (digit(b[1]) * 16 + digit(b[2])) as f64 / 255.0,
        (digit(b[3]) * 16 + digit(b[4])) as f64 / 255.0,
        (digit(b[5]) * 16 + digit(b[6])) as f64 / 255.0,
    ]
}

/// Soft shoulder above 0.8.
pub fn tone1(x: f64) -> f64 {
    if x < 0.8 {
        js_max(0.0, x)
    } else {
        0.8 + 0.2 * (1.0 - exp(-(x - 0.8) / 0.2))
    }
}

pub fn tone(c: [f64; 3]) -> [f64; 3] {
    [tone1(c[0]), tone1(c[1]), tone1(c[2])]
}

/// Rec. 709 luminance.
pub fn lum(c: [f64; 3]) -> f64 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// JS `WhiteSpace` + `LineTerminator` (what `String.prototype.trim` removes). Not the same set as
/// `char::is_whitespace`: U+FEFF is in, U+0085 is out.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\u{9}' | '\u{A}' | '\u{B}' | '\u{C}' | '\u{D}' | '\u{20}' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}'
    )
}

/// `'#rgb'` / `'#rrggbb'` (with or without `#`, any case, surrounding whitespace) -> `'#rrggbb'` lower case; else `None`.
/// (The JS also answers null for every non-string; a `&str` cannot be anything else.)
pub fn norm_hex(v: &str) -> Option<String> {
    let t = v.trim_matches(is_js_space);
    let t = t.strip_prefix('#').unwrap_or(t).to_ascii_lowercase();
    if !t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    match t.len() {
        3 => {
            let mut s = String::from("#");
            for c in t.chars() {
                s.push(c);
                s.push(c);
            }
            Some(s)
        }
        6 => Some(format!("#{t}")),
        _ => None,
    }
}

pub const TINSEL_MIN_LUM: f64 = 0.36;

/// Any picked colour -> a tinsel base colour that reads on the night sky and the foliage: keep the hue,
/// scale dark picks up to a minimum luminance, then lift toward grey if still too dark (black -> gunmetal).
pub fn tinsel_base(h: &str) -> [f64; 3] {
    let mut c = hex(h);
    let l = lum(c);
    if l < TINSEL_MIN_LUM {
        let mx = js_max(js_max(c[0], c[1]), c[2]);
        if mx > 0.004 {
            let k = js_min(TINSEL_MIN_LUM / js_max(l, 1e-4), 1.0 / mx);
            c = [c[0] * k, c[1] * k, c[2] * k];
        }
        let l2 = lum(c);
        if l2 < TINSEL_MIN_LUM {
            let a = TINSEL_MIN_LUM - l2;
            c = [
                js_min(1.0, c[0] + a),
                js_min(1.0, c[1] + a),
                js_min(1.0, c[2] + a * 1.08),
            ];
        }
    }
    c
}

/// Piecewise-linear gradient lookup: `p` is `(position, colour)` sorted by position; values past the end give the last colour.
pub fn palette(p: &[(f64, [f64; 3])], v: f64) -> [f64; 3] {
    for n in 1..p.len() {
        if v <= p[n].0 {
            return mix3(p[n - 1].1, p[n].1, (v - p[n - 1].0) / (p[n].0 - p[n - 1].0));
        }
    }
    p[p.len() - 1].1
}
