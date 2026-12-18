//! The background, built once (`tree_xl.js:261-530`): the key-light shadow map (`shadowAt`, `splatTreeShadow`),
//! the ground / basket / gift point splats (`bput`, `bsplat`, `groundH`, `buildGround`, `buildBasket`,
//! `buildGifts`) and `shadeBackground` (moon, hills, pines, shading of the splats, bows).
//!
//! JS stores into `Float32Array`s (`smap`, `bzb`, `bLIT`, `BA`, `GV`, the hill tops) round to f32 at the store and
//! read back as f64; integer arrays wrap per `ToInt32` and friends. This port keeps those storage types and narrows
//! exactly where the JS stores.

use std::f64::consts::PI;
use std::sync::LazyLock;

use crate::cloud::{Cloud, Tier};
use crate::color::{hex, pack, palette, tone, unpack};
use crate::consts::{ASP, CA, COLS, CX, LKEY, LRIM, N, ROWS, SA, SNOW_PAL, TAU, YG};
use crate::jsmath::{
    Rng, clamp, cos, exp, hash, hypot, js_max, js_min, js_round, mix3, norm3, pow, sin, smooth, sqrt, to_int32,
};

/// Shadow map width / height.
pub const SMW: usize = 640;
pub const SMH: usize = 640;
/// World units per shadow-map texel.
const SM: f64 = 0.42;
/// Shadow-map origin of the light-space `v` axis.
const SMO: f64 = 120.0;

/// Light-space basis of the key light: `e1 = norm3([LKEY.z, 0, -LKEY.x])`, `e2 = LKEY x e1`-style cross product.
static EB: LazyLock<([f64; 3], [f64; 3])> = LazyLock::new(|| {
    let l = *LKEY;
    let e1 = norm3([l[2], 0.0, -l[0]]);
    let e2 = norm3([
        l[1] * e1[2] - l[2] * e1[1],
        l[2] * e1[0] - l[0] * e1[2],
        l[0] * e1[1] - l[1] * e1[0],
    ]);
    (e1, e2)
});

/// The key-light depth map (`smap`): per texel the largest `dot(p, LKEY)` of the tree samples that fall in it.
#[derive(Clone, Debug)]
pub struct ShadowMap {
    pub data: Vec<f32>,
}

impl Default for ShadowMap {
    fn default() -> Self {
        ShadowMap::new()
    }
}

impl ShadowMap {
    /// An empty map (`smap.fill(-1e9)`).
    pub fn new() -> ShadowMap {
        ShadowMap {
            data: vec![-1e9f32; SMW * SMH],
        }
    }

    /// `shadowAt(x, y, z, bias)`: lit fraction (0..1) of the 5x5 texel neighbourhood.
    pub fn shadow_at(&self, x: f64, y: f64, z: f64, bias: f64) -> f64 {
        let (e1, e2) = *EB;
        let l = *LKEY;
        let uf = (x * e1[0] + y * e1[1] + z * e1[2]) / SM + SMW as f64 / 2.0;
        let vf = (x * e2[0] + y * e2[1] + z * e2[2]) / SM + SMO;
        let d = x * l[0] + y * l[1] + z * l[2];
        let mut lit = 0;
        let u0 = uf.floor();
        let v0 = vf.floor();
        for dv in -2..=2 {
            for du in -2..=2 {
                let u = u0 + du as f64;
                let v = v0 + dv as f64;
                if u < 0.0 || v < 0.0 || u >= SMW as f64 || v >= SMH as f64 {
                    lit += 1;
                    continue;
                }
                if (self.data[v as usize * SMW + u as usize] as f64) - d < bias {
                    lit += 1;
                }
            }
        }
        lit as f64 / 25.0
    }

    /// `splatTreeShadow(yaw)`: rebuild the map from the cloud rotated by `yaw`.
    pub fn splat_tree_shadow(&mut self, cloud: &Cloud, yaw: f64) {
        self.data.fill(-1e9);
        let (e1, e2) = *EB;
        let l = *LKEY;
        let (c, s) = (cos(yaw), sin(yaw));
        for n in 0..cloud.ns {
            let (cx, cz, cy) = (cloud.x[n] as f64, cloud.z[n] as f64, cloud.y[n] as f64);
            let x = cx * c - cz * s;
            let z = cx * s + cz * c;
            let y = cy;
            let u = to_int32((x * e1[0] + y * e1[1] + z * e1[2]) / SM + SMW as f64 / 2.0);
            let v = to_int32((x * e2[0] + y * e2[1] + z * e2[2]) / SM + SMO);
            if u < 0 || v < 0 || u >= SMW as i32 || v >= SMH as i32 {
                continue;
            }
            let d = x * l[0] + y * l[1] + z * l[2];
            let i = v as usize * SMW + u as usize;
            if d > self.data[i] as f64 {
                self.data[i] = d as f32;
            }
        }
    }
}

