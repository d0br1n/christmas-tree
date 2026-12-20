//! Per-view composition of the static grid: the tree renderer, the star topper and `compose` / `ensure`
//! (`tree_xl.js:531-675`, `:1078-1146`).
//!
//! JS stores into typed arrays: `Float32Array` values are narrowed to f32 where the JS stores them and widened
//! again when read; everything else is f64. The pre-strung strings and icicles are drawn by [`crate::strings`];
//! user strands are drawn by [`crate::strands`]; ornaments are drawn by [`crate::ornaments`].

use std::f64::consts::PI;

use crate::background::blur_field;
use crate::color::{hex, lum, pack, palette, tone};
use crate::consts::{ASP, CA, COLS, CX, FOL_PAL, KEY, LKEY, LRIM, N, RIM, ROWS, SA, SNOW_PAL, VIEW};
use crate::jsmath::{atan2, clamp, cos, hash, hypot, js_max, js_min, mix3, norm3, pow, sin, smooth, to_int32};
use crate::{Core, GridRef};

/// Wall-clock time per phase of `compose`, summed (feature `phase-timers`, for profiling).
#[cfg(feature = "phase-timers")]
pub mod phase {
    use std::cell::RefCell;
    use std::time::Instant;

    pub const NAMES: [&str; 14] = [
        "copy",
        "render_tree",
        "strings",
        "strands",
        "ornaments",
        "icicles",
        "rest",
        "rt:shadow",
        "rt:project",
        "rt:shade",
        "rt:occlusion",
        "rt:cells",
        "frame:ensure",
        "frame:draw",
    ];
    thread_local!(static MS: RefCell<[f64; 14]> = const { RefCell::new([0.0; 14]) });

    /// Add the time since `*t` to phase `i` and restart `*t`.
    pub fn mark(i: usize, t: &mut Instant) {
        let n = Instant::now();
        MS.with(|p| p.borrow_mut()[i] += (n - *t).as_secs_f64() * 1e3);
        *t = n;
    }
    /// The sums so far (ms), and reset them.
    pub fn take() -> [f64; 14] {
        MS.with(|p| std::mem::take(&mut *p.borrow_mut()))
    }
}

/// `phase!(i, t)`: [`phase::mark`] when profiling, nothing otherwise.
macro_rules! phase {
    ($i:expr, $t:ident) => {
        #[cfg(feature = "phase-timers")]
        phase::mark($i, &mut $t);
    };
}

/// `RAMP`: glyph ramp per brightness band, four glyphs each (picked by a texture hash).
const RAMP: [&[u8; 4]; 8] = [b" .  ", b".,.'", b":;:,", b"=+-=", b"*+x*", b"%&%x", b"#W#%", b"@#@W"];

/// The bold flag in a packed foreground colour (bit 24).
pub const BOLD: u32 = 0x100_0000;

/// `dirGlyph(a)`: the line glyph closest to screen angle `a` (modulo pi).
pub fn dir_glyph(a: f64) -> u8 {
    let d = ((a % PI) + PI) % PI * 180.0 / PI;
    // written as in the JS: a NaN angle fails every test and lands on '/'
    #[allow(clippy::manual_range_contains)]
    if d < 22.5 || d >= 157.5 {
        b'-'
    } else if d < 67.5 {
        b'\\'
    } else if d < 112.5 {
        b'|'
    } else {
        b'/'
    }
}

/// `scrAngle(dx, dy, dz)`: screen-space angle of a tree-space direction.
pub fn scr_angle(dx: f64, dy: f64, dz: f64) -> f64 {
    atan2(dy * *CA + dz * *SA, dx)
}

/// The full `shadeSphere(n, base, gloss)` result: lit colour `c` plus the `diff`use, `spec`ular and `rim` terms.
#[derive(Clone, Copy, Debug)]
pub struct Shade {
    pub c: [f64; 3],
    pub diff: f64,
    pub spec: f64,
    pub rim: f64,
}

