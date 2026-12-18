//! Tiers and the tree surface cloud: a port of `xl/tree_xl.js:161-260` (`buildTiers`, `tierP`, `alloc`,
//! `pushSample`, `buildCloud`).
//!
//! The cloud depends only on the engine seed and `messy`: `set({messy})` calls `buildCloud()`, which reads
//! `state.messy` and `SEED` and nothing else, so `build_cloud(seed, messy)` reproduces both the initial cloud and
//! every rebuild. (The JS `buildCloud` also ends with `buildStrings()`; that is ported with the strings.)
//!
//! Values are computed in f64 and narrowed to f32 exactly where the JS writes them into its `Float32Array`s
//! (`pushSample`), and read back as f64 from there.

use std::f64::consts::PI;

use crate::consts::{APEX, TAU, YG};
use crate::jsmath::{Rng, cos, hash, hypot, js_max, js_min, js_round, pow, sin, to_int32};

/// Number of tiers.
pub const NT: usize = 11;
/// Radius of the widest tier.
pub const RMAX: f64 = 26.5;
/// World Y of the bottom of the lowest tier.
pub const YBOT: f64 = 77.0;
/// Sampling step along a tier's slant and around its rim.
const STEP: f64 = 0.23;

/// Per-branch variation (`branchVar[k][j]` in the JS).
#[derive(Clone, Debug)]
pub struct BranchVar {
    pub len: f64,
    pub droop: f64,
    pub tone: f64,
}

/// One tier of the tree (`tiers[k]`). `bv` holds the tier's `nB` branch variations (`branchVar[k]`), so
/// `tier_p` needs nothing besides the tier.
#[derive(Clone, Debug)]
pub struct Tier {
    pub k: usize,
    pub y_a: f64,
    pub drop: f64,
    pub y_r: f64,
    pub rr: f64,
    pub n_b: usize,
    pub off: f64,
    pub bv: Vec<BranchVar>,
}

/// The tree cloud: one entry per surface sample, in tree-local space. Every array has `ns` elements.
#[derive(Clone, Debug, Default)]
pub struct Cloud {
    pub ns: usize,
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub z: Vec<f32>,
    pub nx: Vec<f32>,
    pub ny: Vec<f32>,
    pub nz: Vec<f32>,
    pub s: Vec<f32>,
    pub h: Vec<f32>,
    pub tone: Vec<f32>,
    pub w: Vec<f32>,
    pub phi: Vec<f32>,
    pub sx: Vec<f32>,
    pub sy: Vec<f32>,
    pub sz: Vec<f32>,
    /// Tier index (0 for the trunk).
    pub k: Vec<u8>,
    /// Material: 1 foliage, 2 trunk.
    pub m: Vec<u8>,
}

/// `buildTiers(m)`. The second value is the flat list of all branch variations (tier 0 first, JS push order);
/// each tier also carries its own slice in `Tier::bv`.
pub fn build_tiers(seed: u32, messy: f64) -> (Vec<Tier>, Vec<BranchVar>) {
    let m = messy;
    let mut rg = Rng::new(seed as f64 * 7.0 + 1.0);
    let mut tiers = Vec::with_capacity(NT);
    let mut flat = Vec::new();
    let mut y = 0.0;
    let mut raw: Vec<(f64, f64)> = Vec::with_capacity(NT); // (yA, drop)
    for k in 0..NT {
        let t = k as f64 / (NT - 1) as f64;
        let drop = 1.0 + 0.55 * t;
        raw.push((y, drop));
        y += drop * 0.58;
    }
    let last = raw[NT - 1];
    let total = last.0 + last.1;
    let sc = (YBOT - APEX) / total;
    for k in 0..NT {
        let t = k as f64 / (NT - 1) as f64;
        let j1 = rg.next() - 0.5;
        let j2 = rg.next() - 0.5;
        let y_a = APEX + raw[k].0 * sc + if k > 0 { j1 * (0.2 + 1.6 * m) } else { 0.0 };
        let drop = raw[k].1 * sc;
        let y_r = y_a + drop;
        let base = 2.2 + (RMAX - 2.2) * ((y_r - APEX - drop * 0.6) / (YBOT - APEX - raw[NT - 1].1 * sc * 0.6));
        let rr = base * (if k % 2 == 1 { 1.02 } else { 0.985 }) * (1.0 + j2 * (0.04 + 0.2 * m));
        let n_b = js_round(6.0 + 12.0 * t + rg.next() * 1.5) as usize;
        let off = rg.next();
        let mut bv = Vec::with_capacity(n_b);
        for _ in 0..n_b {
            let a = rg.next();
            let b = rg.next();
            let c = rg.next();
            let d = rg.next();
            let e = rg.next();
            bv.push(BranchVar {
                len: 0.94 + (a - 0.5) * (0.12 + 0.5 * m) + if d < 0.1 + 0.35 * m { e * 0.3 * m } else { 0.0 },
                droop: 1.0 + (b - 0.5) * (0.5 + 1.8 * m),
                tone: c,
            });
        }
        flat.extend(bv.iter().cloned());
        tiers.push(Tier {
            k,
            y_a,
            drop,
            y_r,
            rr,
            n_b,
            off,
            bv,
        });
    }
    (tiers, flat)
}