/// The once-built background layers (`bch`, `bfg`, `bbg`, `blayer`, `bzb`, `bLIT`). `fg` bit 24 = bold, `bg` -1 = none.
#[derive(Clone, Debug)]
pub struct Background {
    pub ch: Vec<u16>,
    pub fg: Vec<u32>,
    pub bg: Vec<i32>,
    pub layer: Vec<u8>,
    pub zb: Vec<f32>,
    pub lit: Vec<f32>,
}

struct Gift {
    x: f64,
    z: f64,
    w: f64,
    d: f64,
    h: f64,
    yaw: f64,
    col: &'static str,
    rib: &'static str,
    pat: &'static str,
    bow: &'static str,
}

#[rustfmt::skip]
const GIFTS: [Gift; 6] = [
    Gift { x: -21.0, z: 11.0, w: 11.0, d: 9.0, h: 7.5, yaw: 0.35, col: "#c8102e", rib: "#f4d27a", pat: "stripes", bow: "big" },
    Gift { x: -33.0, z: 3.0, w: 7.5, d: 7.5, h: 11.0, yaw: -0.3, col: "#1f4fbf", rib: "#e8edf5", pat: "dots", bow: "small" },
    Gift { x: -11.0, z: 20.0, w: 7.0, d: 6.0, h: 4.5, yaw: 0.15, col: "#e2a92b", rib: "#b0122a", pat: "plain", bow: "small" },
    Gift { x: 20.0, z: 10.0, w: 12.0, d: 9.0, h: 6.5, yaw: -0.4, col: "#13804a", rib: "#d81f3b", pat: "plaid", bow: "big" },
    Gift { x: 33.0, z: 1.0, w: 8.0, d: 8.0, h: 9.0, yaw: 0.25, col: "#7a2fb5", rib: "#f1c84b", pat: "stars", bow: "small" },
    Gift { x: 12.0, z: 21.0, w: 6.5, d: 5.5, h: 4.0, yaw: -0.2, col: "#d9dee8", rib: "#2f7fd8", pat: "stripes", bow: "small" },
];

/// Basket top (`BY0`).
const BY0: f64 = YG - 6.5;

/// Mutable state of the background build: the output layers plus the splat buffers.
struct Builder {
    ch: Vec<u16>,
    fg: Vec<u32>,
    bg: Vec<i32>,
    layer: Vec<u8>,
    zb: Vec<f32>,
    lit: Vec<f32>,
    /// `BA`: 10 f32 attributes per cell.
    ba: Vec<f32>,
    /// `bmat`: material per cell (0 = no splat).
    mat: Vec<u8>,
}

impl Builder {
    fn new() -> Builder {
        Builder {
            ch: vec![32; N],
            fg: vec![0; N],
            bg: vec![-1; N],
            layer: vec![0; N],
            zb: vec![-1e9f32; N],
            lit: vec![0.0; N],
            ba: vec![0.0; N * 10],
            mat: vec![0; N],
        }
    }

    /// `bput(x, y, c, col, ly, bold)`: returns the cell index, or -1 when off the grid.
    fn bput(&mut self, x: f64, y: f64, c: u16, col: [f64; 3], ly: u8, bold: bool) -> i64 {
        let (x, y) = (x.floor(), y.floor());
        // NaN fails both comparisons; the JS then writes at index NaN (a no-op) and returns NaN (`i >= 0` is false)
        if !(x >= 0.0 && y >= 0.0 && x < COLS as f64 && y < ROWS as f64) {
            return -1;
        }
        let i = y as usize * COLS + x as usize;
        self.ch[i] = c;
        self.fg[i] = pack(col) | if bold { 0x100_0000 } else { 0 };
        self.layer[i] = ly;
        i as i64
    }