/// `shadeSphere(n, base, gloss)`: lit colour of a surface with normal `n` (key + spec + rim + fresnel env).
pub fn shade_sphere_full(n: [f64; 3], base: [f64; 3], gloss: f64) -> Shade {
    let (lkey, lrim, view) = (*LKEY, *LRIM, *VIEW);
    let diff = js_max(0.0, n[0] * lkey[0] + n[1] * lkey[1] + n[2] * lkey[2]);
    let hv = norm3([lkey[0] + view[0], lkey[1] + view[1], lkey[2] + view[2]]);
    let spec = pow(js_max(0.0, n[0] * hv[0] + n[1] * hv[1] + n[2] * hv[2]), gloss);
    let rim = pow(js_max(0.0, n[0] * lrim[0] + n[1] * lrim[1] + n[2] * lrim[2]), 2.0);
    let fres = pow(1.0 - js_max(0.0, n[2]), 2.2);
    let ry = 2.0 * n[1] * n[2];
    let env = if ry < -0.25 {
        [0.10, 0.14, 0.32]
    } else if ry > 0.3 {
        [0.55, 0.62, 0.85]
    } else {
        [0.10, 0.32, 0.16]
    };
    Shade {
        c: [
            base[0] * (0.10 + 1.05 * diff) + KEY[0] * spec * 1.5 + RIM[0] * rim * 0.55 + env[0] * fres * 0.55,
            base[1] * (0.10 + 1.05 * diff) + KEY[1] * spec * 1.5 + RIM[1] * rim * 0.55 + env[1] * fres * 0.55,
            base[2] * (0.10 + 1.05 * diff) + KEY[2] * spec * 1.5 + RIM[2] * rim * 0.65 + env[2] * fres * 0.55,
        ],
        diff,
        spec,
        rim,
    }
}

/// `shadeSphere(n, base, gloss).c`.
pub fn shade_sphere(n: [f64; 3], base: [f64; 3], gloss: f64) -> [f64; 3] {
    shade_sphere_full(n, base, gloss).c
}

/// One cell of the star topper template (`starTpl[n]`).
#[derive(Clone, Debug, PartialEq)]
pub struct StarCell {
    pub i: usize,
    pub ch: u16,
    /// Packed foreground with the bold flag (bit 24).
    pub fg: u32,
    /// Packed background, or -1 for none.
    pub bg: i32,
    /// Unpacked foreground colour (for the frame's twinkle).
    pub base: [f64; 3],
}

pub(crate) const STAR_CX: f64 = CX + 0.5;
pub(crate) const STAR_CY: f64 = 7.0;
pub(crate) const STAR_R: f64 = 6.0;
const STAR_RI: f64 = 0.42;