/// `tierP(T, phi, s, out)`: point, branch coordinates and variation on tier `t` at angle `phi`, slant fraction `s`.
/// `out` = [x, y, z, h, w, len factor, tone, branch index j].
pub fn tier_p(t: &Tier, phi: f64, s: f64, out: &mut [f64; 8]) {
    let n_b = t.n_b as f64;
    let q = (phi / TAU) * n_b + t.off;
    let j = (q + 0.5).floor();
    let w = 2.0 * (q - j);
    let bv = &t.bv[(((j % n_b) + n_b) % n_b) as usize];
    let h = cos(w * PI / 2.0);
    let r = t.rr * (0.06 + 0.94 * pow(s, 1.6)) * (1.0 + 0.12 * h * s * s) + 0.5 * h * s;
    let y = t.y_a + t.drop * (0.72 * s + 0.28 * s * s * s) + 1.7 * h * h * pow(s, 4.0) * bv.droop;
    out[0] = r * cos(phi);
    out[1] = y;
    out[2] = r * sin(phi);
    out[3] = h;
    out[4] = w;
    out[5] = bv.len * (1.0 - 0.34 * pow(1.0 - h, 1.6));
    out[6] = bv.tone;
    out[7] = j;
}

impl Cloud {
    /// Room for the JS's initial `alloc(200000)`. (The JS grows by 1.5x when full; a `Vec` grows on its own and
    /// the capacity never shows in the values.)
    fn with_capacity(cap: usize) -> Cloud {
        Cloud {
            ns: 0,
            x: Vec::with_capacity(cap),
            y: Vec::with_capacity(cap),
            z: Vec::with_capacity(cap),
            nx: Vec::with_capacity(cap),
            ny: Vec::with_capacity(cap),
            nz: Vec::with_capacity(cap),
            s: Vec::with_capacity(cap),
            h: Vec::with_capacity(cap),
            tone: Vec::with_capacity(cap),
            w: Vec::with_capacity(cap),
            phi: Vec::with_capacity(cap),
            sx: Vec::with_capacity(cap),
            sy: Vec::with_capacity(cap),
            sz: Vec::with_capacity(cap),
            k: Vec::with_capacity(cap),
            m: Vec::with_capacity(cap),
        }
    }

    /// `pushSample`: the f64 arguments are stored as f32 (`Float32Array`), `m` and `k` as u8.
    #[allow(clippy::too_many_arguments)]
    fn push_sample(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        nx: f64,
        ny: f64,
        nz: f64,
        m: u8,
        k: u8,
        s: f64,
        h: f64,
        tn: f64,
        w: f64,
        phi: f64,
        sx: f64,
        sy: f64,
        sz: f64,
    ) {
        self.x.push(x as f32);
        self.y.push(y as f32);
        self.z.push(z as f32);
        self.nx.push(nx as f32);
        self.ny.push(ny as f32);
        self.nz.push(nz as f32);
        self.m.push(m);
        self.k.push(k);
        self.s.push(s as f32);
        self.h.push(h as f32);
        self.tone.push(tn as f32);
        self.w.push(w as f32);
        self.phi.push(phi as f32);
        self.sx.push(sx as f32);
        self.sy.push(sy as f32);
        self.sz.push(sz as f32);
        self.ns += 1;
    }
}

