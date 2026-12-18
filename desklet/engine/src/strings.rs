//! Pre-strung decorations: tinsel garlands, light strings and icicles (`tree_xl.js:676-812`, `:1062-1079`).
//!
//! The string layout is built with `buildCloud` (and rebuilt whenever `messy` changes) from its own RNG stream
//! (`rng(SEED * 13 + 5)`), never the shared one. Drawing walks each garland's curve in screen space and writes
//! depth-tested cells through [`Core::dput`]. The bulb / tinsel / glint cell lists are what the per-frame twinkle
//! of Task 9 animates.

use crate::Core;
use crate::cloud::{NT, Tier, tier_p};
use crate::color::{hex, hex_const, norm_hex, tinsel_base, tone};
use crate::consts::{ASP, CA, COLS, CX, ROWS, SA, TAU};
use crate::jsmath::{Rng, clamp, cos, hash, hypot, js_max, js_min, js_round, mix3, pow, sin, to_int32};
use crate::state::{LightColors, LightMode, State};
use std::f64::consts::PI;

/// Blink pattern of a light string (the `patterns` list in `buildStrings`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    Chase,
    Twinkle,
    Pulse,
    Warm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringKind {
    Tinsel,
    Lights,
}

/// One pre-strung garland (`strings[]`): a tinsel swag or a light string around tier `k`.
#[derive(Clone, Debug)]
pub struct StringDef {
    pub kind: StringKind,
    pub k: usize,
    pub s0: f64,
    pub sag: f64,
    pub n_sw: f64,
    pub phase: f64,
    pub wob: f64,
    /// Tinsel colour (`classic` look); unused for lights.
    pub col: [f64; 3],
    /// Light pattern (lights only).
    pub pattern: Pattern,
    pub spacing: f64,
    /// Bulb positions in tree-local coordinates (lights only).
    pub bulbs: Vec<[f64; 3]>,
}

/// One icicle hanging from a branch tip (`icicleDefs[]`).
#[derive(Clone, Debug)]
pub struct IcicleDef {
    pub p: [f64; 3],
    pub len: i32,
    pub id: i32,
}

/// A drawn light bulb (`bulbs[]`).
#[derive(Clone, Debug, PartialEq)]
pub struct Bulb {
    pub i: usize,
    /// Depth as stored in the f32 `dz` buffer.
    pub dep: f32,
    pub x: i32,
    pub y: i32,
    pub sid: i32,
    pub idx: usize,
    pub pattern: Pattern,
    pub ph: f64,
    pub sp: i32,
}

/// A drawn tinsel cell (`tinselCells[]`).
#[derive(Clone, Debug, PartialEq)]
pub struct TinselCell {
    pub i: usize,
    pub dep: f32,
    pub ph: f64,
    pub base: [f64; 3],
    pub ch: u16,
    pub pos: usize,
    pub fringe: bool,
}

/// A glinting cell (`glintCells[]`); `ice` marks an icicle top.
#[derive(Clone, Debug, PartialEq)]
pub struct Glint {
    pub i: usize,
    pub ph: f64,
    pub ice: bool,
}

/// `envelope(T, phi, s, out)`: the tier's silhouette point at angle `phi` and slant fraction `s` (x, y, z).
fn envelope(t: &Tier, phi: f64, s: f64) -> [f64; 3] {
    let r = t.rr * (0.06 + 0.94 * pow(s, 1.6)) * (1.0 + 0.12 * s * s) + 0.5 * s + 0.35;
    [
        r * cos(phi),
        t.y_a + t.drop * (0.72 * s + 0.28 * s * s * s) + 1.0 * pow(s, 4.0),
        r * sin(phi),
    ]
}

/// `curveFn(st)`: the garland as a curve `u in [0, 1]` around its tier, rotated by `yaw`. Holds copies of the
/// tier numbers it needs so it does not borrow the Core.
pub struct Curve {
    tier: Tier,
    s0: f64,
    sag: f64,
    n_sw: f64,
    phase: f64,
    wob: f64,
}

