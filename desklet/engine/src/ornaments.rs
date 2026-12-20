//! Ornaments: baubles and glyph templates, their occlusion, anchoring, auto-decoration and the editor queries
//! (`tree_xl.js:546-570`, `:889-1061`, `:1148-1183`, `:1687-1724`, `:1751-1777`).
//!
//! An ornament is anchored on a cloud sample (`local` + the tier / angle / slant that produced it, so `reanchor`
//! can re-seat it when `messy` rebuilds the tiers). Each compose projects every ornament, accumulates how much
//! foliage covers it while the tree is z-buffered ([`OrnOcclusion`]), and then draws the visible ones back to
//! front through [`Core::dput`] with the ornament id as owner (that is what `pick` reads back).

use serde::{Deserialize, Deserializer, Serialize};

use crate::Core;
use crate::cloud::{NT, tier_p};
use crate::color::{lum, pack, tone, unpack};
use crate::compose::shade_sphere_full;
use crate::consts::{ASP, CA, COLS, N, ORN_COLORS, ROWS, SA, TAU, Template, orn_color, template};
use crate::jsmath::{
    Rng, atan2, clamp, cos, exp, hash, hypot, js_max, js_min, js_round, mix3, norm3, pow, sin, smooth, sqrt,
};
use crate::strings::Glint;

// ================================================================================================ types

/// Ornament type (`'bauble'` plus the template names), serialized as the JS strings. Unknown strings read as
/// `Bauble` (`specType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OrnType {
    #[default]
    Bauble,
    Bell,
    Star,
    Flake,
    Ginger,
    Cane,
    Heart,
    Drum,
    Pine,
}

impl OrnType {
    pub const ALL: [OrnType; 9] = [
        OrnType::Bauble,
        OrnType::Bell,
        OrnType::Star,
        OrnType::Flake,
        OrnType::Ginger,
        OrnType::Cane,
        OrnType::Heart,
        OrnType::Drum,
        OrnType::Pine,
    ];

    /// The JS type string.
    pub fn name(self) -> &'static str {
        match self {
            OrnType::Bauble => "bauble",
            OrnType::Bell => "bell",
            OrnType::Star => "star",
            OrnType::Flake => "flake",
            OrnType::Ginger => "ginger",
            OrnType::Cane => "cane",
            OrnType::Heart => "heart",
            OrnType::Drum => "drum",
            OrnType::Pine => "pine",
        }
    }

    /// `specType`: a template name, anything else is a bauble.
    pub fn from_name(s: &str) -> OrnType {
        OrnType::ALL.into_iter().find(|t| t.name() == s).unwrap_or_default()
    }

    /// The glyph template (`TEMPLATES[type]`); `None` for a bauble.
    pub fn template(self) -> Option<&'static Template> {
        match self {
            OrnType::Bauble => None,
            t => template(t.name()),
        }
    }
}

impl<'de> Deserialize<'de> for OrnType {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(OrnType::from_name(&String::deserialize(d)?))
    }
}

/// A placed ornament (the JS `ornaments[]` items). `tier` is `None` only for an ornament without an anchor tier
/// (restored from a save file that predates tiers): `reanchor` leaves those alone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ornament {
    pub id: u32,
    #[serde(rename = "type")]
    pub kind: OrnType,
    pub color: String,
    #[serde(default)]
    pub r: f64,
    pub local: [f64; 3],
    #[serde(default)]
    pub tier: Option<u8>,
    #[serde(default)]
    pub phi: f64,
    #[serde(default)]
    pub s: f64,
    pub rad: f64,
    #[serde(default)]
    pub band: bool,
    #[serde(default)]
    pub stripes: bool,
    #[serde(default)]
    pub dots: bool,
}

/// What the editor asks for (`{type, color?, r?, band?, stripes?, dots?}`); every field is optional in the JSON.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OrnamentSpec {
    #[serde(rename = "type")]
    pub kind: OrnType,
    pub color: Option<String>,
    pub r: Option<f64>,
    pub band: bool,
    pub stripes: bool,
    pub dots: bool,
}

impl OrnamentSpec {
    /// `spec.r || 2`: 0 and NaN fall back to 2.
    fn radius(&self) -> f64 {
        match self.r {
            Some(r) if r != 0.0 && !r.is_nan() => r,
            _ => 2.0,
        }
    }

    /// `spec.color || fallback` (the empty string is falsy as well).
    fn color_or<'a>(&'a self, fallback: &'a str) -> &'a str {
        match self.color.as_deref() {
            Some(c) if !c.is_empty() => c,
            _ => fallback,
        }
    }
}

/// `setOrnament(it, patch)`: the fields the editor changes on a placed ornament (JS `Object.assign`). `rad` is not
/// recomputed from a new `r`, as in JS.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OrnamentPatch {
    pub color: Option<String>,
    pub r: Option<f64>,
    pub band: Option<bool>,
    pub stripes: Option<bool>,
    pub dots: Option<bool>,
}

/// One cell of an ornament sprite for the editor palette / drag ghost (`previewOrnament`).
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewCell {
    pub dx: i32,
    pub dy: i32,
    pub ch: char,
    /// Packed 0xRRGGBB foreground.
    pub color: u32,
    /// Packed background or -1.
    pub bg: i32,
}

/// A frame sprite: glyphs (the animation layer) and the outline shapes (ornament boxes, snap previews,
/// selection / hover rings). The shape variants carry the optional drawing style the UI sets (`alpha`, packed
/// `color`, line `width`, `dash` pattern); the ornament code leaves those unset.
#[derive(Clone, Debug, PartialEq)]
pub enum Sprite {
    Glyph {
        x: f64,
        y: f64,
        ch: char,
        color: u32,
        bg: Option<i32>,
        alpha: f64,
        size: f64,
    },
    Ring {
        x: f64,
        y: f64,
        rx: f64,
        ry: f64,
        alpha: Option<f64>,
        color: Option<u32>,
        width: Option<f64>,
        dash: Vec<f64>,
    },
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        alpha: Option<f64>,
        color: Option<u32>,
        width: Option<f64>,
        dash: Vec<f64>,
    },
    Dot {
        x: f64,
        y: f64,
        r: f64,
        alpha: Option<f64>,
        color: Option<u32>,
        width: Option<f64>,
        dash: Vec<f64>,
    },
}