    #[allow(clippy::too_many_arguments)]
    fn bsplat(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        n: [f64; 3],
        m: u8,
        attr: [f64; 4],
        row_override: Option<f64>,
        dep_override: Option<f64>,
    ) {
        let col = CX + x * ASP;
        let row = row_override.unwrap_or(y * *CA + z * *SA);
        let (ix, iy) = (col.floor(), row.floor());
        if !(ix >= 0.0 && iy >= 0.0 && ix < COLS as f64 && iy < ROWS as f64) {
            return;
        }
        let dep = dep_override.unwrap_or(z * *CA - y * *SA);
        let i = iy as usize * COLS + ix as usize;
        if dep <= self.zb[i] as f64 {
            return;
        }
        self.zb[i] = dep as f32;
        self.mat[i] = m;
        let o = i * 10;
        let v = [x, y, z, n[0], n[1], n[2], attr[0], attr[1], attr[2], attr[3]];
        for (k, val) in v.iter().enumerate() {
            self.ba[o + k] = *val as f32;
        }
    }
}

fn sq(x: f64) -> f64 {
    pow(x, 2.0)
}

/// `groundH(x, z)`: height of the snow ground.
fn ground_h(x: f64, z: f64) -> f64 {
    let mut h = 0.0;
    h += 1.6 * exp(-sq(x + 30.0) / 260.0 - sq(z + 6.0) / 120.0);
    h += 1.2 * exp(-sq(x - 34.0) / 200.0 - sq(z - 2.0) / 160.0);
    h += 0.9 * exp(-sq(x + 8.0) / 500.0 - sq(z - 22.0) / 50.0);
    h += 0.8 * exp(-sq(x - 46.0) / 120.0 - sq(z - 26.0) / 90.0);
    h += 0.9 * exp(-sq(x + 47.0) / 100.0 - sq(z - 24.0) / 80.0);
    let r = hypot(&[x, z]);
    h += 1.4 * exp(-sq(r - 7.8) / 5.0) * (if r > 7.3 { 1.0 } else { 0.3 });
    for g in &GIFTS {
        let dd = hypot(&[(x - g.x) / (g.w * 0.75), (z - g.z) / (g.d * 0.75)]);
        if dd > 0.85 {
            h += 0.9 * exp(-sq(dd - 1.0) * 6.0);
        }
    }
    h += 0.25 * sin(x * 0.21 + z * 0.13) + 0.18 * sin(x * 0.07 - z * 0.31);
    h
}

fn build_ground(b: &mut Builder) {
    let mut z = -125.0;
    while z <= 75.0 {
        let mut x = -52.0;
        while x <= 52.0 {
            let h = ground_h(x, z);
            let e = 0.25;
            let dx = (ground_h(x + e, z) - ground_h(x - e, z)) / (2.0 * e);
            let dz = (ground_h(x, z + e) - ground_h(x, z - e)) / (2.0 * e);
            let nn = norm3([-dx, -1.0, -dz]);
            b.bsplat(x, YG - h, z, nn, 4, [h, 0.0, 0.0, 0.0], None, None);
            x += 0.2;
        }
        z += 0.45;
    }
}

fn build_basket(b: &mut Builder) {
    let mut y = BY0;
    while y <= YG {
        let f = (y - BY0) / (YG - BY0);
        let rr = 7.4 - 1.0 * f;
        for pi in 0..420 {
            let phi = pi as f64 / 420.0 * TAU;
            let (c, s) = (cos(phi), sin(phi));
            let nn = norm3([c, -0.15, s]);
            b.bsplat(rr * c, y, rr * s, nn, 3, [phi, f, 0.0, 0.0], None, None);
        }
        y += 0.12;
    }
    let mut rr = 0.0;
    while rr <= 7.9 {
        for pi in 0..420 {
            let phi = pi as f64 / 420.0 * TAU;
            let rim = rr > 6.9;
            let yy = BY0 - if rim { 0.3 } else { 0.6 * exp(-sq(rr - 4.5) / 6.0) };
            b.bsplat(
                rr * cos(phi),
                yy,
                rr * sin(phi),
                [0.0, -1.0, 0.0],
                if rim { 3 } else { 5 },
                [phi, if rim { -1.0 } else { rr }, 0.0, 0.0],
                None,
                None,
            );
        }
        rr += 0.15;
    }
}