impl Curve {
    fn new(st: &StringDef, t: &Tier) -> Curve {
        Curve {
            tier: Tier {
                bv: Vec::new(),
                ..t.clone()
            },
            s0: st.s0,
            sag: st.sag,
            n_sw: st.n_sw,
            phase: st.phase,
            wob: st.wob,
        }
    }

    pub fn eval(&self, u: f64, yaw: f64) -> [f64; 3] {
        let phi = u * TAU + self.phase;
        let f = (u * self.n_sw) % 1.0;
        let s = self.s0 + self.sag * sin(PI * f) * (1.0 + self.wob * 0.35 * sin(u * 37.0 + self.phase * 3.0));
        let out = envelope(&self.tier, phi, js_min(1.0, s));
        let (cs, sn) = (cos(yaw), sin(yaw));
        let (x, z) = (out[0] * 1.03, out[2] * 1.03);
        [x * cs - z * sn, out[1], x * sn + z * cs]
    }
}

/// `buildStrings()`: the tinsel swags and light strings of every tier, and the icicle defs. Depends only on the
/// seed, `messy` and the tiers (rebuilt together with the cloud).
pub fn build_strings(seed: u32, messy: f64, tiers: &[Tier]) -> (Vec<StringDef>, Vec<IcicleDef>) {
    let mut rs = Rng::new(seed as f64 * 13.0 + 5.0);
    let mut strings = Vec::new();
    let patterns = [
        Pattern::Chase,
        Pattern::Twinkle,
        Pattern::Pulse,
        Pattern::Chase,
        Pattern::Warm,
        Pattern::Twinkle,
        Pattern::Pulse,
        Pattern::Chase,
        Pattern::Twinkle,
        Pattern::Warm,
        Pattern::Chase,
    ];
    let gold = hex("#ffd45a");
    let silver = hex("#dfe6f2");
    for (k, t) in tiers.iter().enumerate().take(NT) {
        let irr = messy;
        let a = rs.next();
        let b = rs.next();
        let c = rs.next();
        let d = rs.next();
        if k >= 1 && k % 2 == 1 {
            strings.push(StringDef {
                kind: StringKind::Tinsel,
                k,
                s0: 0.50,
                sag: 0.30 * (1.0 + (a - 0.5) * irr),
                n_sw: js_max(3.0, js_round(t.rr * 0.55)),
                phase: b * TAU,
                col: if k % 4 == 1 { gold } else { silver },
                wob: irr,
                pattern: Pattern::Chase,
                spacing: 0.0,
                bulbs: Vec::new(),
            });
        }
        let pattern = patterns[k];
        let mut st = StringDef {
            kind: StringKind::Lights,
            k,
            s0: 0.70,
            sag: 0.22 * (1.0 + (c - 0.5) * irr),
            n_sw: js_max(2.0, js_round(t.rr * 0.45)),
            phase: d * TAU,
            wob: irr,
            col: [0.0; 3],
            pattern,
            spacing: if pattern == Pattern::Warm { 2.0 } else { 3.0 },
            bulbs: Vec::new(),
        };
        let curve = Curve::new(&st, t);
        let mut acc = 0.0;
        let mut prev: Option<[f64; 3]> = None;
        let mut bulbs = Vec::new();
        for n in 0..=3000 {
            let p = curve.eval(n as f64 / 3000.0, 0.0);
            if let Some(q) = prev {
                acc += hypot(&[p[0] - q[0], p[1] - q[1], p[2] - q[2]]);
            }
            if prev.is_none() || acc >= st.spacing {
                bulbs.push([p[0], p[1] + 0.45, p[2]]);
                acc = 0.0;
            }
            prev = Some(p);
        }
        st.bulbs = bulbs;
        strings.push(st);
    }
    let sd = to_int32(seed as f64);
    let mut icicles = Vec::new();
    let mut pt = [0.0f64; 8];
    for t in tiers {
        for j in 0..t.n_b {
            if hash(t.k as i32, j as i32, 41, sd) > 0.33 {
                continue;
            }
            let phi = ((j as f64 - t.off) / t.n_b as f64) * TAU;
            tier_p(t, phi, 1.0, &mut pt);
            let sm = pt[5];
            tier_p(t, phi, sm, &mut pt);
            icicles.push(IcicleDef {
                p: [pt[0], pt[1] + 0.3, pt[2]],
                len: 1 + (hash(t.k as i32, j as i32, 42, 1) * 3.0).floor() as i32,
                id: t.k as i32 * 100 + j as i32,
            });
        }
    }
    (strings, icicles)
}