impl Sprite {
    pub fn ring(x: f64, y: f64, rx: f64, ry: f64) -> Sprite {
        Sprite::Ring {
            x,
            y,
            rx,
            ry,
            alpha: None,
            color: None,
            width: None,
            dash: Vec::new(),
        }
    }
    pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Sprite {
        Sprite::Rect {
            x,
            y,
            w,
            h,
            alpha: None,
            color: None,
            width: None,
            dash: Vec::new(),
        }
    }
    pub fn dot(x: f64, y: f64, r: f64) -> Sprite {
        Sprite::Dot {
            x,
            y,
            r,
            alpha: None,
            color: None,
            width: None,
            dash: Vec::new(),
        }
    }
}

// ================================================================================================ geometry

/// Screen position of an ornament's anchor (`ornamentScreen`): `col`/`row` of the branch point, `dep` its depth,
/// `cx`/`cy` the centre of the hanging body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub col: f64,
    pub row: f64,
    pub dep: f64,
    pub cx: f64,
    pub cy: f64,
}

fn template_width(tp: &Template) -> usize {
    tp.rows.iter().map(|q| q.chars().count()).max().unwrap_or(0)
}

/// `hangDrop(it)`: rows between the anchor and the centre of the body.
pub fn hang_drop(kind: OrnType, r: f64) -> f64 {
    match kind.template() {
        None => {
            if r < 1.2 {
                1.0
            } else {
                r + 1.2
            }
        }
        Some(tp) => tp.rows.len() as f64 / 2.0 + 1.0,
    }
}

/// `ornamentScreen(it, yaw)`.
pub fn ornament_screen(kind: OrnType, r: f64, local: [f64; 3], yaw: f64) -> Screen {
    let (c, s) = (cos(yaw), sin(yaw));
    let p = local;
    let x = p[0] * c - p[2] * s;
    let z = p[0] * s + p[2] * c;
    let y = p[1];
    let (ca, sa) = (*CA, *SA);
    let col = crate::consts::CX + x * ASP;
    let row = y * ca + z * sa;
    let dep = z * ca - y * sa;
    Screen {
        col,
        row,
        dep,
        cx: col.floor() + 0.5,
        cy: row + hang_drop(kind, r),
    }
}

/// `ornFootprint(it)`: half width / half height of the screen footprint used for occlusion.
fn orn_footprint(it: &Ornament) -> [f64; 2] {
    match it.kind.template() {
        None => {
            if it.r < 1.2 {
                [1.8, 1.0]
            } else {
                [it.r * ASP + 0.8, it.r + 0.6]
            }
        }
        Some(tp) => [template_width(tp) as f64 / 2.0 + 0.5, tp.rows.len() as f64 / 2.0 + 0.5],
    }
}

// ================================================================================================ occlusion

const OCC_D0: f64 = 2.0;
const OCC_D1: f64 = 6.0;
const OCC_K: f64 = 0.25;

/// An ornament's screen footprint for the current compose (`OFP[k]`): `d` collects the kernel-weighted tree
/// samples in front of it.
#[derive(Clone, Debug)]
pub struct Footprint {
    /// Index into `Core::ornaments`.
    pub it: usize,
    pub sp: Screen,
    pub rx: f64,
    pub ry: f64,
    pub d: f64,
}

/// Ornament occlusion as a smooth function of yaw: every tree sample that projects into an ornament's footprint
/// and lies in front of it adds `kernel(screen offset) * ramp(depth in front)`. Footprints are listed per cell
/// (`ofpHead` / `ofpIdx` / `ofpNext`).
pub struct OrnOcclusion {
    pub ofp: Vec<Footprint>,
    head: Vec<i32>,
    idx: Vec<u32>,
    next: Vec<i32>,
    cells: Vec<usize>,
}

impl Default for OrnOcclusion {
    fn default() -> Self {
        OrnOcclusion {
            ofp: Vec::new(),
            head: vec![-1; N],
            idx: Vec::new(),
            next: Vec::new(),
            cells: Vec::new(),
        }
    }
}

impl OrnOcclusion {
    /// `prepOrnOcclusion(yaw)`.
    pub(crate) fn prep(&mut self, yaw: f64, ornaments: &[Ornament]) {
        for &i in &self.cells {
            self.head[i] = -1;
        }
        self.cells.clear();
        self.idx.clear();
        self.next.clear();
        self.ofp.clear();
        for (k, it) in ornaments.iter().enumerate() {
            let sp = ornament_screen(it.kind, it.r, it.local, yaw);
            let [rx, ry] = orn_footprint(it);
            self.ofp.push(Footprint {
                it: k,
                sp,
                rx,
                ry,
                d: 0.0,
            });
            let mut y = (sp.cy - ry).floor();
            while y <= (sp.cy + ry).floor() {
                let mut x = (sp.col - rx).floor();
                while x <= (sp.col + rx).floor() {
                    if !(x < 0.0 || y < 0.0 || x >= COLS as f64 || y >= ROWS as f64) {
                        let i = y as usize * COLS + x as usize;
                        if self.head[i] < 0 {
                            self.cells.push(i);
                        }
                        self.idx.push(k as u32);
                        self.next.push(self.head[i]);
                        self.head[i] = self.idx.len() as i32 - 1;
                    }
                    x += 1.0;
                }
                y += 1.0;
            }
        }
    }

    /// The per-sample footprint loop of `renderTree`: `i` is the cell, `(fx, fy)` the sample's screen position,
    /// `dep` its depth.
    pub(crate) fn accumulate(&mut self, i: usize, fx: f64, fy: f64, dep: f64) {
        let mut e = self.head[i];
        while e >= 0 {
            let f = &mut self.ofp[self.idx[e as usize] as usize];
            e = self.next[e as usize];
            let u = (fx - f.sp.col) / f.rx;
            let v = (fy - f.sp.cy) / f.ry;
            let d2 = u * u + v * v;
            if d2 >= 1.0 || dep <= f.sp.dep + OCC_D0 {
                continue;
            }
            let kk = (1.0 - d2) * (1.0 - d2);
            f.d += kk * smooth(f.sp.dep + OCC_D0, f.sp.dep + OCC_D1, dep);
        }
    }
}

// ================================================================================================ cells

