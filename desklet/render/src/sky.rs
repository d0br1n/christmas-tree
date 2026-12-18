//! The night sky (`paintSky`, `tree_xl.js:1813-1821`) as a pure function of the pixel: a vertical gradient plus the
//! moon's and the tree's radial glows, each flat inside its inner circle and fading linearly to nothing at the
//! outer one. Both axes of the browser canvas are scaled by the same factor (5/12), so circles stay circles and
//! every JS length is multiplied by `cw / 12`.

/// `[r, g, b]` of `#rrggbb`.
const fn hex(v: u32) -> [f32; 3] {
    [((v >> 16) & 255) as f32, ((v >> 8) & 255) as f32, (v & 255) as f32]
}

/// `addColorStop` list of the linear gradient.
const STOPS: [(f32, [f32; 3]); 5] = [
    (0.0, hex(0x03050f)),
    (0.45, hex(0x0a1230)),
    (0.70, hex(0x17244c)),
    (0.78, hex(0x1d2b57)),
    (1.0, hex(0x0b1026)),
];

struct Radial {
    cx: f32,
    cy: f32,
    r0: f32,
    r1: f32,
    inv: f32,
    alpha: f32,
    rgb: [f32; 3],
}

impl Radial {
    /// `createRadialGradient(cx, cy, r0, cx, cy, r1)` with `rgba(rgb, alpha)` fading to `rgba(rgb, 0)`; all in
    /// browser canvas px, `k` px per canvas px.
    fn new(k: f32, cx: f32, cy: f32, r0: f32, r1: f32, rgb: [f32; 3], alpha: f32) -> Radial {
        Radial {
            cx: cx * k,
            cy: cy * k,
            r0: r0 * k,
            r1: r1 * k,
            inv: 1.0 / ((r1 - r0) * k),
            alpha,
            rgb,
        }
    }

    #[inline]
    fn apply(&self, c: &mut [f32; 3], x: f32, y: f32) {
        let (dx, dy) = (x - self.cx, y - self.cy);
        let d2 = dx * dx + dy * dy;
        if d2 >= self.r1 * self.r1 {
            return;
        }
        let t = ((d2.sqrt() - self.r0) * self.inv).clamp(0.0, 1.0);
        let a = self.alpha * (1.0 - t);
        for (v, s) in c.iter_mut().zip(self.rgb) {
            *v = *v * (1.0 - a) + s * a;
        }
    }
}

pub(crate) struct Sky {
    /// The linear gradient at each pixel row's centre.
    lin: Vec<[f32; 3]>,
    moon: Radial,
    tree: Radial,
}

impl Sky {
    /// `cw`: device px per cell column (12 canvas px); `u`: a cell row in thirds of a device px (`5 × cw`);
    /// `rows`: grid rows; `h`: device rows.
    pub(crate) fn new(cw: i32, u: i32, rows: i32, h: i32) -> Sky {
        let k = cw as f32 / 12.0;
        let total = (u * rows) as f32 / 3.0; // canvas height in device px (833⅓ for the desklet)
        let lin = (0..h)
            .map(|y| {
                let v = (y as f32 + 0.5) / total;
                let i = STOPS.iter().position(|s| s.0 >= v).unwrap_or(STOPS.len() - 1).max(1);
                let ((p0, c0), (p1, c1)) = (STOPS[i - 1], STOPS[i]);
                let t = ((v - p0) / (p1 - p0)).clamp(0.0, 1.0);
                [0, 1, 2].map(|j| c0[j] + (c1[j] - c0[j]) * t)
            })
            .collect();
        Sky {
            lin,
            // moon: (136 CW, 13 CH), r 2 CH .. 22 CH, rgba(190,205,255,.20); tree glow: (80 CW, 52 CH), r 4 CH .. 55 CH,
            // rgba(255,190,110,.10), with CW = 12, CH = 20 canvas px
            moon: Radial::new(
                k,
                136.0 * 12.0,
                13.0 * 20.0,
                2.0 * 20.0,
                22.0 * 20.0,
                [190.0, 205.0, 255.0],
                0.20,
            ),
            tree: Radial::new(
                k,
                80.0 * 12.0,
                52.0 * 20.0,
                4.0 * 20.0,
                55.0 * 20.0,
                [255.0, 190.0, 110.0],
                0.10,
            ),
        }
    }

    /// Sky colour of device pixel `(x, y)`, sampled at its centre.
    #[inline]
    pub(crate) fn px(&self, x: i32, y: i32) -> u32 {
        let mut c = self.lin[y as usize];
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        self.moon.apply(&mut c, fx, fy);
        self.tree.apply(&mut c, fx, fy);
        let q = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
        q(c[0]) << 16 | q(c[1]) << 8 | q(c[2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(p: u32) -> u32 {
        (p >> 16 & 255) + (p >> 8 & 255) + (p & 255)
    }

    #[test]
    fn gradient_and_glows() {
        let s = Sky::new(5, 25, 100, 833);
        let top = s.px(5, 0);
        assert!(lum(top) < 60, "top is near black {top:06x}");
        // moon (680, 108): brighter than the same row far away
        assert!(lum(s.px(680, 108)) > lum(s.px(20, 108)) + 20);
        // the moon: flat inside its inner radius (2 cells = 16.7 px), gone beyond the outer one (22 cells = 183 px)
        let at = |d: f32| {
            let mut c = [10.0f32; 3];
            s.moon.apply(&mut c, s.moon.cx + d, s.moon.cy);
            c
        };
        assert_eq!(at(5.0), at(10.0));
        assert!(at(10.0)[2] > at(100.0)[2] && at(100.0)[2] > 10.0);
        assert_eq!(at(190.0), [10.0; 3]);
        // the tree glow brightens the centre against the same row further out
        assert!(lum(s.px(400, 433)) > lum(s.px(20, 433)));
    }
}
