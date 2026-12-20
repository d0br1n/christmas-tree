//! User-painted strands (`tree_xl.js:813-888`, `:1725-1749`): `beginStrand` / `extendStrand` / `endStrand` /
//! `undoStrand` / `clearStrands`, the strand geometry (`strandGeom`, `strandFn`), the brush-cursor profile
//! (`brushProfile`) and `drawUserStrands`, which reuses the pre-strung tinsel / light helpers of [`crate::strings`].

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use crate::Core;
use crate::color::{pack, tone};
use crate::consts::{ASP, COLS, ROWS, TAU};
use crate::jsmath::{atan2, clamp, cos, hash, hypot, js_max, js_round, mix, mix3, sin};
use crate::strings::{Pattern, TW_LAYERS, bulb_color, tinsel_rgb, tinsel_spec, tw_glyphs};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrandKind {
    Tinsel,
    Lights,
}

/// The draped polyline of a strand and the bulb positions on it (`st.geom`).
#[derive(Clone, Debug, PartialEq)]
pub struct StrandGeom {
    pub pts: Vec<[f64; 3]>,
    pub bulbs: Vec<[f64; 3]>,
}

/// One painted strand. `pts` are `[phi, y, r]` branch points; `color` is a tinsel spec (preset name or `#rrggbb`) for
/// tinsel and the raw colour for lights. The geometry cache is rebuilt on demand and dropped when the strand grows.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Strand {
    pub id: u32,
    pub kind: StrandKind,
    pub color: String,
    pub width: u8,
    pub pts: Vec<[f64; 3]>,
    #[serde(skip)]
    pub geom: Option<StrandGeom>,
}

/// One cell of the brush cursor, relative to the pointer cell. `color` is packed `0xRRGGBB`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BrushCell {
    pub dx: i32,
    pub dy: i32,
    pub ch: char,
    pub color: u32,
    pub bold: bool,
}

/// `brushProfile(kind, color, width)`: the cross-section a painted strand will have.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BrushProfile {
    pub kind: StrandKind,
    /// The clamped width (tinsel only; 0 for lights, which have none).
    pub width: u8,
    pub cells: Vec<BrushCell>,
    pub rows: i32,
    pub cols: i32,
    /// Row offset of the topmost cell (<= 0).
    pub top: i32,
    /// Lights only: the bulb colour as 0..255 channels, for the cursor's glow.
    pub glow: Option<[u8; 3]>,
}

const BRUSH_HALF: i32 = 3;

/// `strandGeom(st)`: densify the branch points, drape scallops along the arc and place the bulbs (lights).
fn compute_geom(st: &Strand) -> StrandGeom {
    let p = &st.pts;
    let mut dense: Vec<[f64; 3]> = Vec::new();
    for k in 0..p.len().saturating_sub(1) {
        let (a, b) = (p[k], p[k + 1]);
        let seg = hypot(&[(b[0] - a[0]) * (a[2] + b[2]) / 2.0, b[1] - a[1]]);
        let nn = js_max(1.0, (seg / 0.2).ceil()) as usize;
        for j in 0..nn {
            let f = j as f64 / nn as f64;
            dense.push([mix(a[0], b[0], f), mix(a[1], b[1], f), mix(a[2], b[2], f)]);
        }
    }
    dense.push(p[p.len() - 1]);
    // drape: shallow scallops along the arc so it hangs like a real garland
    let tinsel = st.kind == StrandKind::Tinsel;
    let (amp, per) = if tinsel { (0.8, 5.5) } else { (0.5, 4.5) };
    let mut s = 0.0;
    let mut pts: Vec<[f64; 3]> = Vec::with_capacity(dense.len());
    for k in 0..dense.len() {
        let d = dense[k];
        if k > 0 {
            let q = dense[k - 1];
            s += hypot(&[(d[0] - q[0]) * d[2], d[1] - q[1]]);
        }
        pts.push([d[2] * cos(d[0]), d[1] + amp * sin(PI * s / per).abs(), d[2] * sin(d[0])]);
    }
    let mut bulbs = Vec::new();
    if !tinsel {
        let (mut acc, mut next) = (0.0, 0.6);
        for k in 1..pts.len() {
            acc += hypot(&[
                pts[k][0] - pts[k - 1][0],
                pts[k][1] - pts[k - 1][1],
                pts[k][2] - pts[k - 1][2],
            ]);
            if acc >= next {
                bulbs.push([pts[k][0], pts[k][1] + 0.45, pts[k][2]]);
                next += 2.8;
            }
        }
    }
    StrandGeom { pts, bulbs }
}

impl Strand {
    /// `strandGeom(st)`: the cached geometry (built on first use).
    pub fn geom(&mut self) -> &StrandGeom {
        if self.geom.is_none() {
            self.geom = Some(compute_geom(self));
        }
        self.geom.as_ref().expect("geom was just built")
    }
}