/// One glyph cell of an ornament (baubleCells / templateCells output). `bg` is packed or -1.
#[derive(Clone, Debug)]
struct OCell {
    x: i32,
    y: i32,
    ch: char,
    c: [f64; 3],
    bold: bool,
    dz: f64,
    bg: i32,
    glint: bool,
}

fn shade_scale(c: [f64; 3], lf: f64) -> [f64; 3] {
    let k = 0.5 + 0.5 * lf;
    [c[0] * k, c[1] * k, c[2] * k]
}

fn scale3(c: [f64; 3], k: f64) -> [f64; 3] {
    [c[0] * k, c[1] * k, c[2] * k]
}

/// What `baubleCells` reads from the ornament.
struct Bauble<'a> {
    r: f64,
    color: &'a str,
    band: bool,
    stripes: bool,
    dots: bool,
    id: i32,
}

/// `ORN_COLORS[name] || ORN_COLORS.red`.
fn color_or_red(name: &str) -> [f64; 3] {
    orn_color(name).unwrap_or(ORN_COLORS[0].1)
}

/// `baubleCells(it, cx, cy, lf)`: a bauble centred at (cx, cy) as a block of character cells, a coloured fill
/// behind each body glyph, rim glyphs on the sky.
fn bauble_cells(it: &Bauble, cx: f64, cy: f64, lf: f64) -> Vec<OCell> {
    let r = it.r;
    let base = color_or_red(it.color);
    let rx = r * ASP;
    let mut out: Vec<OCell> = Vec::new();
    let gloss = if it.color == "silver" || it.color == "gold" {
        50.0
    } else {
        30.0
    };
    let fx = cx.floor() as i32;
    let fy = cy.floor() as i32;
    if r < 1.2 {
        let l = shade_scale(shade_sphere_full(norm3([-0.6, 0.0, 0.8]), base, 30.0).c, lf);
        let rr = shade_scale(shade_sphere_full(norm3([0.6, 0.0, 0.8]), base, 30.0).c, lf);
        let c = shade_scale(shade_sphere_full([0.0, 0.0, 1.0], base, 30.0).c, lf);
        out.push(OCell {
            x: fx - 1,
            y: fy,
            ch: '(',
            c: tone(l),
            bold: true,
            dz: 0.0,
            bg: -1,
            glint: false,
        });
        out.push(OCell {
            x: fx,
            y: fy,
            ch: '°',
            c: mix3([0.8, 0.8, 0.8], [1.0, 0.97, 0.9], lf),
            bold: true,
            dz: 0.3,
            bg: pack(tone(scale3(c, 0.75))) as i32,
            glint: true,
        });
        out.push(OCell {
            x: fx + 1,
            y: fy,
            ch: ')',
            c: tone(scale3(rr, 0.8)),
            bold: false,
            dz: 0.0,
            bg: -1,
            glint: false,
        });
        return out;
    }
    out.push(OCell {
        x: fx,
        y: (cy - r - 1.1).floor() as i32,
        ch: '|',
        c: shade_scale([0.70, 0.58, 0.30], lf),
        bold: false,
        dz: 0.0,
        bg: -1,
        glint: false,
    });
    for dx in -1i32..=1 {
        let t = (dx + 1) as f64 / 2.0;
        out.push(OCell {
            x: fx + dx,
            y: (cy - r - 0.25).floor() as i32,
            ch: if dx != 0 { if dx < 0 { '[' } else { ']' } } else { '=' },
            c: shade_scale(mix3([1.0, 0.86, 0.5], [0.4, 0.28, 0.12], t), lf),
            bold: true,
            dz: 0.1,
            bg: pack(shade_scale(mix3([0.45, 0.34, 0.12], [0.18, 0.12, 0.05], t), lf)) as i32,
            glint: false,
        });
    }
    let mut best = -1.0f64;
    let mut best_k: Option<usize> = None;
    let mut yf = (cy - r - 0.5).floor();
    while yf <= (cy + r + 0.5).ceil() {
        let mut xf = (cx - rx - 1.0).floor();
        while xf <= (cx + rx + 1.0).ceil() {
            let (x, y) = (xf as i32, yf as i32);
            xf += 1.0;
            let mut cov = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let u = (x as f64 + (sx as f64 + 0.5) / 4.0 - cx) / rx;
                    let v = (y as f64 + (sy as f64 + 0.5) / 4.0 - cy) / r;
                    if u * u + v * v <= 1.0 {
                        cov += 1;
                    }
                }
            }
            if cov < 3 {
                continue;
            }
            let cov = cov as f64 / 16.0;
            let mut u = (x as f64 + 0.5 - cx) / rx;
            let mut v = (y as f64 + 0.5 - cy) / r;
            let d = hypot(&[u, v]);
            if d > 0.97 {
                u *= 0.97 / d;
                v *= 0.97 / d;
            }
            let nz = sqrt(js_max(0.0, 1.0 - u * u - v * v));
            let sh = shade_sphere_full([u, v, nz], base, gloss);
            let mut c = shade_scale(sh.c, lf);
            let mut deco: Option<char> = None;
            if it.band && (v + 0.05).abs() < 0.2 {
                c = mix3(
                    c,
                    shade_scale(
                        mix3([1.0, 0.84, 0.42], [0.25, 0.16, 0.05], 1.0 - js_min(1.0, sh.diff * 1.2)),
                        lf,
                    ),
                    0.8,
                );
                deco = Some('=');
            }
            if it.stripes && ((u * 1.6 - v * 0.9 + 4.0) * 2.2).floor() % 2.0 == 0.0 {
                c = mix3(c, [0.96, 0.94, 0.9], 0.55 * (0.3 + sh.diff) * (0.5 + 0.5 * lf));
                deco = deco.or(Some('/'));
            }
            if it.dots && hash(x - fx, y - fy, 13, it.id) < 0.3 && cov > 0.9 {
                deco = deco.or(Some('·'));
            }
            let l = clamp(lum(c), 0.0, 1.0);
            let (ch, fg, bg, bold);
            if cov < 0.62 {
                // rim: curve glyphs, no fill
                ch = if v.abs() < 0.55 {
                    if u < 0.0 { '(' } else { ')' }
                } else if v < 0.0 {
                    if u.abs() < 0.45 { '-' } else { '.' }
                } else if u.abs() < 0.45 {
                    '-'
                } else if u < 0.0 {
                    '`'
                } else {
                    '\''
                };
                fg = tone([c[0] * 1.1 + 0.05, c[1] * 1.1 + 0.05, c[2] * 1.1 + 0.05]);
                bg = -1;
                bold = true;
            } else {
                // body: glyph on a coloured cell fill
                bg = pack(tone([c[0] * 0.62, c[1] * 0.62, c[2] * 0.62])) as i32;
                let mut f = tone([c[0] * 1.15 + 0.04, c[1] * 1.15 + 0.04, c[2] * 1.15 + 0.06]);
                let mut g = deco.unwrap_or(if l > 0.75 {
                    '%'
                } else if l > 0.5 {
                    '='
                } else if l > 0.3 {
                    ':'
                } else if l > 0.15 {
                    '.'
                } else {
                    ' '
                });
                if u > 0.25 && u < 0.7 && v > 0.15 && v < 0.6 && r >= 1.8 && deco.is_none() {
                    g = if u + v < 0.85 { '\'' } else { '.' };
                    f = tone(mix3(c, [0.75, 0.85, 1.0], 0.55));
                }
                ch = g;
                fg = f;
                bold = l > 0.55;
                if sh.spec > best {
                    best = sh.spec;
                    best_k = Some(out.len());
                }
            }
            out.push(OCell {
                x,
                y,
                ch,
                c: fg,
                bold,
                dz: nz * r * 0.5,
                bg,
                glint: false,
            });
        }
        yf += 1.0;
    }
    if let Some(k) = best_k {
        let q = &mut out[k];
        q.ch = if r >= 2.2 { '@' } else { '*' };
        q.c = mix3([0.8, 0.8, 0.8], [1.0, 1.0, 0.96], lf);
        q.bold = true;
        q.glint = true;
        q.bg = pack(mix3(unpack(q.bg as u32), [1.0, 0.95, 0.85], 0.55 * lf)) as i32;
    }
    out
}