/// Where each gift's lid centre lands on the grid (`g.topCol`, `g.topRow`).
fn build_gifts(b: &mut Builder) -> [(f64, f64); 6] {
    // gifts are seen with a slightly steeper local tilt so their lids read
    let gt = 24.0 * PI / 180.0;
    let (gca, gsa) = (cos(gt), sin(gt));
    let mut tops = [(0.0, 0.0); 6];
    for (gi, g) in GIFTS.iter().enumerate() {
        let (c, s) = (cos(g.yaw), sin(g.yaw));
        let base_row = YG * *CA + g.z * *SA;
        let base_dep = g.z * *CA - YG * *SA;
        let mut emit = |lx: f64, ly: f64, lz: f64, n: [f64; 3], face: f64, u: f64, v: f64| {
            let wx = g.x + lx * c - lz * s;
            let ddz = lx * s + lz * c;
            let wz = g.z + ddz;
            let row = base_row - ly * gca + ddz * gsa;
            let dep = base_dep + ddz * gca + ly * gsa + 0.5;
            b.bsplat(
                wx,
                YG - ly,
                wz,
                [n[0] * c - n[2] * s, n[1], n[0] * s + n[2] * c],
                6,
                [gi as f64, face, u, v],
                Some(row),
                Some(dep),
            );
        };
        let (hw, hd, st) = (g.w / 2.0, g.d / 2.0, 0.12);
        let mut a = -hw;
        while a <= hw {
            let mut bb = 0.0;
            while bb <= g.h {
                emit(a, bb, hd, [0.0, 0.0, 1.0], 0.0, a / hw, bb / g.h);
                emit(a, bb, -hd, [0.0, 0.0, -1.0], 0.0, a / hw, bb / g.h);
                bb += st;
            }
            a += st;
        }
        let mut a = -hd;
        while a <= hd {
            let mut bb = 0.0;
            while bb <= g.h {
                emit(hw, bb, a, [1.0, 0.0, 0.0], 1.0, a / hd, bb / g.h);
                emit(-hw, bb, a, [-1.0, 0.0, 0.0], 1.0, a / hd, bb / g.h);
                bb += st;
            }
            a += st;
        }
        let mut a = -hw;
        while a <= hw {
            let mut bb = -hd;
            while bb <= hd {
                emit(a, g.h, bb, [0.0, -1.0, 0.0], 2.0, a / hw, bb / hd);
                bb += st;
            }
            a += st;
        }
        tops[gi] = (CX + g.x * ASP, base_row - g.h * gca);
    }
    tops
}

/// `blurField(src, mask, rx, ry)`: box average of `src` over the masked cells within `rx` x `ry`; 0 outside the mask.
pub fn blur_field(src: &[f32], mask: &[f32], rx: i32, ry: i32) -> Vec<f32> {
    let mut out = vec![0.0f32; N];
    for i in 0..N {
        if mask[i] == 0.0 || mask[i].is_nan() {
            continue;
        }
        let cx = (i % COLS) as i32;
        let cy = (i / COLS) as i32;
        let (mut s, mut n) = (0.0f64, 0.0f64);
        for dy in -ry..=ry {
            for dx in -rx..=rx {
                let (x, y) = (cx + dx, cy + dy);
                if x < 0 || y < 0 || x >= COLS as i32 || y >= ROWS as i32 {
                    continue;
                }
                let j = y as usize * COLS + x as usize;
                if mask[j] == 0.0 || mask[j].is_nan() {
                    continue;
                }
                s += src[j] as f64;
                n += 1.0;
            }
        }
        out[i] = (s / n) as f32;
    }
    out
}

/// Pattern of a gift face: the glyph and colour after the pattern is applied (`None` keeps both).
fn gift_pattern(g: &Gift, gi: f64, face: f64, uv: [f64; 2], l: f64, c: [f64; 3]) -> ([f64; 3], Option<char>) {
    let (u, vv) = (uv[0], uv[1]);
    let pu = (u + 1.0) * (if face == 1.0 { g.d } else { g.w }) / 2.0;
    let pv = if face == 2.0 { (vv + 1.0) * g.d / 2.0 } else { vv * g.h };
    match g.pat {
        "stripes" if (pu * 1.2 + pv * 0.9).floor() % 2.0 == 0.0 => (mix3(c, [l, l, l * 0.95], 0.45), Some('/')),
        "dots" if (pu * 1.6).floor() % 2.0 == 0.0 && pv.floor() % 2.0 == 0.0 => (mix3(c, [l, l, l], 0.5), Some('o')),
        "plaid" => {
            let a = (pu * 1.4).floor() % 3.0 == 0.0;
            let b = pv.floor() % 3.0 == 0.0;
            if a || b {
                let ch = if a && b {
                    '+'
                } else if a {
                    '|'
                } else {
                    '-'
                };
                (mix3(c, [0.95 * l, 0.85 * l, 0.3 * l], 0.45), Some(ch))
            } else {
                (c, None)
            }
        }
        "stars"
            if hash(
                to_int32((pu * 1.5).floor()),
                to_int32(pv.floor()),
                gi as i32,
                face as i32,
            ) < 0.22 =>
        {
            (mix3(c, [l, 0.9 * l, 0.4 * l], 0.7), Some('*'))
        }
        "plain" => {
            let ch = if ((pu * 2.0).floor() + pv.floor()) % 2.0 != 0.0 {
                ' '
            } else {
                '.'
            };
            (c, Some(ch))
        }
        _ => (c, None),
    }
}