/// `strandFn(g)`: the curve `(u, yaw) -> [x, y, z]` along the geometry, rotated by the view yaw.
fn strand_fn(g: &StrandGeom) -> impl Fn(f64, f64) -> [f64; 3] + '_ {
    let n = g.pts.len();
    move |u, yaw| {
        let t = clamp(u, 0.0, 1.0) * (n - 1) as f64;
        let k = (t.floor() as usize).min(n - 2);
        let f = t - k as f64;
        let (a, b) = (g.pts[k], g.pts[k + 1]);
        let x = mix(a[0], b[0], f);
        let z = mix(a[2], b[2], f);
        let (cs, sn) = (cos(yaw), sin(yaw));
        [x * cs - z * sn, mix(a[1], b[1], f), x * sn + z * cs]
    }
}

impl Core {
    /// `width = clamp(Math.round(width || state.tinselWidth) || 1, 1, 5)`.
    fn strand_width(&self, width: Option<u8>) -> u8 {
        let w = match width {
            Some(w) if w != 0 => w,
            _ => self.state.tinsel_width,
        };
        clamp(if w == 0 { 1.0 } else { w as f64 }, 1.0, 5.0) as u8
    }

    /// `beginStrand(kind, color, width)`: start a strand and return its id. Tinsel resolves the colour through
    /// `tinselSpec` now (so `'custom'` freezes the current custom colour); an empty colour means gold.
    pub fn begin_strand(&mut self, kind: StrandKind, color: &str, width: Option<u8>) -> u32 {
        let color = if color.is_empty() { "gold" } else { color };
        let st = Strand {
            id: self.strand_seq,
            kind,
            color: match kind {
                StrandKind::Lights => color.to_string(),
                StrandKind::Tinsel => tinsel_spec(color, &self.state),
            },
            width: self.strand_width(width),
            pts: Vec::new(),
            geom: None,
        };
        self.strand_seq += 1;
        let id = st.id;
        self.strands.push(st);
        id
    }

    /// `extendStrand(st, col, row)`: add the branch point under screen cell `(col, row)` of the last composed view.
    /// False when no foliage is near, the strand is unknown, or the point is under 1.2 cells from the last one.
    pub fn extend_strand(&mut self, id: u32, col: f64, row: f64) -> bool {
        self.ensure_cloud();
        if self.composed_yaw.is_nan() {
            self.ensure(self.state.yaw);
        }
        let Some(si) = self.strands.iter().position(|s| s.id == id) else {
            return false;
        };
        let mut best: i64 = -1;
        let mut bd = 1e9;
        let (ax, ay) = (col.floor(), row.floor());
        for dy in -1i32..=1 {
            for dx in -2i32..=2 {
                let (x, y) = (ax + dx as f64, ay + dy as f64);
                if x < 0.0 || y < 0.0 || x >= COLS as f64 || y >= ROWS as f64 {
                    continue;
                }
                let i = y as usize * COLS + x as usize;
                let s = self.sidx[i];
                if s < 0 || self.cloud.m[s as usize] != 1 {
                    continue;
                }
                let d = (dx * dx) as f64 / (ASP * ASP) + (dy * dy) as f64;
                if d < bd {
                    bd = d;
                    best = s as i64;
                }
            }
        }
        if best < 0 {
            return false;
        }
        let b = best as usize;
        let (cx, cy, cz) = (self.cloud.x[b] as f64, self.cloud.y[b] as f64, self.cloud.z[b] as f64);
        let mut phi = atan2(cz, cx);
        let r = hypot(&[cx, cz]) + 1.0;
        let y = cy - 0.25;
        let st = &mut self.strands[si];
        if let Some(last) = st.pts.last() {
            while phi - last[0] > PI {
                phi -= TAU;
            }
            while phi - last[0] < -PI {
                phi += TAU;
            }
            if hypot(&[(phi - last[0]) * (r + last[2]) / 2.0, y - last[1]]) < 1.2 {
                return false;
            }
        }
        st.pts.push([phi, y, r]);
        st.geom = None;
        self.dirty = true;
        true
    }

    /// `endStrand(st)`: a strand with fewer than two points is dropped.
    pub fn end_strand(&mut self, id: u32) {
        if let Some(k) = self.strands.iter().position(|s| s.id == id)
            && self.strands[k].pts.len() < 2
        {
            self.strands.remove(k);
        }
        self.dirty = true;
    }

    /// `undoStrand()`: remove the newest strand.
    pub fn undo_strand(&mut self) {
        self.strands.pop();
        self.dirty = true;
    }

    /// `clearStrands()`.
    pub fn clear_strands(&mut self) {
        self.strands.clear();
        self.dirty = true;
    }