/// JS `+role` for a role character: digits are their value, a space is 0, anything else NaN.
fn role_num(role: char) -> f64 {
    match role {
        '0'..='9' => (role as u8 - b'0') as f64,
        ' ' => 0.0,
        _ => f64::NAN,
    }
}

/// `(+role % 2)` as a truth value (NaN and 0 are falsy).
fn odd_role(role: char) -> bool {
    let m = role_num(role) % 2.0;
    m != 0.0 && !m.is_nan()
}

/// `templateCells(type, colorName, lf)`: glyph cells of a template ornament in its own grid (x = column, y = row)
/// with its width and height. Star facets, cane stripes and gingerbread icing are shaded per cell.
fn template_cells(tp: &Template, color_name: &str, lf: f64) -> (Vec<OCell>, usize, usize) {
    let mut out = Vec::new();
    let h = tp.rows.len();
    let w = template_width(tp);
    let (wf, hf) = (w as f64, h as f64);
    let a = orn_color(color_name).unwrap_or_else(|| color_or_red(tp.a));
    let b = color_or_red(tp.b);
    for j in 0..h {
        let row: Vec<char> = tp.rows[j].chars().collect();
        let roles: Vec<char> = tp.roles[j].chars().collect();
        for i in 0..row.len() {
            let mut ch = row[i];
            let role = roles[i];
            if ch == ' ' && !(tp.cyl && role != ' ') {
                continue;
            }
            let u = ((i as f64 + 0.5) / wf) * 2.0 - 1.0;
            let v = ((j as f64 + 0.5) / hf) * 2.0 - 1.0;
            let n;
            let mut base = a;
            let mut gloss = 18.0;
            let mut hot = false;
            match tp.kind {
                Some("star") => {
                    // bevelled 5-point star: each arm has a lit and a shadowed facet
                    let dx = (i as f64 + 0.5 - wf / 2.0) / ASP;
                    let dy = j as f64 + 0.5 - 2.45;
                    if hypot(&[dx, dy]) < 0.45 {
                        hot = true;
                        n = [0.0, 0.0, 1.0];
                        ch = '*';
                    } else {
                        let ang = atan2(dy, dx);
                        let ax = -std::f64::consts::PI / 2.0
                            + js_round((ang + std::f64::consts::PI / 2.0) / (TAU / 5.0)) * TAU / 5.0;
                        let side = if atan2(sin(ang - ax), cos(ang - ax)) < 0.0 {
                            -1.0
                        } else {
                            1.0
                        };
                        n = norm3([
                            -sin(ax) * side * 0.62 + cos(ax) * 0.12,
                            cos(ax) * side * 0.62 + sin(ax) * 0.12,
                            0.78,
                        ]);
                    }
                    gloss = 12.0;
                }
                Some("cane") => {
                    // striped tube: left column lit, right column shaded, hook top faces up
                    let side = if i == 0 || i == 4 {
                        -1.0
                    } else if i == 1 || i == 5 {
                        1.0
                    } else {
                        0.0
                    };
                    n = if j == 0 {
                        norm3([u * 0.5, -0.75, 0.6])
                    } else {
                        norm3([side * 0.65, 0.0, 0.76])
                    };
                    base = if odd_role(role) { a } else { [0.97, 0.95, 0.92] };
                    gloss = 30.0;
                }
                Some("ginger") => {
                    // domed cookie, darker baked edge, white icing, candy buttons
                    n = norm3([u * 0.5, v * 0.4, 1.0]);
                    base = match role {
                        'w' => [0.98, 0.96, 0.9],
                        'r' => [0.9, 0.12, 0.14],
                        'g' => [0.15, 0.75, 0.3],
                        'a' => [a[0] * 0.9, a[1] * 0.85, a[2] * 0.8],
                        _ => [a[0] * 1.15, a[1] * 1.1, a[2] * 1.05],
                    };
                }
                _ => {
                    n = if tp.cyl {
                        norm3([u * 0.9, -0.2 + v * 0.2, sqrt(js_max(0.05, 1.0 - u * u * 0.8))])
                    } else {
                        norm3([u * 0.7, v * 0.5, 1.0])
                    };
                    if role == 'b' {
                        base = b;
                    } else if role == 'w' {
                        base = [0.95, 0.95, 0.92];
                    } else if ('1'..='9').contains(&role) {
                        base = if odd_role(role) {
                            [0.92, 0.10, 0.12]
                        } else {
                            [0.97, 0.95, 0.92]
                        };
                    }
                }
            }
            let mut c = shade_scale(shade_sphere_full(n, base, gloss).c, lf);
            if tp.kind.is_some() {
                // fill light so shadow facets keep their colour
                let k = 0.3 * (0.5 + 0.5 * lf);
                c = [c[0] + base[0] * k, c[1] + base[1] * k, c[2] + base[2] * k];
            }
            let l = lum(c);
            if tp.kind == Some("star") && role == 'f' && !hot {
                ch = if l > 0.62 {
                    '#'
                } else if l > 0.42 {
                    '+'
                } else if l > 0.26 {
                    '='
                } else {
                    ':'
                };
            }
            let fg = if hot {
                [1.0, 1.0, 0.9]
            } else {
                tone([c[0] * 1.15 + 0.05, c[1] * 1.15 + 0.05, c[2] * 1.15 + 0.05])
            };
            out.push(OCell {
                x: i as i32,
                y: j as i32,
                ch: if ch == ' ' { ':' } else { ch },
                c: fg,
                bold: hot || l > 0.35 || tp.kind == Some("cane") || tp.kind == Some("ginger"),
                dz: 0.0,
                bg: if tp.no_fill {
                    -1
                } else {
                    pack(tone([c[0] * 0.45, c[1] * 0.45, c[2] * 0.45])) as i32
                },
                glint: false,
            });
        }
    }
    (out, w, h)
}