fn shade_background(b: &mut Builder, sm: &ShadowMap, tops: &[(f64, f64); 6], seed: u32) {
    let mut r = Rng::new(seed as f64);
    // the JS draws from this stream before the background exists: 230 sky stars x 5 and 520 snowflakes x 9
    for _ in 0..(230 * 5 + 520 * 9) {
        r.next();
    }
    let (lkey, lrim) = (*LKEY, *LRIM);

    // moon
    let (moon_x, moon_y, moon_r): (f64, f64, f64) = (136.0, 13.0, 5.2);
    let craters = [
        [-0.35, -0.2, 0.28],
        [0.25, 0.3, 0.22],
        [0.1, -0.45, 0.16],
        [-0.2, 0.45, 0.14],
        [0.45, -0.05, 0.12],
    ];
    let mut y = (moon_y - moon_r).floor() - 1.0;
    while y <= moon_y + moon_r + 1.0 {
        let mut x = (moon_x - moon_r * ASP).floor() - 1.0;
        while x <= moon_x + moon_r * ASP + 1.0 {
            let mut cov = 0;
            for sy in 0..3 {
                for sx in 0..3 {
                    let u = (x + (sx as f64 + 0.5) / 3.0 - moon_x) / (moon_r * ASP);
                    let v = (y + (sy as f64 + 0.5) / 3.0 - moon_y) / moon_r;
                    if u * u + v * v <= 1.0 {
                        cov += 1;
                    }
                }
            }
            if cov >= 2 {
                let u = (x + 0.5 - moon_x) / (moon_r * ASP);
                let v = (y + 0.5 - moon_y) / moon_r;
                let nz = sqrt(js_max(0.0, 1.0 - u * u - v * v));
                let mut br = clamp(-0.55 * u + 0.25 * v + 0.8 * nz, 0.0, 1.0);
                let mut cr = 0.0;
                for c in &craters {
                    let dd = hypot(&[u - c[0], v - c[1]]);
                    if dd < c[2] {
                        cr = js_max(cr, 1.0 - dd / c[2]);
                    }
                }
                br *= 1.0 - 0.35 * cr;
                let col = mix3([0.30, 0.34, 0.48], [1.0, 0.97, 0.86], pow(br, 0.8));
                let edge = cov < 6;
                let ch = if edge {
                    if v.abs() > 0.6 {
                        '-'
                    } else if u < 0.0 {
                        '('
                    } else {
                        ')'
                    }
                } else {
                    b".:-=+*#%@"[clamp((br * 9.0).floor(), 0.0, 8.0) as usize] as char
                };
                let i = b.bput(x, y, ch as u16, col, 1, false);
                if i >= 0 && !edge {
                    b.bg[i as usize] = pack([col[0] * 0.35, col[1] * 0.36, col[2] * 0.42]) as i32;
                }
            }
            x += 1.0;
        }
        y += 1.0;
    }

    // distant hills with snow caps and tiny pines
    let mut hill_top = [0.0f32; COLS];
    let mut hill2_top = [0.0f32; COLS];
    for x in 0..COLS {
        let xf = x as f64;
        hill_top[x] = (68.5 + 3.2 * sin(xf * 0.045 + 1.3) + 1.6 * sin(xf * 0.11 + 0.4) + 0.7 * sin(xf * 0.27)) as f32;
        hill2_top[x] = (72.0 + 2.0 * sin(xf * 0.06 + 3.1) + 1.0 * sin(xf * 0.17 + 2.0)) as f32;
    }
    for x in 0..COLS {
        let mut y = (hill_top[x] as f64).floor() as usize;
        while y < ROWS {
            let i = y * COLS + x;
            if b.zb[i] as f64 > -1e8 {
                y += 1;
                continue;
            }
            let near = y as f64 >= hill2_top[x] as f64;
            let tops_arr = if near { &hill2_top } else { &hill_top };
            let top = tops_arr[x] as f64;
            let dy = y as f64 - top;
            let sl = if x > 0 && x < COLS - 1 {
                tops_arr[x + 1] as f64 - tops_arr[x - 1] as f64
            } else {
                0.0
            };
            let lit = clamp(0.5 - sl * 0.6, 0.0, 1.0);
            if dy < 1.1 {
                let c0 = if near { [0.42, 0.50, 0.72] } else { [0.36, 0.43, 0.64] };
                let ch = if dy < 0.5 { '_' } else { '~' };
                b.bput(
                    x as f64,
                    y as f64,
                    ch as u16,
                    mix3(c0, [0.82, 0.87, 0.99], lit * if near { 0.7 } else { 0.5 }),
                    2,
                    false,
                );
                y += 1;
                continue;
            }
            let k = clamp(1.0 - dy / 9.0, 0.0, 1.0);
            let col = mix3(
                if near { [0.10, 0.13, 0.24] } else { [0.08, 0.10, 0.20] },
                if near { [0.30, 0.36, 0.56] } else { [0.22, 0.27, 0.44] },
                k * (0.4 + 0.6 * lit),
            );
            let glyphs: &[u8] = if near { b".,:;" } else { b".:" };
            let gi = (hash(x as i32, y as i32, 7, 1) * if near { 4.0 } else { 2.0 }).floor() as usize;
            b.bput(x as f64, y as f64, glyphs[gi] as u16, col, 2, false);
            b.bg[i] = pack([col[0] * 0.35, col[1] * 0.38, col[2] * 0.5]) as i32;
            y += 1;
        }
    }
    for _ in 0..40 {
        let x = (r.next() * COLS as f64).floor() as usize;
        let near = r.next() < 0.5;
        let top = if near { hill2_top[x] } else { hill_top[x] } as f64;
        let base = (top + 0.6).floor();
        let hgt = if near {
            2.0 + (r.next() * 2.0).floor()
        } else {
            1.0 + (r.next() * 2.0).floor()
        };
        let col = if near { [0.13, 0.20, 0.30] } else { [0.11, 0.15, 0.27] };
        let sn = if near { [0.62, 0.70, 0.88] } else { [0.42, 0.48, 0.66] };
        let mut j = 0.0;
        while j < hgt {
            let y = base - hgt + j;
            if y < 0.0 || b.zb[y as usize * COLS + x] as f64 > -1e8 {
                j += 1.0;
                continue;
            }
            let (xf, yf) = (x as f64, y);
            if j == 0.0 {
                b.bput(xf, yf, if hgt > 2.0 { '^' } else { 'A' } as u16, sn, 2, false);
            } else {
                b.bput(xf, yf, if j == hgt - 1.0 { 'A' } else { '^' } as u16, col, 2, false);
                if hgt > 2.0 && j == hgt - 1.0 {
                    b.bput(xf - 1.0, yf, '/' as u16, col, 2, false);
                    b.bput(xf + 1.0, yf, '\\' as u16, col, 2, false);
                }
            }
            j += 1.0;
        }
    }

    // ground, basket, gifts
    let mut gv = vec![0.0f32; N];
    let mut gband = vec![0i16; N];
    let mut gcol = vec![0u32; N];
    for i in 0..N {
        let m = b.mat[i];
        if m == 0 {
            continue;
        }
        let o = i * 10;
        let at = |k: usize| b.ba[o + k] as f64;
        let (x, y, z, nx, ny, nz) = (at(0), at(1), at(2), at(3), at(4), at(5));
        let (cx, cy) = ((i % COLS) as f64, (i / COLS) as f64);
        let diff = js_max(0.0, nx * lkey[0] + ny * lkey[1] + nz * lkey[2]);
        let rimv = js_max(0.0, nx * lrim[0] + ny * lrim[1] + nz * lrim[2]);
        match m {
            4 => {
                let sh = sm.shadow_at(x, y, z, 0.9);
                let v = clamp(diff * sh * 1.0 + 0.07 + rimv * 0.18, 0.0, 1.0);
                let fog = smooth(-120.0, 0.0, z);
                let col = mix3([0.17, 0.22, 0.40], palette(&SNOW_PAL, v), 0.2 + 0.8 * fog);
                gv[i] = (v * (0.25 + 0.75 * fog) + 0.0001) as f32;
                b.lit[i] = (v * fog) as f32;
                gband[i] = to_int32((at(6) * 0.75 + 0.5).floor() + 1.0) as i16;
                gcol[i] = pack(col);
                b.layer[i] = 3;
            }
            3 => {
                let (phi, f) = (at(6), at(7));
                let sh = sm.shadow_at(x, y, z, 0.8);
                let v = clamp(0.12 + diff * (0.35 + 0.65 * sh) * 1.05 + 0.25 * rimv, 0.0, 1.0);
                let (ch, base): (char, [f64; 3]);
                if f < 0.0 {
                    ch = '=';
                    base = [0.98, 0.74, 0.34];
                } else {
                    let band = js_min(5.0, (f * 6.0).floor());
                    if band == 2.0 {
                        ch = '=';
                        base = [0.80, 0.08, 0.12];
                    } else if band == 5.0 {
                        ch = '_';
                        base = [0.55, 0.36, 0.17];
                    } else {
                        ch = if ((phi * 22.0 / PI).floor() + band) % 2.0 != 0.0 {
                            '/'
                        } else {
                            '\\'
                        };
                        base = [0.74, 0.50, 0.24];
                    }
                }
                let col = tone(mix3(
                    [base[0] * 0.10, base[1] * 0.08, base[2] * 0.08],
                    [base[0] * 1.55, base[1] * 1.5, base[2] * 1.45],
                    v,
                ));
                b.bput(cx, cy, ch as u16, col, 5, v > 0.6);
                b.bg[i] = pack([col[0] * 0.28, col[1] * 0.22, col[2] * 0.16]) as i32;
            }
            5 => {
                let sh = sm.shadow_at(x, y, z, 0.8);
                let col = palette(&SNOW_PAL, clamp(0.25 + 0.6 * sh, 0.0, 1.0) * 0.9);
                let ch = if hash(cx as i32, cy as i32, 1, 2) < 0.5 {
                    '~'
                } else {
                    '-'
                };
                b.bput(cx, cy, ch as u16, col, 5, false);
                b.bg[i] = pack([col[0] * 0.35, col[1] * 0.37, col[2] * 0.45]) as i32;
            }
            6 => {
                let (gi, face, u, vv) = (at(6), at(7), at(8), at(9));
                let g = &GIFTS[gi as usize];
                let (base, rib) = (hex(g.col), hex(g.rib));
                let lit = if face == 2.0 { 1.0 } else { 0.25 + 0.95 * diff };
                let l = clamp(0.14 + lit * 0.9 + rimv * 0.25, 0.0, 1.25);
                let on_rib = if face == 2.0 {
                    u.abs() < 0.13 || vv.abs() < 0.15
                } else {
                    u.abs() < 0.13
                };
                let mut ch = ' ' as u16;
                let mut c;
                if on_rib {
                    c = [rib[0] * l, rib[1] * l, rib[2] * l];
                    ch = if face == 2.0 {
                        if u.abs() < 0.13 && vv.abs() < 0.15 {
                            '#'
                        } else if u.abs() < 0.13 {
                            '|'
                        } else {
                            '='
                        }
                    } else {
                        '|'
                    } as u16;
                } else {
                    c = [base[0] * l, base[1] * l, base[2] * l];
                    let (pc, pch) = gift_pattern(g, gi, face, [u, vv], l, c);
                    c = pc;
                    if let Some(pch) = pch {
                        ch = pch as u16;
                    }
                }
                let edge = if face == 2.0 {
                    u.abs() > 0.93 || vv.abs() > 0.9
                } else {
                    u.abs() > 0.95 || vv > 0.96
                };
                if edge {
                    ch = if face == 2.0 {
                        if vv.abs() > 0.9 { '_' } else { '|' }
                    } else if vv > 0.96 {
                        '_'
                    } else {
                        '|'
                    } as u16;
                    c = mix3(c, [1.0, 1.0, 1.0], if face == 2.0 { 0.15 } else { 0.0 });
                }
                c = tone(c);
                b.bput(cx, cy, ch, mix3(c, [1.0, 1.0, 1.0], 0.12), 6, l > 0.8);
                b.bg[i] = pack([c[0] * 0.72, c[1] * 0.72, c[2] * 0.72]) as i32;
            }
            _ => {}
        }
    }
    let gb = blur_field(&gv, &gv, 3, 1);
    for i in 0..N {
        if gv[i] > 0.0 {
            let c = palette(&SNOW_PAL, gb[i] as f64 * 0.85);
            b.bg[i] = pack([c[0] * 0.32, c[1] * 0.35, c[2] * 0.42]) as i32;
        }
    }
    for i in COLS..N {
        if gband[i] == 0 {
            continue;
        }
        let (cx, cy) = ((i % COLS) as f64, (i / COLS) as f64);
        let col = unpack(gcol[i]);
        let up = gband[i - COLS];
        let hn = hash(cx as i32, cy as i32, 31, 4);
        let mut ch = ' ';
        let mut c = col;
        if up != 0 && up != gband[i] && hn < 0.8 {
            ch = if up > gband[i] { '_' } else { '-' };
            c = mix3(col, [1.0, 1.0, 1.0], 0.2);
        } else if hn < 0.06 {
            ch = '.';
        } else if hn < 0.085 {
            ch = '\'';
        } else if hn < 0.10 && b.lit[i] > 0.5 {
            ch = '·';
        }
        if ch != ' ' {
            b.bput(cx, cy, ch as u16, c, 3, false);
        } else {
            b.ch[i] = 32;
            b.fg[i] = gcol[i];
        }
    }

    // bows on the gifts
    for (g, top) in GIFTS.iter().zip(tops.iter()) {
        let rib = hex(g.rib);
        let (x, y) = (js_round(top.0), js_round(top.1) - 1.0);
        let rows: &[&str] = if g.bow == "big" {
            &[" _  _ ", "( \\/ )", " _)(_ "]
        } else {
            &["(\\/)", " )( "]
        };
        let w = rows[0].len();
        for (j, row) in rows.iter().enumerate() {
            for (k, chr) in row.chars().enumerate() {
                if chr == ' ' {
                    continue;
                }
                let l = 1.0 - 0.5 * (k as f64 / w as f64);
                let m = 0.6 + 0.6 * l;
                let i = b.bput(
                    x - (w >> 1) as f64 + k as f64,
                    y - rows.len() as f64 + 2.0 + j as f64,
                    chr as u16,
                    tone([rib[0] * m, rib[1] * m, rib[2] * m]),
                    6,
                    true,
                );
                if i >= 0 {
                    let i = i as usize;
                    b.zb[i] = js_max(b.zb[i] as f64, 999.0) as f32;
                    b.bg[i] = pack([rib[0] * 0.3, rib[1] * 0.3, rib[2] * 0.3]) as i32;
                }
            }
        }
    }
    // red bow on the basket front
    let row = ((BY0 + 6.5 * 0.42) * *CA + 7.1 * *SA).floor();
    for (j, r) in ["_  _", "\\\\//", "//\\\\"].iter().enumerate() {
        for (k, chr) in r.chars().enumerate() {
            if chr == ' ' {
                continue;
            }
            let i = b.bput(
                CX - 2.0 + k as f64,
                row - 1.0 + j as f64,
                chr as u16,
                [1.0, 0.25, 0.25],
                5,
                true,
            );
            if i >= 0 {
                b.bg[i as usize] = pack([0.35, 0.03, 0.05]) as i32;
            }
        }
    }
}

/// Build the background once, as `create()` does (`:1771-1776`): shadow map at yaw 0, ground, basket, gifts, then
/// `shadeBackground`. `cloud` is the default (messy 0.3) cloud: a later `messy` change never rebuilds this.
///
/// `seed` is the engine seed: `shadeBackground` draws the hill pines from the engine's shared `rng(SEED)` stream
/// after the sky stars and snow have consumed their draws. `_tiers` is accepted for the planned interface; the
/// background does not read it.
pub fn build_background(cloud: &Cloud, _tiers: &[Tier], seed: u32) -> (Background, ShadowMap) {
    let mut sm = ShadowMap::new();
    sm.splat_tree_shadow(cloud, 0.0);
    let mut b = Builder::new();
    build_ground(&mut b);
    build_basket(&mut b);
    let tops = build_gifts(&mut b);
    shade_background(&mut b, &sm, &tops, seed);
    (
        Background {
            ch: b.ch,
            fg: b.fg,
            bg: b.bg,
            layer: b.layer,
            zb: b.zb,
            lit: b.lit,
        },
        sm,
    )
}