    /// `drawUserStrands(yaw)`: tinsel / light strands painted by the user, after the pre-strung ones.
    pub(crate) fn draw_user_strands(&mut self, yaw: f64) {
        let mut strands = std::mem::take(&mut self.strands);
        for st in &mut strands {
            if st.pts.len() < 2 {
                continue;
            }
            let (kind, id, width) = (st.kind, st.id as i32, st.width);
            let col = tinsel_rgb(&st.color, &self.state);
            let g = st.geom();
            let steps = js_max(8.0, (g.pts.len() * 2) as f64) as usize;
            let curve = strand_fn(g);
            match kind {
                StrandKind::Tinsel => self.tinsel_along(curve, steps, yaw, 50 + id, col, 2.8, true, width),
                StrandKind::Lights => {
                    self.lights_along(curve, steps, yaw, &g.bulbs, 100 + id, Pattern::Chase, 2.6);
                }
            }
        }
        self.strands = strands;
    }

    /// `brushProfile(kind, color, width)`: the brush cursor. `width` 0 means the state's tinsel width; `color` is
    /// any tinsel colour spec (an unknown or empty one falls back to gold). Lights depend on the strand counter.
    pub fn brush_profile(&self, kind: StrandKind, color: &str, width: u8) -> BrushProfile {
        let mut cells = Vec::new();
        if kind == StrandKind::Lights {
            let bc = bulb_color(&self.state, 0, 100 + self.strand_seq as i32, Pattern::Chase);
            for dx in [-1, 1] {
                cells.push(BrushCell {
                    dx,
                    dy: 0,
                    ch: '-',
                    color: pack([0.22, 0.28, 0.22]),
                    bold: false,
                });
            }
            cells.push(BrushCell {
                dx: 0,
                dy: 0,
                ch: '●',
                color: pack(tone(mix3(bc, [1.0, 1.0, 1.0], 0.35))),
                bold: true,
            });
            let g = |v: f64| js_round(v * 255.0) as u8;
            return BrushProfile {
                kind,
                width: 0,
                cells,
                rows: 1,
                cols: 3,
                top: 0,
                glow: Some([g(bc[0]), g(bc[1]), g(bc[2])]),
            };
        }
        let width = self.strand_width(Some(width));
        let col = tinsel_rgb(color, &self.state);
        let key = 977;
        let (mut top, mut bot) = (0, 0);
        for dx in -BRUSH_HALF..=BRUSH_HALF {
            let step = dx + BRUSH_HALF;
            let lt = clamp(0.75 + 0.35 * 0.6 + 0.25 * hash(step, key, 9, 9), 0.0, 1.25);
            let c = tone(mix3([col[0] * 0.25, col[1] * 0.2, col[2] * 0.15], col, lt));
            cells.push(BrushCell {
                dx,
                dy: 0,
                ch: '~',
                color: pack(c),
                bold: lt > 0.6,
            });
            if width == 1 {
                cells.push(BrushCell {
                    dx,
                    dy: 1,
                    ch: if hash(step, key, 6, 1) < 0.5 { '\'' } else { ',' },
                    color: pack(tone(mix3(c, [0.0, 0.0, 0.0], 0.3))),
                    bold: false,
                });
                bot = 1;
                continue;
            }
            for &(d, pr) in TW_LAYERS[width as usize - 2] {
                if dx != 0 && hash(step, key, 20 + d, 3) >= pr {
                    continue;
                }
                let set = tw_glyphs(if d > 0 { d.min(3) } else { d.max(-2) });
                let hv = hash(step, key, 40 + d, 7);
                let hb = hash(step, key, 50 + d, 9);
                let g2 = set[(hv * set.len() as f64).floor() as usize];
                let fc = if d > 0 {
                    tone(mix3(
                        c,
                        [0.0, 0.0, 0.0],
                        clamp(0.02 + 0.11 * d as f64 - 0.1 * hb, 0.0, 0.7),
                    ))
                } else {
                    tone(mix3(
                        c,
                        [1.0, 0.98, 0.9],
                        if g2 == b'*' || g2 == b'+' { 0.45 } else { 0.15 * hb },
                    ))
                };
                cells.push(BrushCell {
                    dx,
                    dy: d,
                    ch: g2 as char,
                    color: pack(fc),
                    bold: d.abs() == 1 || g2 == b'*',
                });
                top = top.min(d);
                bot = bot.max(d);
            }
        }
        BrushProfile {
            kind,
            width,
            cells,
            rows: bot - top + 1,
            cols: 2 * BRUSH_HALF + 1,
            top,
            glow: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strand_serializes_without_its_geometry_cache() {
        let mut core = Core::with_ornaments(2026, 0);
        let id = core.begin_strand(StrandKind::Tinsel, "silver", Some(3));
        core.strands[0].pts = vec![[0.0, 10.0, 5.0], [1.0, 12.0, 5.0]];
        core.strands[0].geom();
        assert!(core.strands[0].geom.is_some());
        let json = serde_json::to_value(&core.strands[0]).unwrap();
        assert_eq!(json["id"], id);
        assert_eq!(json["kind"], "tinsel");
        assert_eq!(json["color"], "silver");
        assert!(json.get("geom").is_none());
        let back: Strand = serde_json::from_value(json).unwrap();
        assert!(back.geom.is_none() && back.pts.len() == 2);
    }
}