/// `previewOrnament(spec)`: the glyph sprite of an ornament as `[{dx, dy, ch, color, bg}]`, the same cells as on
/// the tree (full light, centred on the origin).
pub fn preview_ornament(spec: &OrnamentSpec) -> Vec<PreviewCell> {
    match spec.kind.template() {
        None => {
            let it = Bauble {
                r: spec.radius(),
                color: spec.color_or("red"),
                band: spec.band,
                stripes: spec.stripes,
                dots: spec.dots,
                id: 0,
            };
            bauble_cells(&it, 0.5, 0.5, 1.0)
                .into_iter()
                .map(|q| PreviewCell {
                    dx: q.x,
                    dy: q.y,
                    ch: q.ch,
                    color: pack(q.c),
                    bg: q.bg,
                })
                .collect()
        }
        Some(tp) => {
            let (cells, w, h) = template_cells(tp, spec.color.as_deref().unwrap_or(""), 1.0);
            cells
                .into_iter()
                .map(|q| PreviewCell {
                    dx: q.x - (w >> 1) as i32,
                    dy: q.y - (h >> 1) as i32,
                    ch: q.ch,
                    color: pack(q.c),
                    bg: q.bg,
                })
                .collect()
        }
    }
}

// ================================================================================================ drawing

const SKY_UNDER: [f64; 3] = [0.03, 0.05, 0.10];

impl Core {
    /// `contactShadow(cx, cy, rx, r, k)`: darken the foliage cells (layer 4) under an ornament.
    fn contact_shadow(&mut self, cx: f64, cy: f64, rx: f64, r: f64, k: f64) {
        let fa = 1.0 - 0.6 * k;
        let fb = 1.0 - 0.5 * k;
        let mut y = (cy - r * 0.2).floor();
        while y <= (cy + r + 1.0).ceil() {
            let mut x = (cx - rx * 0.3).floor();
            while x <= (cx + rx + 2.0).ceil() {
                let (xx, yy) = (x, y);
                x += 1.0;
                if xx < 0.0 || yy < 0.0 || xx >= COLS as f64 || yy >= ROWS as f64 {
                    continue;
                }
                let i = yy as usize * COLS + xx as usize;
                if self.layer[i] != 4 {
                    continue;
                }
                let u = (xx + 0.5 - cx - 1.4) / (rx + 1.0);
                let v = (yy + 0.5 - cy - 0.7) / (r + 0.6);
                if u * u + v * v < 1.0 {
                    let c = unpack(self.sfg[i]);
                    self.sfg[i] = pack([c[0] * fa, c[1] * fa, c[2] * (fa + 0.08 * k)]) | (self.sfg[i] & 0x100_0000);
                    if self.sbg[i] >= 0 {
                        let b = unpack(self.sbg[i] as u32);
                        self.sbg[i] = pack([b[0] * fb, b[1] * fb, b[2] * (fb + 0.05 * k)]) as i32;
                    }
                }
            }
            y += 1.0;
        }
    }

    /// `oput(...)`: one ornament cell at visibility `vis` in [0, 1]: below 1 the ornament thins out (a fixed hash
    /// per ornament cell decides which cells go first, so the set only shrinks or grows as `vis` moves) and its
    /// colours blend toward what is under it.
    #[allow(clippy::too_many_arguments)]
    fn oput(
        &mut self,
        x: f64,
        y: f64,
        depth: f64,
        ch: char,
        mut col: [f64; 3],
        mut bold: bool,
        mut bg: i32,
        own: i32,
        vis: f64,
        hk: f64,
    ) -> Option<usize> {
        let (x, y) = (x.floor(), y.floor());
        if x < 0.0 || y < 0.0 || x >= COLS as f64 || y >= ROWS as f64 {
            return None;
        }
        if vis < 0.999 && hk > vis * 1.35 - 0.1 {
            return None;
        }
        if vis < 0.999 {
            let i = y as usize * COLS + x as usize;
            let k = clamp((1.0 - vis) * 0.9, 0.0, 0.9);
            let under = if self.sch[i] == 32 {
                SKY_UNDER
            } else {
                unpack(self.sfg[i])
            };
            col = mix3(col, under, k);
            if bg >= 0 {
                let under_bg = if self.sbg[i] >= 0 {
                    unpack(self.sbg[i] as u32)
                } else {
                    SKY_UNDER
                };
                bg = pack(mix3(unpack(bg as u32), under_bg, k)) as i32;
            }
            bold = bold && vis > 0.6;
        }
        let id = self.dput(x, y, depth, ch as u16, col, bold, Some(3.6), Some(own))?;
        if bg >= 0 {
            self.sbg[id] = bg;
        }
        Some(id)
    }