/// `buildTopper()`: the star that always faces the viewer, as a list of cells.
pub fn build_star_template() -> Vec<StarCell> {
    let mut v = [[0.0f64; 2]; 10];
    for (m, vm) in v.iter_mut().enumerate() {
        let a = -PI / 2.0 + m as f64 * PI / 5.0;
        let rr = if m % 2 == 1 { STAR_R * STAR_RI } else { STAR_R };
        *vm = [cos(a) * rr, sin(a) * rr];
    }
    let facet_normal = |m: usize| {
        let (b, c) = (v[m], v[(m + 1) % 10]);
        let a3 = [0.0, 0.0, 2.2];
        let b3 = [b[0], b[1], 0.0];
        let c3 = [c[0], c[1], 0.0];
        let u = [b3[0] - a3[0], b3[1] - a3[1], b3[2] - a3[2]];
        let w = [c3[0] - a3[0], c3[1] - a3[1], c3[2] - a3[2]];
        let mut n = [
            u[1] * w[2] - u[2] * w[1],
            u[2] * w[0] - u[0] * w[2],
            u[0] * w[1] - u[1] * w[0],
        ];
        if n[2] < 0.0 {
            n = [-n[0], -n[1], -n[2]];
        }
        norm3(n)
    };
    let in_tri = |p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        let d1 = (p[0] - b[0]) * (a[1] - b[1]) - (a[0] - b[0]) * (p[1] - b[1]);
        let d2 = (p[0] - c[0]) * (b[1] - c[1]) - (b[0] - c[0]) * (p[1] - c[1]);
        let d3 = (p[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (p[1] - a[1]);
        !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
    };
    let seg_dist = |p: [f64; 2], b: [f64; 2]| {
        let t = clamp((p[0] * b[0] + p[1] * b[1]) / (b[0] * b[0] + b[1] * b[1]), 0.0, 1.0);
        (hypot(&[p[0] - b[0] * t, p[1] - b[1] * t]), t)
    };
    let gold = hex("#f5b52e");
    let mut out = Vec::new();
    let y0 = (STAR_CY - STAR_R - 1.0).floor() as i32;
    let mut y = y0;
    while y as f64 <= STAR_CY + STAR_R + 1.0 {
        let mut x = (STAR_CX - STAR_R * ASP - 2.0).floor() as i32;
        while x as f64 <= STAR_CX + STAR_R * ASP + 2.0 {
            let (xf, yf) = (x as f64, y as f64);
            let mut cov = 0u32;
            let mut fc = [0u32; 10];
            for sy in 0..4 {
                for sx in 0..4 {
                    let p = [
                        ((xf + (sx as f64 + 0.5) / 4.0) - STAR_CX) / ASP,
                        (yf + (sy as f64 + 0.5) / 4.0) - STAR_CY,
                    ];
                    for m in 0..10 {
                        if in_tri(p, [0.0, 0.0], v[m], v[(m + 1) % 10]) {
                            cov += 1;
                            fc[m] += 1;
                            break;
                        }
                    }
                }
            }
            if cov >= 3 {
                let cov = cov as f64 / 16.0;
                let mut m = 0;
                for q in 1..10 {
                    if fc[q] > fc[m] {
                        m = q;
                    }
                }
                let sh = shade_sphere(facet_normal(m), gold, 10.0);
                let c = [sh[0] * 1.2 + 0.08, sh[1] * 1.1 + 0.05, sh[2] * 0.75];
                let l = clamp(lum(c), 0.0, 1.0);
                let p = [((xf + 0.5) - STAR_CX) / ASP, (yf + 0.5) - STAR_CY];
                let (mut rd, mut rm, mut rt) = (9.0, 0usize, 0.0);
                for (q, vq) in v.iter().enumerate() {
                    let (d, t) = seg_dist(p, *vq);
                    if d < rd {
                        rd = d;
                        rm = q;
                        rt = t;
                    }
                }
                let (ch, fg, bg, bold);
                if hypot(&[p[0], p[1]]) < 0.55 {
                    ch = b'*';
                    fg = [1.0, 1.0, 0.95];
                    bg = pack([0.95, 0.78, 0.4]) as i32;
                    bold = true;
                } else if cov < 0.6 {
                    let (e0, e1) = (v[m], v[(m + 1) % 10]);
                    let mut g = dir_glyph(atan2(e1[1] - e0[1], e1[0] - e0[0]));
                    if g == b'-' {
                        g = if p[1] > 0.0 { b'_' } else { b'-' };
                    }
                    ch = g;
                    fg = tone([c[0] * 1.2, c[1] * 1.15, c[2]]);
                    bg = -1;
                    bold = true;
                } else if rd < 0.32 && rt > 0.12 && rt < 0.97 {
                    ch = dir_glyph(atan2(v[rm][1], v[rm][0]));
                    let tip = rm % 2 == 0;
                    fg = if tip { [1.0, 0.96, 0.78] } else { [0.45, 0.28, 0.06] };
                    bg = pack(tone([c[0] * 0.6, c[1] * 0.6, c[2] * 0.6])) as i32;
                    bold = tip;
                } else {
                    ch = if l > 0.72 {
                        b'#'
                    } else if l > 0.52 {
                        b'+'
                    } else if l > 0.32 {
                        b'='
                    } else {
                        b':'
                    };
                    fg = tone([c[0] * 1.15, c[1] * 1.12, c[2] * 1.05]);
                    bg = pack(tone([c[0] * 0.62, c[1] * 0.58, c[2] * 0.5])) as i32;
                    bold = l > 0.5;
                }
                if x >= 0 && y >= 0 && (x as usize) < COLS && (y as usize) < ROWS {
                    out.push(StarCell {
                        i: y as usize * COLS + x as usize,
                        ch: ch as u16,
                        fg: pack(fg) | if bold { BOLD } else { 0 },
                        bg,
                        base: fg,
                    });
                }
            }
            x += 1;
        }
        y += 1;
    }
    out
}

/// Per-cell scratch of `renderTree` (`FK`, `FV`, ... in the JS), kept between renders like the JS typed arrays.
pub struct RenderScratch {
    fk: Vec<u8>,
    fv: Vec<f32>,
    fd: Vec<f32>,
    fr: Vec<f32>,
    fa: Vec<f32>,
    focc: Vec<f32>,
    fsh: Vec<f32>,
    fup: Vec<f32>,
}

impl Default for RenderScratch {
    fn default() -> Self {
        RenderScratch {
            fk: vec![0; N],
            fv: vec![0.0; N],
            fd: vec![0.0; N],
            fr: vec![0.0; N],
            fa: vec![0.0; N],
            focc: vec![0.0; N],
            fsh: vec![0.0; N],
            fup: vec![0.0; N],
        }
    }
}

impl Core {
    /// `renderTree(yaw)`: z-buffer the cloud, light it, and write the foliage / trunk cells.
    fn render_tree(&mut self, yaw: f64) {
        let (c, s) = (cos(yaw), sin(yaw));
        let (ca, sa) = (*CA, *SA);
        let (lkey, lrim) = (*LKEY, *LRIM);
        #[cfg(feature = "phase-timers")]
        let mut tt = std::time::Instant::now();
        self.sm.splat_tree_shadow(&self.cloud, yaw);
        phase!(7, tt);
        self.zb.copy_from_slice(&self.bg.zb);
        self.sidx.fill(-1);
        self.occlusion.prep(yaw, &self.ornaments);
        let cl = &self.cloud;
        for n in 0..cl.ns {
            let x = cl.x[n] as f64 * c - cl.z[n] as f64 * s;
            let z = cl.x[n] as f64 * s + cl.z[n] as f64 * c;
            let y = cl.y[n] as f64;
            let fx = CX + x * ASP;
            let fy = y * ca + z * sa;
            if fx < 0.0 || fy < 0.0 || fx >= COLS as f64 || fy >= ROWS as f64 {
                continue;
            }
            let dep = z * ca - y * sa;
            let i = to_int32(fy) as usize * COLS + to_int32(fx) as usize;
            if dep > self.zb[i] as f64 {
                self.zb[i] = dep as f32;
                self.sidx[i] = n as i32;
            }
            self.occlusion.accumulate(i, fx, fy, dep);
        }
        phase!(8, tt);
        let sc = &mut self.scratch;
        sc.fk.fill(0);
        for i in 0..N {
            let n = self.sidx[i];
            if n < 0 {
                continue;
            }
            let n = n as usize;
            let x = cl.x[n] as f64 * c - cl.z[n] as f64 * s;
            let z = cl.x[n] as f64 * s + cl.z[n] as f64 * c;
            let y = cl.y[n] as f64;
            let nx = cl.nx[n] as f64 * c - cl.nz[n] as f64 * s;
            let nz = cl.nx[n] as f64 * s + cl.nz[n] as f64 * c;
            let ny = cl.ny[n] as f64;
            let diff = js_max(0.0, nx * lkey[0] + ny * lkey[1] + nz * lkey[2]);
            if cl.m[n] == 2 {
                let sh = self.sm.shadow_at(x, y, z, 0.8);
                let v = 0.16 + diff * (0.3 + 0.7 * sh) * 0.95;
                let col = tone(mix3([0.10, 0.06, 0.04], [0.85, 0.55, 0.30], v));
                let streak = hash(to_int32(((cl.phi[n] as f64 + yaw) * 14.0).floor()), 0, 1, 1);
                let lo = streak < 0.5;
                let ch = if v > 0.6 {
                    if lo { b'|' } else { b'#' }
                } else if v > 0.35 {
                    if lo { b'|' } else { b')' }
                } else if lo {
                    b':'
                } else {
                    b'|'
                };
                put_cell(
                    &mut self.sch,
                    &mut self.sfg,
                    &mut self.layer,
                    i,
                    ch as u16,
                    col,
                    5,
                    false,
                );
                self.sbg[i] = pack([col[0] * 0.18, col[1] * 0.14, col[2] * 0.1]) as i32;
                continue;
            }
            let sh = self.sm.shadow_at(x, y, z, 1.0);
            let rim = pow(js_max(0.0, nx * lrim[0] + ny * lrim[1] + nz * lrim[2]), 1.3);
            let hemi = 0.5 - 0.5 * ny;
            let ao = (0.45 + 0.55 * smooth(0.0, 0.8, cl.s[n] as f64)) * (0.62 + 0.38 * cl.h[n] as f64);
            sc.fk[i] = cl.k[n] + 1;
            sc.fd[i] = (diff * (0.4 + 0.6 * sh)) as f32;
            sc.fr[i] = rim as f32;
            sc.fa[i] = (ao * (0.85 + 0.15 * hemi)) as f32;
            sc.fup[i] = (-ny) as f32;
            sc.fsh[i] = sh as f32;
        }
        phase!(9, tt);
        let zb = &self.zb;
        for i in 0..N {
            if sc.fk[i] == 0 {
                continue;
            }
            let cx = i % COLS;
            let mut occ = 0.0f64;
            for dy in 1..=4usize {
                if i < dy * COLS {
                    break;
                }
                let j = i - dy * COLS;
                if zb[j] as f64 > -1e8 && zb[j] as f64 - zb[i] as f64 > 1.2 {
                    occ += (5 - dy) as f64 / 10.0;
                }
            }
            for dx in -2i32..=2 {
                if dx == 0 || (cx as i32 + dx) < 0 || cx as i32 + dx >= COLS as i32 {
                    continue;
                }
                let j = (i as i32 + dx) as usize;
                if zb[j] as f64 > -1e8 && zb[j] as f64 - zb[i] as f64 > 1.5 {
                    occ += 0.07;
                }
            }
            occ = js_min(0.8, occ);
            sc.focc[i] = occ as f32;
            let (fd, fa, fr) = (sc.fd[i] as f64, sc.fa[i] as f64, sc.fr[i] as f64);
            sc.fv[i] = clamp(
                (0.13 + fd * 0.92) * fa * (1.0 - occ) + fr * 0.32 * fa * (1.0 - 0.5 * occ),
                0.0,
                1.0,
            ) as f32;
        }
        phase!(10, tt);
        let mask: Vec<f32> = sc.fk.iter().map(|&k| k as f32).collect();
        let fvb = blur_field(&sc.fv, &mask, 2, 1);
        let wild = self.state.messy;
        for i in 0..N {
            if sc.fk[i] == 0 {
                continue;
            }
            let n = self.sidx[i] as usize;
            let (cx, cy) = (i % COLS, i / COLS);
            let v = sc.fv[i] as f64;
            let k = sc.fk[i] as i32 - 1;
            let (cphi, cs, ch_, cw) = (cl.phi[n] as f64, cl.s[n] as f64, cl.h[n] as f64, cl.w[n] as f64);
            // texture hash in tree-local coordinates so the needle pattern turns with the tree
            let hq = hash(k, to_int32((cphi * 60.0).floor()), to_int32((cs * 22.0).floor()), 3);
            let below = i + COLS;
            let lip = cy + 1 >= ROWS || (zb[below] as f64) < -1e8 || (zb[i] as f64 - zb[below] as f64 > 1.2);
            let open_l =
                cx == 0 || (self.sidx[i - 1] < 0 && self.bg.layer[i - 1] < 3 && (self.bg.zb[i - 1] as f64) < -1e8);
            let open_r = cx == COLS - 1
                || (self.sidx[i + 1] < 0 && self.bg.layer[i + 1] < 3 && (self.bg.zb[i + 1] as f64) < -1e8);
            let mut col = palette(&FOL_PAL, v);
            let hue = cl.tone[n] as f64 - 0.5;
            col = [col[0] * (1.0 + 0.30 * hue), col[1], col[2] * (1.0 - 0.40 * hue)];
            let rim_c = sc.fr[i] as f64 * 0.30 * sc.fa[i] as f64 * (1.0 - sc.focc[i] as f64);
            col = [
                col[0] + RIM[0] * rim_c,
                col[1] + RIM[1] * rim_c,
                col[2] + RIM[2] * rim_c * 1.2,
            ];
            let ch: u8;
            let mut bold = v > 0.62;
            let fup = sc.fup[i] as f64;
            let snowy = fup > 0.5
                && cs > 0.45
                && ch_ > 0.6
                && sc.fsh[i] as f64 > 0.7
                && (sc.focc[i] as f64) < 0.05
                && !lip
                && hash(k, to_int32((cphi * 40.0).floor()), to_int32((cs * 14.0).floor()), 77)
                    < 0.32 * smooth(0.5, 0.8, fup);
            if snowy {
                let sv = clamp(0.25 + 0.8 * sc.fd[i] as f64, 0.0, 1.0);
                col = palette(&SNOW_PAL, sv);
                ch = if sv > 0.55 { b'~' } else { b'-' };
                bold = sv > 0.7;
            } else if lip {
                let lv = clamp(v + 0.12, 0.0, 1.0);
                col = palette(&FOL_PAL, lv);
                col = [
                    col[0] * (1.0 + 0.3 * hue) + RIM[0] * rim_c,
                    col[1] + RIM[1] * rim_c,
                    col[2] * (1.0 - 0.4 * hue) + RIM[2] * rim_c,
                ];
                let mut g = if open_l || open_r {
                    if lv > 0.4 { b'V' } else { b'v' }
                } else {
                    b"VvWw"[(hq * 4.0).floor() as usize]
                };
                if lv < 0.25 {
                    g = if hq < 0.5 { b'v' } else { b'w' };
                }
                ch = g;
                bold = lv > 0.5;
            } else if open_l {
                ch = b'/';
                col = palette(&FOL_PAL, clamp(v + 0.1, 0.0, 1.0));
            } else if open_r {
                ch = b'\\';
                col = [col[0] + RIM[0] * 0.12, col[1] + RIM[1] * 0.12, col[2] + RIM[2] * 0.14];
            } else {
                let band = clamp(
                    (v * RAMP.len() as f64 + (hq - 0.5) * wild * 2.2).floor(),
                    0.0,
                    (RAMP.len() - 1) as f64,
                );
                let band = band as usize;
                let mut g = RAMP[band][(hq * 4.0).floor() as usize];
                if band == 3 || band == 4 {
                    let stem = cw.abs() < 0.14;
                    if stem || hq < 0.55 {
                        let (csx, csy, csz) = (cl.sx[n] as f64, cl.sy[n] as f64, cl.sz[n] as f64);
                        let sx = csx * c - csz * s;
                        let sz = csx * s + csz * c;
                        let sy = csy;
                        if stem {
                            g = dir_glyph(scr_angle(sx, sy, sz));
                        } else {
                            let tphi = cphi + yaw;
                            let sg = if cw < 0.0 { -1.0 } else { 1.0 };
                            g = dir_glyph(scr_angle(
                                0.55 * sx - 0.6 * sg * sin(tphi),
                                0.55 * sy + 0.55,
                                0.55 * sz + 0.6 * sg * cos(tphi),
                            ));
                        }
                    }
                }
                ch = g;
            }
            col = tone(col);
            put_cell(
                &mut self.sch,
                &mut self.sfg,
                &mut self.layer,
                i,
                ch as u16,
                col,
                4,
                bold,
            );
            self.lit[i] = v as f32;
            let bc = palette(&FOL_PAL, fvb[i] as f64 * 0.9);
            self.sbg[i] = if open_l || open_r {
                -1
            } else {
                pack(tone([bc[0] * 0.22, bc[1] * 0.24, bc[2] * 0.24])) as i32
            };
        }
        phase!(11, tt);
    }

    /// `compose(yaw)`: base layers, tree, strings, user strands, ornaments, icicles, the star topper; bumps `version`.
    pub fn compose(&mut self, yaw: f64) {
        self.ensure_cloud();
        #[cfg(feature = "phase-timers")]
        let mut tt = std::time::Instant::now();
        self.sch.copy_from_slice(&self.bg.ch);
        self.sfg.copy_from_slice(&self.bg.fg);
        self.sbg.copy_from_slice(&self.bg.bg);
        self.layer.copy_from_slice(&self.bg.layer);
        self.lit.copy_from_slice(&self.bg.lit);
        self.dz.fill(-1e9);
        self.dkind.fill(0);
        self.owner.fill(-1);
        self.bulbs.clear();
        self.tinsel_cells.clear();
        self.glint_cells.clear();
        self.orn_box.clear();
        self.orn_vis.clear();
        phase!(0, tt);
        self.render_tree(yaw);
        phase!(1, tt);
        self.cur_kind = 1;
        self.draw_strings(yaw);
        phase!(2, tt);
        self.draw_user_strands(yaw);
        phase!(3, tt);
        self.draw_ornaments(yaw);
        phase!(4, tt);
        self.draw_icicles(yaw);
        phase!(5, tt);
        // keep only the bulbs and tinsel cells that survived later decorations
        let (dkind, dz) = (&self.dkind, &self.dz);
        self.bulbs.retain(|b| dkind[b.i] == 1 && dz[b.i] == b.dep);
        self.tinsel_cells.retain(|b| dkind[b.i] == 1 && dz[b.i] == b.dep);
        for t in &self.star_tpl {
            self.sch[t.i] = t.ch;
            self.sfg[t.i] = t.fg;
            if t.bg >= 0 {
                self.sbg[t.i] = t.bg;
            }
            self.layer[t.i] = 7;
            self.dz[t.i] = 50.0;
            self.owner[t.i] = -1;
        }
        phase!(6, tt);
        self.composed_yaw = yaw;
        self.version += 1;
        self.dirty = false;
    }

    /// `ensure(yaw)`: compose unless the grid is current for this yaw.
    pub fn ensure(&mut self, yaw: f64) {
        if self.dirty || yaw != self.composed_yaw {
            self.compose(yaw);
        }
    }

    /// `put(x, y, c, col, ly, bold)`: floor and bounds-check, then write glyph, packed colour (+ bold) and, when
    /// given, the layer. Returns the cell index, or `None` off the grid.
    pub(crate) fn put(&mut self, x: f64, y: f64, c: u16, col: [f64; 3], ly: Option<u8>, bold: bool) -> Option<usize> {
        let (x, y) = (x.floor(), y.floor());
        if x < 0.0 || y < 0.0 || x >= COLS as f64 || y >= ROWS as f64 {
            return None;
        }
        let i = y as usize * COLS + x as usize;
        self.sch[i] = c;
        self.sfg[i] = pack(col) | if bold { BOLD } else { 0 };
        if let Some(ly) = ly {
            self.layer[i] = ly;
        }
        Some(i)
    }

    /// The composed static grid (`T.static`).
    pub fn static_grid(&self) -> GridRef<'_> {
        GridRef {
            cols: COLS,
            ch: &self.sch,
            fg: &self.sfg,
            bg: &self.sbg,
        }
    }
}

/// `put` for a cell index already known to be on-grid (the renderer's own writes: `put(i % COLS, i / COLS, ...)`).
#[allow(clippy::too_many_arguments)]
fn put_cell(sch: &mut [u16], sfg: &mut [u32], layer: &mut [u8], i: usize, c: u16, col: [f64; 3], ly: u8, bold: bool) {
    sch[i] = c;
    sfg[i] = pack(col) | if bold { BOLD } else { 0 };
    layer[i] = ly;
}