/// `ropeGlyph(f, m)`: the glyph of a rope cell from the curve's sub-cell offset `f` and screen slope `m`.
fn rope_glyph(f: f64, m: f64) -> u8 {
    if m > 0.9 {
        return b'\\';
    }
    if m < -0.9 {
        return b'/';
    }
    if m > 0.45 {
        return if f < 0.5 { b'\\' } else { b'.' };
    }
    if m < -0.45 {
        return if f < 0.5 { b'/' } else { b',' };
    }
    if f < 0.28 {
        b'\''
    } else if f < 0.55 {
        b'-'
    } else if f < 0.8 {
        b'.'
    } else {
        b'_'
    }
}

/// `traceCurve(fn, steps, yaw, visit)`: sample the curve and call `visit(i, x, y, f, m, dep, step)` for every new
/// on-screen cell (`f` = sub-cell row offset, `m` = screen slope).
pub fn trace_curve(
    curve: impl Fn(f64, f64) -> [f64; 3],
    steps: usize,
    yaw: f64,
    mut visit: impl FnMut(usize, i32, i32, f64, f64, f64, usize),
) {
    let ca = *CA;
    let sa = *SA;
    let mut last: i64 = -1;
    let mut prev: Option<[f64; 2]> = None;
    for n in 0..=steps {
        let p = curve(n as f64 / steps as f64, yaw);
        let col = CX + p[0] * ASP;
        let row = p[1] * ca + p[2] * sa;
        let dep = p[2] * ca - p[1] * sa;
        let (fx, fy) = (col.floor(), row.floor());
        if fx < 0.0 || fy < 0.0 || fx >= COLS as f64 || fy >= ROWS as f64 {
            prev = None;
            continue;
        }
        let (ix, iy) = (fx as i32, fy as i32);
        let i = iy as usize * COLS + ix as usize;
        if i as i64 != last {
            let m = match prev {
                Some(q) => {
                    let dx = col - q[0];
                    (row - q[1]) / if dx == 0.0 || dx.is_nan() { 1e-3 } else { dx }
                }
                None => 0.0,
            };
            visit(i, ix, iy, row - fy, m, dep, n);
            last = i as i64;
        }
        prev = Some([col, row]);
    }
}

/// `TW_LAYERS[width]` for width 2..=5: `[row offset, probability]` pairs.
pub(crate) const TW_LAYERS: [&[(i32, f64)]; 4] = [
    &[(1, 1.0), (-1, 0.5), (2, 0.45)],
    &[(1, 1.0), (2, 0.85), (-1, 0.8), (3, 0.35)],
    &[(1, 1.0), (2, 0.95), (3, 0.7), (-1, 0.95), (-2, 0.35)],
    &[(1, 1.0), (2, 1.0), (3, 0.85), (4, 0.5), (-1, 1.0), (-2, 0.6)],
];

/// `TW_GLYPHS[d]`: fringe glyph sets by row offset (`3` is shared by every offset >= 3, `-2` by <= -2).
pub(crate) fn tw_glyphs(d: i32) -> &'static [u8] {
    match d {
        1 => b"|!|;",
        2 => b"|:!'",
        3 => b":'.,",
        -1 => b"*'+`",
        _ => b".'`",
    }
}

/// `BULB_COLS`: the multicolour bulb palette (used by the frame's light animation).
pub const BULB_COLS: [[f64; 3]; 6] = [
    hex_const("#ff3b3b"),
    hex_const("#ffcf3a"),
    hex_const("#3bd16f"),
    hex_const("#3aa8ff"),
    hex_const("#ff5fd2"),
    hex_const("#ff8a2a"),
];
/// `WARM`: the warm-white bulb colour.
pub const WARM: [f64; 3] = hex_const("#ffd9a0");

