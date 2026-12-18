//! The editor's outline sprites (`drawShape`, `tree_xl.js:1925-1935`): stroked ring / rounded rect and filled dot,
//! each with a black `shadowBlur 4` shadow. Coverage is computed per device pixel from a signed distance (the
//! browser's AA, then its 5/12 downscale, comes out close to a one-pixel box filter); the shadow is the shape's
//! coverage blurred by a 3-tap box in x then in y (a box of width 3 has σ = 0.82 px, the shadow's σ is
//! `4 / 2 × 5/12 = 0.83 px`), drawn at 0.7 × the shape's alpha underneath it.
//!
//! Every pixel is a pure function of the sprite, so drawing the shape clipped to any rectangle gives the same
//! pixels as drawing it whole.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use engine::Sprite;

use crate::{Geo, Rect};

/// Reused working memory (coverage, blur pass and the ellipse's arc-length table).
#[derive(Default)]
pub(crate) struct Scratch {
    cov: Vec<f32>,
    tmp: Vec<f32>,
    arc: Vec<f32>,
}

const ARC_STEPS: usize = 128;
/// Pixels around a shape that its AA and shadow can reach.
const HALO: f32 = 3.0;

enum Kind {
    Ring {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
    },
    Rect {
        cx: f32,
        cy: f32,
        hx: f32,
        hy: f32,
        rad: f32,
    },
    Dot {
        cx: f32,
        cy: f32,
        r: f32,
    },
}

struct Shape<'a> {
    kind: Kind,
    alpha: f32,
    color: u32,
    /// Half the line width, device px (0 for the filled dot).
    hw: f32,
    dash: &'a [f64],
    /// Device px per canvas px.
    k: f32,
}

fn alpha_of(a: Option<f64>) -> f32 {
    a.unwrap_or(1.0).clamp(0.0, 1.0) as f32
}