    /// `drawBauble(it, cx, cy, depth, own, lf, vis)`.
    #[allow(clippy::too_many_arguments)]
    fn draw_bauble(&mut self, it: &Ornament, cx: f64, cy: f64, depth: f64, own: i32, lf: f64, vis: f64) {
        let (fx, fy) = (cx.floor() as i32, cy.floor() as i32);
        let look = Bauble {
            r: it.r,
            color: &it.color,
            band: it.band,
            stripes: it.stripes,
            dots: it.dots,
            id: it.id as i32,
        };
        for q in bauble_cells(&look, cx, cy, lf) {
            let hk = hash(q.x - fx, q.y - fy, it.id as i32, 91);
            let i = self.oput(
                q.x as f64,
                q.y as f64,
                depth + q.dz,
                q.ch,
                q.c,
                q.bold,
                q.bg,
                own,
                vis,
                hk,
            );
            if let Some(i) = i
                && q.glint
                && vis > 0.5
            {
                self.glint_cells.push(Glint {
                    i,
                    ph: hash(it.id as i32, 3, 3, 1),
                    ice: false,
                });
            }
        }
        if it.r < 1.2 {
            self.orn_box.insert(own, Sprite::ring(cx, cy.floor() + 0.5, 2.3, 1.2));
            return;
        }
        self.orn_box
            .insert(own, Sprite::ring(cx, cy, it.r * ASP + 0.7, it.r + 0.45));
        self.contact_shadow(cx, cy, it.r * ASP, it.r, vis);
    }

    /// `drawTemplate(it, cx, cy, depth, own, lf, vis)`.
    #[allow(clippy::too_many_arguments)]
    fn draw_template(
        &mut self,
        it: &Ornament,
        tp: &Template,
        cx: f64,
        cy: f64,
        depth: f64,
        own: i32,
        lf: f64,
        vis: f64,
    ) {
        let (cells, w, h) = template_cells(tp, &it.color, lf);
        let (wf, hf) = (w as f64, h as f64);
        let x0 = js_round(cx - wf / 2.0);
        let y0 = js_round(cy - hf / 2.0);
        if it.kind != OrnType::Cane {
            self.oput(
                cx,
                y0 - 1.0,
                depth,
                '|',
                shade_scale([0.7, 0.6, 0.35], lf),
                false,
                -1,
                own,
                vis,
                hash(99, -1, it.id as i32, 91),
            );
        }
        for q in &cells {
            let hk = hash(q.x, q.y, it.id as i32, 91);
            self.oput(
                x0 + q.x as f64,
                y0 + q.y as f64,
                depth + 0.4,
                q.ch,
                q.c,
                q.bold,
                q.bg,
                own,
                vis,
                hk,
            );
        }
        self.orn_box
            .insert(own, Sprite::rect(x0 - 0.45, y0 - 0.45, wf + 0.9, hf + 0.9));
        self.contact_shadow(cx - wf / 2.0 + 1.0, cy - hf / 2.0 + 0.5, wf / 2.0, hf / 2.0, vis);
    }

    /// `drawOrnaments(yaw)`: which ornaments show for a view (facing the viewer, anchor not hidden behind foliage),
    /// lit by the tree's own key-light shadow map and drawn back to front. `yaw` must be the one `render_tree` just
    /// prepared the occlusion for.
    pub(crate) fn draw_ornaments(&mut self, yaw: f64) {
        self.cur_kind = 2;
        let (c, s) = (cos(yaw), sin(yaw));
        let mut vis: Vec<(usize, Screen, f64, f64)> = Vec::new();
        for f in &self.occlusion.ofp {
            let it = &self.ornaments[f.it];
            let sp = f.sp;
            if sp.row < -4.0 || sp.row >= ROWS as f64 + 4.0 || sp.col < -4.0 || sp.col >= COLS as f64 + 4.0 {
                continue;
            }
            // visibility = facing x exp(-occluder density): roughly the chance a footprint cell is not covered by foliage in front
            let p = it.local;
            let h = hypot(&[p[0], p[2]]);
            let rl = if h == 0.0 || h.is_nan() { 1.0 } else { h };
            let nz = (p[0] * s + p[2] * c) / rl; // radial direction toward the viewer: 1 front, -1 back
            let face = smooth(-0.55, -0.12, nz);
            if face <= 0.0 {
                continue;
            }
            let dens = f.d / (std::f64::consts::PI * f.rx * f.ry / 3.0); // kernel-weighted samples in front, per cell
            let v = face * exp(-OCC_K * dens);
            if v < 0.03 {
                continue;
            }
            let hd = hang_drop(it.kind, it.r);
            let lx = p[0] + p[0] / rl * 0.8;
            let lz = p[2] + p[2] / rl * 0.8;
            let lf = self
                .sm
                .shadow_at(lx * c - lz * s, p[1] + hd * 0.6, lx * s + lz * c, 1.4);
            vis.push((f.it, sp, lf, v));
            self.orn_vis.insert(it.id, v);
        }
        // a NaN depth compares equal, as a NaN comparator result does in JS
        vis.sort_by(|a, b| a.1.dep.partial_cmp(&b.1.dep).unwrap_or(std::cmp::Ordering::Equal));
        for (k, sp, lf, v) in vis {
            let it = self.ornaments[k].clone();
            match it.kind.template() {
                None => self.draw_bauble(&it, sp.cx, sp.cy, sp.dep + 0.6, it.id as i32, lf, v),
                Some(tp) => self.draw_template(&it, tp, sp.cx, sp.cy, sp.dep + 0.6, it.id as i32, lf, v),
            }
        }
        self.cur_kind = 1;
    }
}

// ================================================================================================ placement

/// `autoDecorate`'s type table (type, weight).
const KINDS: [(OrnType, f64); 9] = [
    (OrnType::Bauble, 34.0),
    (OrnType::Bell, 4.0),
    (OrnType::Star, 3.0),
    (OrnType::Flake, 3.0),
    (OrnType::Ginger, 3.0),
    (OrnType::Cane, 4.0),
    (OrnType::Heart, 2.0),
    (OrnType::Drum, 1.0),
    (OrnType::Pine, 2.0),
];
const BAUBLE_COLORS: [&str; 8] = ["red", "gold", "blue", "silver", "purple", "teal", "copper", "pink"];