/// `TINSEL_COLS`: the named tinsel presets.
const TINSEL_COLS: [(&str, [f64; 3]); 4] = [
    ("gold", hex_const("#ffd45a")),
    ("silver", hex_const("#dfe6f2")),
    ("red", hex_const("#ff4d5e")),
    ("green", hex_const("#6be38f")),
];

pub(crate) fn tinsel_preset(name: &str) -> Option<[f64; 3]> {
    TINSEL_COLS.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
}

/// `tinselSpec(color)`: a preset name, the custom colour, or a normalised hex string (default `gold`).
pub(crate) fn tinsel_spec(color: &str, state: &State) -> String {
    if color == "custom" {
        return state.tinsel_color.clone();
    }
    if tinsel_preset(color).is_some() {
        return color.to_string();
    }
    norm_hex(color).unwrap_or_else(|| "gold".to_string())
}

/// `tinselRGB(color)`: the colour of a tinsel preset / custom / hex spec.
pub fn tinsel_rgb(color: &str, state: &State) -> [f64; 3] {
    let sp = tinsel_spec(color, state);
    tinsel_preset(&sp).unwrap_or_else(|| tinsel_base(&sp))
}

/// `bulbColor(b)`: the colour of light `idx` on string `sid` with blink `pattern` under the current light settings.
pub fn bulb_color(state: &State, idx: usize, sid: i32, pattern: Pattern) -> [f64; 3] {
    match state.light_colors {
        LightColors::Warm => WARM,
        LightColors::Ice => {
            if idx.is_multiple_of(3) {
                [1.0, 1.0, 1.0]
            } else {
                hex("#8fd3ff")
            }
        }
        LightColors::Gold => {
            if idx % 2 == 1 {
                hex("#ffc94a")
            } else {
                hex("#ffe9b0")
            }
        }
        LightColors::Multi => {
            if pattern == Pattern::Warm && state.light_mode == LightMode::Mixed {
                WARM
            } else {
                BULB_COLS[(idx as i64 + sid as i64).rem_euclid(BULB_COLS.len() as i64) as usize]
            }
        }
    }
}

