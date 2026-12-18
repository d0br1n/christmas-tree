//! Generation of the sky-star list and the snowflake list (`tree_xl.js:1183-1196`).
//!
//! Only the *generation* lives here: both lists are built at `create()` time from the engine's one shared
//! `rng(SEED)` stream, in this order (sky stars first, then the three snow layers), and the hill pines of
//! `shadeBackground` draw from the same stream afterwards. Drawing the stars and snow is the frame code's job.

use crate::consts::{COLS, PERIOD, ROWS};
use crate::jsmath::{Rng, js_max, js_round, pow};

/// Number of sky stars (`for (n < 230)`), 5 draws each.
pub const SKY_STAR_COUNT: usize = 230;

/// A twinkling sky star (`skyStars[n]`).
#[derive(Clone, Debug, PartialEq)]
pub struct SkyStar {
    pub x: f64,
    pub y: f64,
    pub m: f64,
    pub ph: f64,
    pub sp: f64,
}

/// `skyStars`: 230 stars, 5 draws each (`x`, `y`, `m`, `ph`, `sp`, in the order of the object literal).
pub fn gen_sky_stars(r: &mut Rng) -> Vec<SkyStar> {
    (0..SKY_STAR_COUNT)
        .map(|_| {
            let x = (r.next() * COLS as f64).floor();
            let y = (pow(r.next(), 1.35) * 70.0).floor();
            let m = r.next();
            let ph = r.next();
            let sp = 1.0 + (r.next() * 3.0).floor();
            SkyStar { x, y, m, ph, sp }
        })
        .collect()
}

/// How a snowflake covers its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnowMode {
    Wrap,
    Fade,
}

/// One snowflake (`SNOW[n]`). `path` is only meaningful for `Fade` (JS: `undefined` for `Wrap`), `kk` only for
/// `Wrap` (JS: 0 for `Fade`).
#[derive(Clone, Debug, PartialEq)]
pub struct Flake {
    pub layer: u8,
    pub x0: f64,
    pub y0: f64,
    pub ph: f64,
    pub mode: SnowMode,
    pub kk: f64,
    pub path: Option<f64>,
    pub wrap: f64,
    pub sway_a: f64,
    pub sway_h: f64,
    pub drift: f64,
    pub col: [f64; 3],
    pub b: f64,
    pub size: f64,
}

/// `addSnow(n, layerId, vRows, sway, col)`: 9 draws per flake.
fn add_snow(out: &mut Vec<Flake>, r: &mut Rng, n: usize, layer: u8, v_rows: f64, sway: f64, col: [f64; 3]) {
    for _ in 0..n {
        let v = v_rows * (0.8 + 0.4 * r.next());
        let wrap = ROWS as f64 + 6.0;
        let (mode, kk, path) = if v * PERIOD >= wrap * 0.75 {
            (SnowMode::Wrap, js_max(1.0, js_round(v * PERIOD / wrap)), None)
        } else {
            (SnowMode::Fade, 0.0, Some(v * PERIOD))
        };
        let x0 = r.next() * COLS as f64;
        let y0 = r.next() * (if mode == SnowMode::Wrap { wrap } else { ROWS as f64 }) - 3.0;
        let ph = r.next();
        let sway_a = sway * (0.5 + r.next());
        let sway_h = 1.0 + (r.next() * 3.0).floor();
        let drift = (r.next() - 0.3) * 6.0;
        let b = 0.6 + 0.4 * r.next();
        let size = 1.0 + r.next() * 0.6;
        out.push(Flake {
            layer,
            x0,
            y0,
            ph,
            mode,
            kk,
            path,
            wrap,
            sway_a,
            sway_h,
            drift,
            col,
            b,
            size,
        });
    }
}

/// `SNOW`: far (260), mid (200) and near (60) layers, 9 draws per flake.
pub fn gen_snow(r: &mut Rng) -> Vec<Flake> {
    let mut snow = Vec::with_capacity(520);
    add_snow(&mut snow, r, 260, 0, 2.6, 0.8, [0.45, 0.52, 0.72]); // far: behind the tree
    add_snow(&mut snow, r, 200, 1, 6.0, 1.6, [0.78, 0.84, 0.96]); // mid: grid flakes in front
    add_snow(&mut snow, r, 60, 2, 12.0, 3.0, [0.95, 0.97, 1.0]); // near: off-grid sprites, big and fast
    snow
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sky stars (230 x 5) + snow (520 x 9) consume exactly 5830 draws at the default seed and period: the
    /// hill pines of `shadeBackground` start at draw 5831.
    #[test]
    fn stars_and_snow_consume_5830_draws() {
        let mut r = Rng::new(2026.0);
        let stars = gen_sky_stars(&mut r);
        assert_eq!(stars.len(), 230);
        assert_eq!(
            r.0,
            Rng::new(2026.0).0.wrapping_add(0x6D2B_79F5i32.wrapping_mul(230 * 5))
        );
        let snow = gen_snow(&mut r);
        assert_eq!(snow.len(), 520);
        let mut skip = Rng::new(2026.0);
        for _ in 0..5830 {
            skip.next();
        }
        assert_eq!(r.0, skip.0, "stream position after stars + snow");
        assert_eq!(230 * 5 + 520 * 9, 5830);
    }
}