impl Core {
    /// `autoDecorate(count)` as `create()` calls it (no `|| 64`): replace the ornaments with up to `count` placed
    /// all around the tree from the stream `rng(SEED * 31 + 7)` (never the shared one). Ids keep counting up.
    pub(crate) fn auto_decorate_n(&mut self, count: usize) {
        let mut ra = Rng::new(self.seed as f64 * 31.0 + 7.0);
        self.ornaments.clear();
        let total: f64 = KINDS.iter().map(|k| k.1).sum();
        let mut pt = [0.0f64; 8];
        let (mut tries, mut bc) = (0u32, 0usize);
        while self.ornaments.len() < count {
            // JS: `tries++ < 5000`
            tries += 1;
            if tries > 5000 {
                break;
            }
            let k = 1 + (pow(ra.next(), 0.7) * (NT - 1) as f64).floor() as usize;
            let phi = ra.next() * TAU;
            let s_raw = 0.45 + ra.next() * 0.35;
            let t = &self.tiers[k];
            tier_p(t, phi, s_raw, &mut pt);
            let s = js_min(s_raw, pt[5] * 0.92);
            tier_p(t, phi, s, &mut pt);
            let (pk, r0, r1, o1, o2, o3) = (ra.next(), ra.next(), ra.next(), ra.next(), ra.next(), ra.next());
            if pt[3] < 0.55 {
                continue;
            }
            let mut pick = pk * total;
            let mut kind = OrnType::Bauble;
            for (kk, w) in KINDS {
                pick -= w;
                if pick < 0.0 {
                    kind = kk;
                    break;
                }
            }
            let scale = k as f64 / (NT - 1) as f64;
            let bauble = kind == OrnType::Bauble;
            let r = if bauble {
                if r0 < 0.2 { 0.8 } else { 1.6 + scale * (0.9 + r1 * 1.7) }
            } else {
                0.0
            };
            let rad = if bauble { r + 1.4 } else { 3.2 };
            let p = [pt[0], pt[1], pt[2]];
            let clear = self.ornaments.iter().all(|o| {
                hypot(&[o.local[0] - p[0], (o.local[1] - p[1]) * 1.2, o.local[2] - p[2]]) >= (o.rad + rad) * 0.9
            });
            if !clear {
                continue;
            }
            let (color, band, stripes, dots) = if bauble {
                let c = BAUBLE_COLORS[bc % BAUBLE_COLORS.len()];
                bc += 1;
                (c.to_string(), o1 < 0.28, o2 < 0.18, o3 < 0.2)
            } else {
                (kind.template().expect("template").a.to_string(), false, false, false)
            };
            let id = self.next_id;
            self.next_id += 1;
            self.ornaments.push(Ornament {
                id,
                kind,
                color,
                r,
                local: p,
                tier: Some(k as u8),
                phi,
                s,
                rad,
                band,
                stripes,
                dots,
            });
        }
        self.dirty = true;
    }

    /// `T.autoDecorate(n)`: `n || 64`.
    pub fn auto_decorate(&mut self, n: u32) {
        self.auto_decorate_n(if n == 0 { 64 } else { n as usize });
    }

    /// `reanchor()`: re-seat the anchored ornaments on the (rebuilt) tiers.
    pub(crate) fn reanchor(&mut self) {
        let mut pt = [0.0f64; 8];
        for it in &mut self.ornaments {
            let Some(k) = it.tier else { continue };
            tier_p(&self.tiers[k as usize], it.phi, js_min(it.s, 0.98), &mut pt);
            it.local = [pt[0], pt[1], pt[2]];
        }
    }

    /// `findAnchor(type, r, col, row)`: the cloud sample (foliage, near the screen cell, nearer ones preferred)
    /// an ornament dropped with its centre at `(col, row)` would hang from. Composes first when needed.
    fn find_anchor(&mut self, kind: OrnType, r: f64, col: f64, row: f64) -> Option<usize> {
        self.ensure_cloud();
        if self.composed_yaw.is_nan() {
            self.ensure(self.state.yaw);
        } else if self.dirty {
            self.ensure(self.composed_yaw);
        }
        let ax = col.floor();
        let ay = (row - hang_drop(kind, r)).floor();
        let mut best: Option<usize> = None;
        let mut bd = 1e9;
        for dy in -3i32..=3 {
            for dx in -4i32..=4 {
                let (x, y) = (ax + dx as f64, ay + dy as f64);
                if x < 0.0 || y < 0.0 || x >= COLS as f64 || y >= ROWS as f64 {
                    continue;
                }
                let i = y as usize * COLS + x as usize;
                if self.sidx[i] < 0 || self.cloud.m[self.sidx[i] as usize] != 1 {
                    continue;
                }
                let (dxf, dyf) = (dx as f64, dy as f64);
                let d = dxf * dxf / (ASP * ASP) + dyf * dyf - 0.35 * self.zb[i] as f64;
                if d < bd {
                    bd = d;
                    best = Some(i);
                }
            }
        }
        best.map(|i| self.sidx[i] as usize)
    }

    /// `addOrnament(spec, col, row)`: drop an ornament whose centre is at screen cell `(col, row)`, anchored on the
    /// branch surface above. `None` when there is no anchor there.
    pub fn add_ornament(&mut self, spec: &OrnamentSpec, col: f64, row: f64) -> Option<Ornament> {
        self.ensure_cloud();
        let kind = spec.kind;
        let bauble = kind == OrnType::Bauble;
        let r = if bauble { spec.radius() } else { 0.0 };
        let n = self.find_anchor(kind, r, col, row)?;
        let cl = &self.cloud;
        let it = Ornament {
            id: self.next_id,
            kind,
            color: spec
                .color_or(if bauble {
                    "red"
                } else {
                    kind.template().expect("template").a
                })
                .to_string(),
            r,
            local: [cl.x[n] as f64, cl.y[n] as f64, cl.z[n] as f64],
            tier: Some(cl.k[n]),
            phi: cl.phi[n] as f64,
            s: cl.s[n] as f64,
            rad: if bauble { r + 1.4 } else { 3.2 },
            band: spec.band,
            stripes: spec.stripes,
            dots: spec.dots,
        };
        self.next_id += 1;
        self.ornaments.push(it.clone());
        self.dirty = true;
        Some(it)
    }