/// `l || 1`: a zero or NaN length divides as 1.
fn len_or_1(l: f64) -> f64 {
    if l == 0.0 || l.is_nan() { 1.0 } else { l }
}

/// `buildCloud()` for the given seed and `messy` (the tiers and the cloud; strings are built elsewhere).
pub fn build_cloud(seed: u32, messy: f64) -> (Vec<Tier>, Cloud) {
    let m = messy;
    let (tiers, _) = build_tiers(seed, m);
    let mut c = Cloud::with_capacity(200_000);
    let (mut p, mut a, mut b, mut cc, mut d) = ([0.0f64; 8], [0.0f64; 8], [0.0f64; 8], [0.0f64; 8], [0.0f64; 8]);
    for t in &tiers {
        let slant = hypot(&[t.rr, t.drop]);
        let ns = (slant / STEP).ceil() as i64;
        for si in 0..=ns {
            let s = si as f64 / ns as f64;
            let r0 = js_max(0.4, t.rr * (0.06 + 0.94 * pow(s, 1.6)) * 1.12);
            let nphi = (TAU * r0 * 1.25 / STEP).ceil() as i64;
            for pi in 0..nphi {
                let phi = (pi as f64 + 0.5 * (si & 1) as f64) / nphi as f64 * TAU;
                tier_p(t, phi, s, &mut p);
                if s > p[5] {
                    continue;
                }
                let e = 0.004;
                tier_p(t, phi + e, s, &mut a);
                tier_p(t, phi - e, s, &mut b);
                tier_p(t, phi, js_min(1.0, s + 0.01), &mut cc);
                tier_p(t, phi, js_max(0.0, s - 0.01), &mut d);
                let (ux, uy, uz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
                let (vx, vy, vz) = (cc[0] - d[0], cc[1] - d[1], cc[2] - d[2]);
                let mut nx = uy * vz - uz * vy;
                let mut ny = uz * vx - ux * vz;
                let mut nz = ux * vy - uy * vx;
                if nx * cos(phi) + nz * sin(phi) - ny * 0.5 < 0.0 {
                    nx = -nx;
                    ny = -ny;
                    nz = -nz;
                }
                let mut l = len_or_1(hypot(&[nx, ny, nz]));
                nx /= l;
                ny /= l;
                nz /= l;
                let nn = 0.10 + 0.32 * m;
                let hs = to_int32((si * 7919 + pi * 104729 + t.k as i64 * 31) as f64);
                nx += (hash(hs, 1, 2, 3) - 0.5) * nn;
                ny += (hash(hs, 4, 5, 6) - 0.5) * nn * 0.8;
                nz += (hash(hs, 7, 8, 9) - 0.5) * nn * 0.5;
                l = hypot(&[nx, ny, nz]);
                nx /= l;
                ny /= l;
                nz /= l;
                let vl = len_or_1(hypot(&[vx, vy, vz]));
                c.push_sample(
                    p[0],
                    p[1],
                    p[2],
                    nx,
                    ny,
                    nz,
                    1,
                    t.k as u8,
                    s,
                    p[3],
                    p[6],
                    p[4],
                    phi,
                    vx / vl,
                    vy / vl,
                    vz / vl,
                );
            }
        }
    }
    // trunk: `for (y = APEX + 44; y <= YG; y += 0.2)` accumulates the step, so does this
    let mut y = APEX + 44.0;
    while y <= YG {
        let rr = 2.1 + 0.25 * js_max(0.0, y - (YG - 6.0)) / 6.0;
        for pi in 0..64 {
            let phi = pi as f64 / 64.0 * TAU;
            let (cs, sn) = (cos(phi), sin(phi));
            c.push_sample(
                rr * cs,
                y,
                rr * sn,
                cs,
                0.0,
                sn,
                2,
                0,
                0.0,
                0.0,
                0.0,
                0.0,
                phi,
                0.0,
                1.0,
                0.0,
            );
        }
        y += 0.2;
    }
    (tiers, c)
}