impl<'a> Shape<'a> {
    /// `None` for glyph sprites, and for shapes with a non-finite / negative size.
    fn of(s: &'a Sprite, g: &Geo) -> Option<Shape<'a>> {
        let (cw, ch, k) = (g.cw as f32, g.ch as f32, g.k as f32);
        // `s.width || 2`
        let lw = |w: Option<f64>| match w {
            Some(w) if w != 0.0 && !w.is_nan() => w as f32 * k,
            _ => 2.0 * k,
        };
        let ok = |v: &[f64]| v.iter().all(|x| x.is_finite() && x.abs() < 1e6);
        match s {
            Sprite::Ring {
                x,
                y,
                rx,
                ry,
                alpha,
                color,
                width,
                dash,
            } if ok(&[*x, *y, *rx, *ry]) && *rx > 0.0 && *ry > 0.0 => Some(Shape {
                kind: Kind::Ring {
                    cx: *x as f32 * cw,
                    cy: *y as f32 * ch,
                    rx: *rx as f32 * cw,
                    ry: *ry as f32 * ch,
                },
                alpha: alpha_of(*alpha),
                color: color.unwrap_or(0xffffff),
                hw: lw(*width) / 2.0,
                dash,
                k,
            }),
            Sprite::Rect {
                x,
                y,
                w,
                h,
                alpha,
                color,
                width,
                dash,
            } if ok(&[*x, *y, *w, *h]) && *w > 0.0 && *h > 0.0 => {
                let (hx, hy) = (*w as f32 * cw / 2.0, *h as f32 * ch / 2.0);
                Some(Shape {
                    kind: Kind::Rect {
                        cx: *x as f32 * cw + hx,
                        cy: *y as f32 * ch + hy,
                        hx,
                        hy,
                        // roundRect(.., CW * 0.8), the radii shrink to fit
                        rad: (0.8 * cw).min(hx).min(hy),
                    },
                    alpha: alpha_of(*alpha),
                    color: color.unwrap_or(0xffffff),
                    hw: lw(*width) / 2.0,
                    dash,
                    k,
                })
            }
            Sprite::Dot {
                x, y, r, alpha, color, ..
            } if ok(&[*x, *y, *r]) => {
                // `s.r || 0.3`
                let r = if *r == 0.0 { 0.3 } else { r.abs() };
                Some(Shape {
                    kind: Kind::Dot {
                        cx: *x as f32 * cw,
                        cy: *y as f32 * ch,
                        r: r as f32 * cw,
                    },
                    alpha: alpha_of(*alpha),
                    color: color.unwrap_or(0xffffff),
                    hw: 0.0,
                    dash: &[],
                    k,
                })
            }
            _ => None,
        }
    }

    fn bounds(&self) -> Rect {
        let (x0, y0, x1, y1) = match self.kind {
            Kind::Ring { cx, cy, rx, ry } => (cx - rx, cy - ry, cx + rx, cy + ry),
            Kind::Rect { cx, cy, hx, hy, .. } => (cx - hx, cy - hy, cx + hx, cy + hy),
            Kind::Dot { cx, cy, r } => (cx - r, cy - r, cx + r, cy + r),
        };
        let pad = self.hw + HALO;
        Rect::from_edges(
            (x0 - pad).floor() as i32,
            (y0 - pad).floor() as i32,
            (x1 + pad).ceil() as i32,
            (y1 + pad).ceil() as i32,
        )
    }

    /// Fraction of the dash pattern that is "on" around arc position `s` (device px), 3 taps along the path.
    fn dash(&self, s: f32) -> f32 {
        let n = self.dash.len();
        let total: f32 = self.dash.iter().map(|&d| d as f32 * self.k).sum::<f32>() * if n % 2 == 1 { 2.0 } else { 1.0 };
        let valid = total.is_finite() && total > 0.0 && self.dash.iter().all(|&d| d.is_finite() && d >= 0.0);
        if n == 0 || !valid {
            return 1.0;
        }
        let on = |s: f32| {
            let mut m = s.rem_euclid(total);
            for i in 0..n * (1 + n % 2) {
                let len = self.dash[i % n] as f32 * self.k;
                if m < len {
                    return i % 2 == 0;
                }
                m -= len;
            }
            false
        };
        [-1.0 / 3.0, 0.0, 1.0 / 3.0].iter().filter(|&&o| on(s + o)).count() as f32 / 3.0
    }

    /// Coverage of device pixel centre `(px, py)`; `arc` is the ellipse's cumulative arc-length table.
    fn coverage(&self, px: f32, py: f32, arc: &[f32]) -> f32 {
        // overlap of the pixel's unit interval with the stroke's `[-hw, hw]`, `d` = distance from the centre line
        let stroke = |d: f32| ((d.abs() + 0.5).min(self.hw) - (d.abs() - 0.5).max(-self.hw)).clamp(0.0, 1.0);
        match self.kind {
            Kind::Dot { cx, cy, r } => (r - (px - cx).hypot(py - cy) + 0.5).clamp(0.0, 1.0),
            Kind::Ring { cx, cy, rx, ry } => {
                let (dx, dy) = (px - cx, py - cy);
                let (fx, fy) = (dx / rx, dy / ry);
                let f = fx * fx + fy * fy;
                let g = (dx / (rx * rx)).hypot(dy / (ry * ry));
                // first-order distance to the ellipse
                let d = if g > 1e-9 { (f - 1.0) / (2.0 * g) } else { -rx.min(ry) };
                let c = stroke(d);
                if c <= 0.0 || self.dash.is_empty() {
                    return c;
                }
                let t = fy.atan2(fx).rem_euclid(TAU) / TAU * ARC_STEPS as f32;
                let i = (t as usize).min(ARC_STEPS - 1);
                let s = arc[i] + (arc[i + 1] - arc[i]) * (t - i as f32);
                c * self.dash(s)
            }
            Kind::Rect { cx, cy, hx, hy, rad } => {
                let (x, y) = (px - cx, py - cy);
                let (a, b) = (hx - rad, hy - rad);
                let (qx, qy) = (x.abs() - a, y.abs() - b);
                let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad;
                let c = stroke(d);
                if c <= 0.0 || self.dash.is_empty() {
                    return c;
                }
                // arc position along the clockwise path that starts at the end of the top-left corner
                let corner = FRAC_PI_2 * rad;
                let s = if qx > 0.0 && qy > 0.0 {
                    let phi = (y - y.signum() * b).atan2(x - x.signum() * a);
                    match (x >= 0.0, y >= 0.0) {
                        (true, false) => 2.0 * a + rad * (phi + FRAC_PI_2),
                        (true, true) => 2.0 * a + corner + 2.0 * b + rad * phi,
                        (false, true) => 4.0 * a + 2.0 * corner + 2.0 * b + rad * (phi - FRAC_PI_2),
                        (false, false) => 4.0 * a + 3.0 * corner + 4.0 * b + rad * (phi.rem_euclid(TAU) - PI),
                    }
                } else if qx > qy {
                    if x >= 0.0 {
                        2.0 * a + corner + (y + b).clamp(0.0, 2.0 * b)
                    } else {
                        4.0 * a + 3.0 * corner + 2.0 * b + (b - y).clamp(0.0, 2.0 * b)
                    }
                } else if y < 0.0 {
                    (x + a).clamp(0.0, 2.0 * a)
                } else {
                    2.0 * a + 2.0 * corner + 2.0 * b + (a - x).clamp(0.0, 2.0 * a)
                };
                c * self.dash(s)
            }
        }
    }

    /// Cumulative arc length of the ellipse at `ARC_STEPS` equal steps of its parameter.
    fn arc_table(&self, arc: &mut Vec<f32>) {
        arc.clear();
        if let Kind::Ring { rx, ry, .. } = self.kind {
            let mut s = 0.0;
            let mut prev = (rx, 0.0f32);
            arc.push(0.0);
            for i in 1..=ARC_STEPS {
                let t = i as f32 / ARC_STEPS as f32 * TAU;
                let p = (rx * t.cos(), ry * t.sin());
                s += (p.0 - prev.0).hypot(p.1 - prev.1);
                arc.push(s);
                prev = p;
            }
        }
    }
}

/// Device-pixel bounds of a shape sprite including AA and shadow (`None` for glyph sprites / invalid shapes).
pub(crate) fn bounds(s: &Sprite, g: &Geo) -> Option<Rect> {
    Shape::of(s, g).map(|sh| sh.bounds())
}

/// Draw a shape sprite into `out` (`stride` px per row), only inside `clip` (and the window).
pub(crate) fn draw(s: &Sprite, g: &Geo, clip: Rect, out: &mut [u32], stride: usize, sc: &mut Scratch) {
    let Some(sh) = Shape::of(s, g) else { return };
    let r = sh.bounds().intersect(clip).intersect(Rect {
        x: 0,
        y: 0,
        w: g.w,
        h: g.h,
    });
    if r.is_empty() {
        return;
    }
    sh.arc_table(&mut sc.arc);
    // coverage over the clip plus a one-pixel halo for the blur
    let (hw, hh) = ((r.w + 2) as usize, (r.h + 2) as usize);
    sc.cov.clear();
    sc.cov.resize(hw * hh, 0.0);
    for j in 0..hh {
        for i in 0..hw {
            let (px, py) = ((r.x - 1 + i as i32) as f32 + 0.5, (r.y - 1 + j as i32) as f32 + 0.5);
            sc.cov[j * hw + i] = sh.coverage(px, py, &sc.arc);
        }
    }
    // shadow: box blur (3 taps) in x, then in y
    sc.tmp.clear();
    sc.tmp.resize(hw * hh, 0.0);
    for j in 0..hh {
        for i in 1..hw - 1 {
            sc.tmp[j * hw + i] = (sc.cov[j * hw + i - 1] + sc.cov[j * hw + i] + sc.cov[j * hw + i + 1]) / 3.0;
        }
    }
    let shadow_a = 0.7 * sh.alpha;
    let rgb = [sh.color >> 16 & 255, sh.color >> 8 & 255, sh.color & 255].map(|v| v as f32);
    for j in 1..hh - 1 {
        let row = (r.y + j as i32 - 1) as usize * stride;
        for i in 1..hw - 1 {
            let blur = (sc.tmp[(j - 1) * hw + i] + sc.tmp[j * hw + i] + sc.tmp[(j + 1) * hw + i]) / 3.0;
            let (sa, ca) = (shadow_a * blur, sh.alpha * sc.cov[j * hw + i]);
            if sa <= 0.0 && ca <= 0.0 {
                continue;
            }
            let o = &mut out[row + (r.x + i as i32 - 1) as usize];
            let mut c = [*o >> 16 & 255, *o >> 8 & 255, *o & 255].map(|v| v as f32);
            for (v, s) in c.iter_mut().zip(rgb) {
                *v *= 1.0 - sa; // black shadow underneath
                *v += (s - *v) * ca;
            }
            let q = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
            *o = 0xff00_0000 | q(c[0]) << 16 | q(c[1]) << 8 | q(c[2]);
        }
    }
}