    /// `snapPreview(spec, col, row)`: outline (shape sprites) of where `add_ornament` would hang the ornament.
    pub fn snap_preview(&mut self, spec: &OrnamentSpec, col: f64, row: f64) -> Option<Vec<Sprite>> {
        self.ensure_cloud();
        let kind = spec.kind;
        let r = if kind == OrnType::Bauble { spec.radius() } else { 0.0 };
        let n = self.find_anchor(kind, r, col, row)?;
        let cl = &self.cloud;
        let local = [cl.x[n] as f64, cl.y[n] as f64, cl.z[n] as f64];
        let sp = ornament_screen(kind, r, local, self.composed_yaw);
        let hook = Sprite::dot(sp.cx, sp.row.floor() + 0.5, 0.28);
        let Some(tp) = kind.template() else {
            return Some(if r >= 1.2 {
                vec![Sprite::ring(sp.cx, sp.cy, r * ASP + 0.35, r + 0.3), hook]
            } else {
                vec![Sprite::ring(sp.cx, sp.cy.floor() + 0.5, 2.3, 1.2), hook]
            });
        };
        let (h, w) = (tp.rows.len() as f64, template_width(tp) as f64);
        let x0 = js_round(sp.cx - w / 2.0);
        let y0 = js_round(sp.cy - h / 2.0);
        Some(vec![Sprite::rect(x0 - 0.35, y0 - 0.35, w + 0.7, h + 0.7), hook])
    }

    /// `pick(col, row)`: the ornament that owns the cell of the last compose (call after `ensure` / a static read).
    pub fn pick(&self, col: f64, row: f64) -> Option<&Ornament> {
        let (fc, fr) = (col.floor(), row.floor());
        if fc.is_nan() || fr.is_nan() {
            return None;
        }
        let x = clamp(fc, 0.0, COLS as f64 - 1.0) as usize;
        let y = clamp(fr, 0.0, ROWS as f64 - 1.0) as usize;
        let id = self.owner[y * COLS + x];
        if id > 0 {
            self.ornaments.iter().find(|o| o.id as i32 == id)
        } else {
            None
        }
    }

    /// `isTree(col, row)`: the cell shows foliage (or the star topper).
    pub fn is_tree(&self, col: f64, row: f64) -> bool {
        let (x, y) = (col.floor(), row.floor());
        if x < 0.0 || y < 0.0 || x >= COLS as f64 || y >= ROWS as f64 {
            return false;
        }
        let i = y as usize * COLS + x as usize;
        self.sidx[i] >= 0 || self.layer[i] == 7
    }

    /// `removeOrnament(it)`: drop the ornament with this id.
    pub fn remove_ornament(&mut self, id: u32) {
        if let Some(k) = self.ornaments.iter().position(|o| o.id == id) {
            self.ornaments.remove(k);
            self.dirty = true;
        }
    }

    /// `setOrnament(it, patch)`: apply the patch to the ornament with this id and recompose. False for an unknown id.
    pub fn set_ornament(&mut self, id: u32, p: OrnamentPatch) -> bool {
        let Some(it) = self.ornaments.iter_mut().find(|o| o.id == id) else {
            return false;
        };
        if let Some(c) = p.color {
            it.color = c;
        }
        if let Some(r) = p.r {
            it.r = r;
        }
        if let Some(b) = p.band {
            it.band = b;
        }
        if let Some(b) = p.stripes {
            it.stripes = b;
        }
        if let Some(b) = p.dots {
            it.dots = b;
        }
        self.dirty = true;
        true
    }

    /// `restoreOrnament(it)`: put a removed ornament back (it keeps its id; the id counter never falls behind it).
    pub fn restore_ornament(&mut self, it: Ornament) {
        self.next_id = self.next_id.max(it.id.saturating_add(1));
        self.ornaments.push(it);
        self.dirty = true;
    }

    /// `clearOrnaments()`.
    pub fn clear_ornaments(&mut self) {
        self.ornaments.clear();
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_and_ornament_use_the_js_names() {
        let spec: OrnamentSpec = serde_json::from_str(r#"{"type":"drum","color":"gold","band":true}"#).unwrap();
        assert_eq!(
            (spec.kind, spec.color.as_deref(), spec.band, spec.r),
            (OrnType::Drum, Some("gold"), true, None)
        );
        // an unknown or missing type is a bauble (`specType`)
        let odd: OrnamentSpec = serde_json::from_str(r#"{"type":"nonsense"}"#).unwrap();
        let none: OrnamentSpec = serde_json::from_str("{}").unwrap();
        assert_eq!((odd.kind, none.kind), (OrnType::Bauble, OrnType::Bauble));
        let it = Ornament {
            id: 3,
            kind: OrnType::Pine,
            color: "copper".into(),
            r: 0.0,
            local: [1.0, 2.0, 3.0],
            tier: Some(4),
            phi: 0.5,
            s: 0.6,
            rad: 3.2,
            band: false,
            stripes: false,
            dots: false,
        };
        let json = serde_json::to_string(&it).unwrap();
        assert!(json.contains(r#""type":"pine""#), "{json}");
        assert_eq!(serde_json::from_str::<Ornament>(&json).unwrap(), it);
        for (i, t) in OrnType::ALL.iter().enumerate() {
            assert_eq!(crate::consts::ORNAMENT_TYPES[i], t.name());
        }
    }

    #[test]
    fn new_core_is_auto_decorated_with_ids_from_one() {
        let core = Core::new(2026);
        assert_eq!(core.ornaments.len(), 64);
        assert_eq!(core.next_id, 65);
        assert!(core.ornaments.iter().enumerate().all(|(i, o)| o.id == i as u32 + 1));
        assert_eq!(Core::with_ornaments(2026, 0).ornaments.len(), 0);
        // the public `autoDecorate(0)` means 64 and keeps counting ids
        let mut c = Core::with_ornaments(2026, 5);
        c.auto_decorate(0);
        assert_eq!((c.ornaments.len(), c.ornaments[0].id), (64, 6));
    }

    #[test]
    fn reanchor_follows_a_messy_rebuild() {
        let mut core = Core::new(2026);
        let before: Vec<[f64; 3]> = core.ornaments.iter().map(|o| o.local).collect();
        core.set(crate::state::StatePatch {
            messy: Some(0.9),
            ..Default::default()
        });
        let after: Vec<[f64; 3]> = core.ornaments.iter().map(|o| o.local).collect();
        assert_ne!(before, after, "the ornaments move with the rebuilt tiers");
    }
}