impl Core {
    /// `dput(x, y, depth, c, col, bold, tol, own)`: depth-tested `put` for decorations. A cell is written only if
    /// the tree behind it is not much nearer (`zb`) and no decoration of the same or a higher kind is nearer.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dput(
        &mut self,
        x: f64,
        y: f64,
        depth: f64,
        c: u16,
        col: [f64; 3],
        bold: bool,
        tol: Option<f64>,
        own: Option<i32>,
    ) -> Option<usize> {
        let (x, y) = (x.floor(), y.floor());
        if x < 0.0 || y < 0.0 || x >= COLS as f64 || y >= ROWS as f64 {
            return None;
        }
        let i = y as usize * COLS + x as usize;
        if self.zb[i] as f64 > depth + tol.unwrap_or(1.2) {
            return None;
        }
        if self.dz[i] as f64 > depth + 0.05 && self.dkind[i] >= self.cur_kind {
            return None;
        }
        self.dz[i] = depth as f32;
        self.dkind[i] = self.cur_kind;
        self.owner[i] = own.unwrap_or(-1);
        self.put(x, y, c, col, Some(7), bold);
        Some(i)
    }

    /// `tinselAlong(fn, steps, yaw, key, col, tol, bold, width)`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn tinsel_along(
        &mut self,
        curve: impl Fn(f64, f64) -> [f64; 3],
        steps: usize,
        yaw: f64,
        key: i32,
        col: [f64; 3],
        tol: f64,
        bold: bool,
        width: u8,
    ) {
        let width = clamp(if width == 0 { 1.0 } else { width as f64 }, 1.0, 5.0) as usize;
        let mut n = 0usize;
        trace_curve(curve, steps, yaw, |i, x, y, f, m, dep, step| {
            if dep < -3.0 {
                return;
            }
            let (step, h) = (step as i32, |a: i32, b: i32, c: i32, d: i32| hash(a, b, c, d));
            let g = rope_glyph(f, m);
            let ch = if matches!(g, b'-' | b'.' | b'\'' | b'_') {
                b'~'
            } else {
                g
            };
            let lit = {
                let l = self.lit[i] as f64;
                if l == 0.0 || l.is_nan() { 0.3 } else { l }
            };
            let lt = if bold {
                clamp(0.75 + 0.35 * lit + 0.25 * h(step, key, 9, 9), 0.0, 1.25)
            } else {
                clamp(0.35 + 0.65 * lit + 0.25 * h(step, key, 9, 9), 0.0, 1.2)
            };
            let c = tone(mix3([col[0] * 0.25, col[1] * 0.2, col[2] * 0.15], col, lt));
            let Some(id) = self.dput(x as f64, y as f64, dep, ch as u16, c, lt > 0.6, Some(tol), None) else {
                return;
            };
            self.tinsel_cells.push(TinselCell {
                i: id,
                dep: self.dz[id],
                ph: h(step, key, 4, 4),
                base: c,
                ch: self.sch[id],
                pos: n,
                fringe: false,
            });
            n += 1;
            if width == 1 {
                if (bold || h(step, key, 5, 1) < 0.55) && ((y + 1) as usize) < ROWS {
                    let fc = tone(mix3(c, [0.0, 0.0, 0.0], if bold { 0.3 } else { 0.45 }));
                    let g2 = if h(step, key, 6, 1) < 0.5 { b'\'' } else { b',' };
                    if let Some(j) = self.dput(
                        x as f64,
                        (y + 1) as f64,
                        dep - 0.1,
                        g2 as u16,
                        fc,
                        false,
                        Some(tol - 0.4),
                        None,
                    ) {
                        self.tinsel_cells.push(TinselCell {
                            i: j,
                            dep: self.dz[j],
                            ph: h(step, key, 7, 4),
                            base: fc,
                            ch: self.sch[j],
                            pos: n,
                            fringe: true,
                        });
                    }
                }
            } else {
                for &(d, p) in TW_LAYERS[width - 2] {
                    if h(step, key, 20 + d, 3) >= p {
                        continue;
                    }
                    let yy = y + d;
                    if yy < 0 || yy >= ROWS as i32 {
                        continue;
                    }
                    let xx = x + if d.abs() >= 2 {
                        js_round((h(step, key, 30 + d, 5) - 0.5) * 1.6) as i32
                    } else {
                        0
                    };
                    let set = tw_glyphs(if d > 0 { d.min(3) } else { d.max(-2) });
                    let hv = h(step, key, 40 + d, 7);
                    let hb = h(step, key, 50 + d, 9);
                    let g2 = set[(hv * set.len() as f64).floor() as usize];
                    let fc = if d > 0 {
                        // hanging strands darken with length
                        tone(mix3(
                            c,
                            [0.0, 0.0, 0.0],
                            clamp(0.02 + 0.11 * d as f64 - 0.1 * hb, 0.0, 0.7),
                        ))
                    } else {
                        // tips above catch the light
                        tone(mix3(
                            c,
                            [1.0, 0.98, 0.9],
                            if g2 == b'*' || g2 == b'+' { 0.45 } else { 0.15 * hb },
                        ))
                    };
                    if let Some(j) = self.dput(
                        xx as f64,
                        yy as f64,
                        dep - 0.1 * d.abs() as f64,
                        g2 as u16,
                        fc,
                        d.abs() == 1 || g2 == b'*',
                        Some(tol + 0.6),
                        None,
                    ) {
                        self.tinsel_cells.push(TinselCell {
                            i: j,
                            dep: self.dz[j],
                            ph: h(step, key, 60 + d, 4),
                            base: fc,
                            ch: self.sch[j],
                            pos: n,
                            fringe: true,
                        });
                    }
                }
            }
        });
    }

    /// `lightsAlong(fn, steps, yaw, bulbsLocal, sid, pattern, tol)`: the wire, then the bulbs on it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn lights_along(
        &mut self,
        curve: impl Fn(f64, f64) -> [f64; 3],
        steps: usize,
        yaw: f64,
        bulbs_local: &[[f64; 3]],
        sid: i32,
        pattern: Pattern,
        tol: f64,
    ) {
        trace_curve(curve, steps, yaw, |_i, x, y, f, m, dep, _| {
            if dep < -3.0 {
                return;
            }
            self.dput(
                x as f64,
                y as f64,
                dep,
                rope_glyph(f, m) as u16,
                [0.13, 0.17, 0.13],
                false,
                Some(tol),
                None,
            );
        });
        let (cs, sn) = (cos(yaw), sin(yaw));
        let (ca, sa) = (*CA, *SA);
        for (idx, p) in bulbs_local.iter().enumerate() {
            let x = p[0] * cs - p[2] * sn;
            let z = p[0] * sn + p[2] * cs;
            let y = p[1];
            let col = CX + x * ASP;
            let row = y * ca + z * sa;
            let dep = z * ca - y * sa;
            if dep < -2.0 {
                continue;
            }
            let Some(i) = self.dput(
                col,
                row,
                dep + 0.3,
                b'o' as u16,
                [0.2, 0.2, 0.2],
                false,
                Some(tol + 0.2),
                None,
            ) else {
                continue;
            };
            let idx_i = idx as i32;
            self.bulbs.push(Bulb {
                i,
                dep: self.dz[i],
                x: col.floor() as i32,
                y: row.floor() as i32,
                sid,
                idx,
                pattern,
                ph: hash(sid, idx_i, 1, 2),
                sp: 1 + (hash(sid, idx_i, 3, 4) * 3.0).floor() as i32,
            });
        }
    }

    /// `drawStrings(yaw)`: the pre-strung tinsel (if `state.tinsel`) and light strings (if `state.strung`).
    pub(crate) fn draw_strings(&mut self, yaw: f64) {
        let strings = std::mem::take(&mut self.strings);
        for st in &strings {
            let t = &self.tiers[st.k];
            let curve = Curve::new(st, t);
            let steps = (TAU * t.rr * ASP * 3.2).ceil() as usize;
            let f = |u: f64, y: f64| curve.eval(u, y);
            match st.kind {
                StringKind::Tinsel => {
                    if self.state.tinsel {
                        let col = if self.state.prehung_color == "classic" {
                            st.col
                        } else {
                            tinsel_rgb(&self.state.prehung_color, &self.state)
                        };
                        let width = self.state.tinsel_width;
                        self.tinsel_along(f, steps, yaw, st.k as i32, col, 1.6, false, width);
                    }
                }
                StringKind::Lights => {
                    if self.state.strung {
                        self.lights_along(f, steps, yaw, &st.bulbs, st.k as i32, st.pattern, 1.4);
                    }
                }
            }
        }
        self.strings = strings;
    }

    /// `drawIcicles(yaw)`.
    pub(crate) fn draw_icicles(&mut self, yaw: f64) {
        if !self.state.icicles {
            return;
        }
        let (c, s) = (cos(yaw), sin(yaw));
        let (ca, sa) = (*CA, *SA);
        let defs = std::mem::take(&mut self.icicle_defs);
        for d in &defs {
            let x = d.p[0] * c - d.p[2] * s;
            let z = d.p[0] * s + d.p[2] * c;
            let y = d.p[1];
            let col = CX + x * ASP;
            let row = y * ca + z * sa;
            let dep = z * ca - y * sa;
            if dep < 0.0 || row < 0.0 || row >= (ROWS - 1) as f64 {
                continue;
            }
            // `zb[i0]` of an index off the buffer is `undefined` in the JS: the comparison is false
            let i0 = row.floor() as i64 * COLS as i64 + col.floor() as i64;
            if (0..self.zb.len() as i64).contains(&i0) && self.zb[i0 as usize] as f64 > dep + 1.5 {
                continue;
            }
            for j in 1..=d.len {
                let t = j as f64 / (d.len as f64 + 0.5);
                let ch = if j == d.len {
                    if d.len > 1 { b'\'' as u16 } else { 0xA6 }
                } else {
                    b'|' as u16
                };
                let id = self.dput(
                    col,
                    row + j as f64,
                    dep + 0.2,
                    ch,
                    mix3([0.88, 0.96, 1.0], [0.35, 0.50, 0.75], t),
                    j == 1,
                    Some(50.0),
                    None,
                );
                if let (Some(id), 1) = (id, j) {
                    self.glint_cells.push(Glint {
                        i: id,
                        ph: hash(d.id, 43, 1, 1),
                        ice: true,
                    });
                }
            }
        }
        self.icicle_defs = defs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tinsel_rgb_resolves_presets_custom_hex_and_junk() {
        let mut st = State::default();
        assert_eq!(tinsel_rgb("gold", &st), hex("#ffd45a"));
        assert_eq!(tinsel_rgb("green", &st), hex("#6be38f"));
        // 'custom' is the state's custom colour, '#rgb' shorthand and no-hash hex normalise, junk falls back to gold
        st.tinsel_color = "#4fc3ff".to_string();
        assert_eq!(tinsel_rgb("custom", &st), tinsel_base("#4fc3ff"));
        assert_eq!(tinsel_rgb("F80", &st), tinsel_base("#ff8800"));
        assert_eq!(tinsel_rgb("not a colour", &st), hex("#ffd45a"));
        // a dark pick is lifted to gunmetal
        let k = tinsel_rgb("#000000", &st);
        assert!(k[0] > 0.3 && k[0] == k[1]);
    }

    #[test]
    fn put_floors_bounds_checks_and_keeps_the_layer_unless_given() {
        let mut core = Core::new(2026);
        core.layer[5 * COLS + 7] = 3;
        let i = core.put(7.9, 5.2, b'x' as u16, [1.0, 0.0, 0.0], None, true);
        assert_eq!(i, Some(5 * COLS + 7));
        assert_eq!(core.sch[5 * COLS + 7], b'x' as u16);
        assert_eq!(core.sfg[5 * COLS + 7], 0xff0000 | crate::compose::BOLD);
        assert_eq!(core.layer[5 * COLS + 7], 3, "ly == null leaves the layer");
        core.put(7.0, 5.0, b'y' as u16, [0.0; 3], Some(7), false);
        assert_eq!(core.layer[5 * COLS + 7], 7);
        assert_eq!(core.put(-0.5, 0.0, 0, [0.0; 3], None, false), None);
        assert_eq!(core.put(0.0, ROWS as f64, 0, [0.0; 3], None, false), None);
        assert_eq!(core.put(COLS as f64, 0.0, 0, [0.0; 3], None, false), None);
    }

    #[test]
    fn strings_layout_has_a_tinsel_swag_on_odd_tiers_and_lights_on_every_tier() {
        let core = Core::new(2026);
        let tinsel = core.strings.iter().filter(|s| s.kind == StringKind::Tinsel).count();
        let lights = core.strings.iter().filter(|s| s.kind == StringKind::Lights).count();
        assert_eq!((tinsel, lights), (5, NT));
        assert!(
            core.strings
                .iter()
                .all(|s| s.kind == StringKind::Tinsel || !s.bulbs.is_empty())
        );
    }

    #[test]
    fn compose_records_bulbs_tinsel_and_icicle_glints() {
        // no ornaments: their glints would also land in `glint_cells`
        let mut core = Core::with_ornaments(2026, 0);
        core.ensure(0.0);
        assert!(!core.bulbs.is_empty() && !core.tinsel_cells.is_empty() && !core.glint_cells.is_empty());
        // every surviving record still owns its cell
        assert!(core.bulbs.iter().all(|b| core.dkind[b.i] == 1 && core.dz[b.i] == b.dep));
        core.set(crate::state::StatePatch {
            strung: Some(false),
            tinsel: Some(false),
            icicles: Some(false),
            ..Default::default()
        });
        core.ensure(0.0);
        assert!(core.bulbs.is_empty() && core.tinsel_cells.is_empty() && core.glint_cells.is_empty());
    }
}
