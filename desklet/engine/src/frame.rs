//! The animated frame (`tree_xl.js:1184-1206` snow / rays and `:1469-1660`, `frame()` and its helpers).
//!
//! A frame is the composed static grid plus everything that moves: twinkling sky stars, far / mid snow, the light
//! strings (blink pattern, colour, additive glow), tinsel shimmer, ornament and icicle glints, ground sparkles, the
//! star topper's sweep and rays, the UI's hover / selection rings and the painting brush cursor, then the near
//! snow as off-grid sprites. It is a pure function of (state, absolute frame, ui) apart from the reused buffers.
//!
//! The sky events (shooting stars, showers, aurora, see [`crate::sky`]) draw between the sky stars and the snow.
//!
//! `Core::frame` hands out a borrowed [`Frame`] whose grids live in buffers reused between calls, like the JS
//! `ach` / `afg` / `abg`. Only the cells a frame touched are restored on the next call.

use std::f64::consts::PI;

use crate::Core;
use crate::ambient::SnowMode;
use crate::color::{pack, tone, unpack};
use crate::compose::{BOLD, STAR_CX, STAR_CY, STAR_R, dir_glyph};
use crate::consts::{ASP, COLS, FPS, N, NFRAMES, PERIOD, ROWS, TAU};
use crate::jsmath::{clamp, cos, hash, js_max, js_min, js_round, mix, mix3, pow, sin, smooth};
use crate::ornaments::Sprite;
use crate::sky::SkyScratch;
use crate::state::LightMode;
use crate::strands::StrandKind;
use crate::strings::{Bulb, Pattern, bulb_color};

/// A light that the renderer blooms over the grid (`glows[]`: `[x, y, r, R, G, B, a]`).
#[derive(Clone, Debug, PartialEq)]
pub struct Glow {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub rgb: [u8; 3],
    pub a: f64,
}

/// One animated frame (`T.frame(...)`'s result). `ch` / `fg` / `bg` are the full grids (`fg` bit `0x1000000` =
/// bold, `bg` -1 = none); `touched` lists, in JS order, the cells that differ from the static layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub ch: Vec<u16>,
    pub fg: Vec<u32>,
    pub bg: Vec<i32>,
    pub touched: Vec<i32>,
    pub glows: Vec<Glow>,
    pub sprites: Vec<Sprite>,
    /// The loop frame (`absolute frame mod NFRAMES`, never negative).
    pub index: i64,
    /// Seconds into the loop (`index / FPS`).
    pub t: f64,
    /// The engine's compose counter.
    pub version: u32,
    /// The yaw the grids were composed at.
    pub yaw: f64,
}

/// What the editor shows on top of the scene. Ornament ids are 1-based, 0 = none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ui {
    pub selected: u32,
    pub hover: u32,
    /// The painting cursor: the brush profile of `kind` / `color` / `width` stamped at the pointer cell.
    pub brush: Option<BrushAt>,
    /// Suppress the sky events.
    pub no_events: bool,
    /// `ui.loop`: clip the sky events to a loop of this many frames (0 / `None`: the state's `sky_loop`).
    pub loop_len: Option<f64>,
    /// `ui.loopFrom`: the first frame of that loop (`None`: the state's `sky_loop_from`).
    pub loop_from: Option<f64>,
}

/// The brush cursor (`ui.brush`): pointer position in cells and the brush it paints with.
#[derive(Clone, Debug, PartialEq)]
pub struct BrushAt {
    pub col: f64,
    pub row: f64,
    pub kind: StrandKind,
    pub color: String,
    /// 0 = the state's tinsel width.
    pub width: u8,
}

/// A ground cell that sparkles (`groundGlints[]`).
#[derive(Clone, Debug)]
struct GroundGlint {
    i: usize,
    ph: f64,
    h: f64,
}

/// The reusable working state of `frame()` (the JS closure variables around `ach`).
#[derive(Debug, Default)]
pub(crate) struct FrameScratch {
    /// `stamp[i] == cur_stamp` <=> cell `i` was touched this frame.
    stamp: Vec<u32>,
    cur_stamp: u32,
    /// Cells touched this frame and, after the swap at the end, by the previous one.
    touched: Vec<i32>,
    prev_touched: Vec<i32>,
    /// Additive light per touched cell (`Float32Array`: every store rounds to f32).
    acc: Vec<f32>,
    ground_glints: Option<Vec<GroundGlint>>,
    /// The compose `version` the buffers were last copied from the static layer for.
    version: Option<u32>,
    /// The aurora's accumulators.
    sky: SkyScratch,
}

/// `BRUSH_BACK`: the dark backing of a brush cursor cell.
fn brush_back() -> i32 {
    pack([0.02, 0.03, 0.07]) as i32
}

/// `H(hz)`: an integer harmonic of the loop.
fn h(hz: f64) -> f64 {
    js_max(1.0, js_round(hz * PERIOD))
}

/// `wave(u, h, ph)`.
fn wave(u: f64, h: f64, ph: f64) -> f64 {
    0.5 + 0.5 * sin(TAU * (u * h + ph))
}

/// The drawing surface of one frame: the frame buffers, the scratch and the static layer they restore from.
pub(crate) struct Canvas<'a> {
    pub(crate) f: &'a mut Frame,
    s: &'a mut FrameScratch,
    sch: &'a [u16],
    sfg: &'a [u32],
    sbg: &'a [i32],
}

impl Canvas<'_> {
    /// `touch(i)`: first touch of a cell this frame resets it to the static layer and clears its light.
    pub(crate) fn touch(&mut self, i: usize) {
        if self.s.stamp[i] != self.s.cur_stamp {
            self.s.stamp[i] = self.s.cur_stamp;
            self.s.touched.push(i as i32);
            self.f.ch[i] = self.sch[i];
            self.f.fg[i] = self.sfg[i];
            self.f.bg[i] = self.sbg[i];
            self.s.acc[i * 3..i * 3 + 3].fill(0.0);
        }
    }

    /// `setCell(i, c, col, bold)`.
    pub(crate) fn set_cell(&mut self, i: usize, c: u16, col: [f64; 3], bold: bool) {
        self.touch(i);
        self.f.ch[i] = c;
        self.f.fg[i] = pack(col) | if bold { BOLD } else { 0 };
    }

    /// `addLight(cx, cy, rx, ry, col, k)`: a soft elliptical light, accumulated per cell.
    fn add_light(&mut self, cx: f64, cy: f64, rx: f64, ry: f64, col: [f64; 3], k: f64) {
        let mut y = (cy - ry).floor() as i64;
        while y as f64 <= cy + ry {
            let mut x = (cx - rx).floor() as i64;
            while x as f64 <= cx + rx {
                if x >= 0 && y >= 0 && x < COLS as i64 && y < ROWS as i64 {
                    let (dx, dy) = ((x as f64 - cx) / rx, (y as f64 - cy) / ry);
                    let d2 = dx * dx + dy * dy;
                    if d2 < 1.0 {
                        let f = (1.0 - d2) * (1.0 - d2) * k;
                        let i = y as usize * COLS + x as usize;
                        self.touch(i);
                        for c in 0..3 {
                            let a = &mut self.s.acc[i * 3 + c];
                            *a = (*a as f64 + col[c] * f) as f32;
                        }
                    }
                }
                x += 1;
            }
            y += 1;
        }
    }
}

/// `flakePos(f)`: where a flake is at loop phase `u`, and its fade.
fn flake_pos(f: &crate::ambient::Flake, u: f64) -> (f64, f64, f64) {
    let (mut x, y, alpha);
    match f.mode {
        SnowMode::Wrap => {
            y = ((f.y0 + u * f.kk * f.wrap) % f.wrap + f.wrap) % f.wrap - 3.0;
            x = f.x0 + f.drift * (y / f.wrap);
            alpha = 1.0;
        }
        SnowMode::Fade => {
            let q = (u + f.ph) % 1.0;
            y = f.y0 + q * f.path.expect("a fade flake has a path");
            x = f.x0 + f.drift * q;
            alpha = smooth(0.0, 0.12, q) * smooth(1.0, 0.85, q);
        }
    }
    x += f.sway_a * sin(TAU * (u * f.sway_h + f.ph));
    (((x % COLS as f64) + COLS as f64) % COLS as f64, y, alpha)
}

impl Core {
    /// `yawAt(fi)`: the yaw of loop frame `fi` (`state.yaw`, plus one turn per loop while spinning).
    pub fn yaw_at(&self, fi: i64) -> f64 {
        if self.state.spin {
            self.state.yaw + TAU * fi.rem_euclid(NFRAMES) as f64 / NFRAMES as f64
        } else {
            self.state.yaw
        }
    }

    /// `isSkyish(i)`: plain sky, a ground-layer cell that shows sky, or a blank hill cell.
    fn is_skyish(&self, i: usize) -> bool {
        self.layer[i] == 0 || self.layer[i] == 2 || (self.layer[i] == 1 && self.sch[i] == 32)
    }

    /// `bulbIntensity(b, u)`: how bright light `b` is at loop phase `u`.
    fn bulb_intensity(&self, b: &Bulb, u: f64) -> f64 {
        let mode = match self.state.light_mode {
            LightMode::Mixed => match b.pattern {
                Pattern::Chase => LightMode::Chase,
                Pattern::Twinkle => LightMode::Twinkle,
                Pattern::Pulse => LightMode::Pulse,
                Pattern::Warm => LightMode::Warm,
            },
            m => m,
        };
        match mode {
            LightMode::Chase => {
                let ph = ((b.idx as f64 / 4.0 - u * h(0.9)) % 1.0 + 1.0) % 1.0;
                0.12 + 0.88 * pow(0.5 + 0.5 * cos(TAU * ph), 3.0)
            }
            LightMode::Twinkle => {
                let slots = h(1.5);
                let (sl, id) = (u * slots, b.sid * 997 + b.idx as i32);
                let s0 = sl.floor();
                let fr = sl - s0;
                let lit = |s: f64| {
                    if hash(id, (s % slots) as i32, 5, 1) > 0.38 {
                        1.0
                    } else {
                        0.1
                    }
                };
                mix(lit(s0), lit(s0 + 1.0), smooth(0.6, 1.0, fr))
            }
            LightMode::Pulse => 0.15 + 0.85 * pow(wave(u, h(0.25), (b.idx % 2) as f64 * 0.5), 1.5),
            LightMode::Steady => 1.0,
            // 'warm' and the default case
            _ => 0.78 + 0.22 * wave(u, h(2.0) + b.sp as f64, b.ph),
        }
    }

    /// `drawSkyEvents(fa, ui)`: shooting stars, star showers and the aurora, a pure function of the absolute frame
    /// (see [`Core::draw_sky`]); it runs where the JS does (after the sky stars, before the snow).
    fn draw_sky_events(&self, cv: &mut Canvas, fa: i64, ui: Option<&Ui>) {
        let mut sky = std::mem::take(&mut cv.s.sky);
        self.draw_sky(cv, fa, ui, &mut sky);
        cv.s.sky = sky;
    }

    /// `frame(fi, ui)`: render the animated frame for absolute frame `fi` (any `i64`: the loop wraps with a
    /// negative-safe `mod NFRAMES`, the sky events use `fi` itself). The result borrows buffers that the next call
    /// reuses.
    pub fn frame(&mut self, fi: i64, ui: Option<&Ui>) -> &Frame {
        let fa = fi;
        let fi = fa.rem_euclid(NFRAMES);
        let yaw = self.yaw_at(fi);
        #[cfg(feature = "phase-timers")]
        let mut tt = std::time::Instant::now();
        self.ensure(yaw);
        #[cfg(feature = "phase-timers")]
        crate::compose::phase::mark(12, &mut tt);
        let mut f = std::mem::take(&mut self.frame_out);
        let mut s = std::mem::take(&mut self.frame_scratch);
        self.draw_frame(&mut f, &mut s, fa, fi, ui);
        #[cfg(feature = "phase-timers")]
        crate::compose::phase::mark(13, &mut tt);
        self.frame_out = f;
        self.frame_scratch = s;
        &self.frame_out
    }

    fn draw_frame(&self, f: &mut Frame, s: &mut FrameScratch, fa: i64, fi: i64, ui: Option<&Ui>) {
        let u = fi as f64 / NFRAMES as f64;
        let t = fi as f64 / FPS;
        if s.stamp.is_empty() {
            s.stamp = vec![0; N];
            s.acc = vec![0.0; N * 3];
        }
        if s.ground_glints.is_none() {
            let bg = &self.bg;
            s.ground_glints = Some(
                (0..N)
                    .filter(|&i| bg.layer[i] == 3 && bg.lit[i] as f64 > 0.55 && hash(i as i32, 7, 7, 7) < 0.05)
                    .map(|i| GroundGlint {
                        i,
                        ph: hash(i as i32, 1, 1, 1),
                        h: 1.0 + (hash(i as i32, 2, 2, 2) * 3.0).floor(),
                    })
                    .collect(),
            );
        }
        if s.version != Some(self.version) {
            f.ch.clone_from(&self.sch);
            f.fg.clone_from(&self.sfg);
            f.bg.clone_from(&self.sbg);
            s.version = Some(self.version);
            s.prev_touched.clear();
        }
        for &i in &s.prev_touched {
            let i = i as usize;
            f.ch[i] = self.sch[i];
            f.fg[i] = self.sfg[i];
            f.bg[i] = self.sbg[i];
        }
        s.cur_stamp = s.cur_stamp.wrapping_add(1);
        if s.cur_stamp == 0 {
            s.cur_stamp = 1;
        }
        s.touched.clear();
        f.glows.clear();
        f.sprites.clear();
        let ground_glints = s.ground_glints.take().expect("ground glints were just built");
        let mut cv = Canvas {
            f,
            s,
            sch: &self.sch,
            sfg: &self.sfg,
            sbg: &self.sbg,
        };

        // sky stars
        for st in &self.sky_stars {
            let i = (st.y * COLS as f64 + st.x) as usize;
            if self.layer[i] != 0 || self.sch[i] != 32 {
                continue;
            }
            let b = 0.2 + 0.8 * pow(wave(u, st.sp * h(0.25), st.ph), 2.5) * (0.35 + 0.65 * st.m);
            let c = if b > 0.8 {
                if st.m > 0.85 { 0x2726 } else { '+' as u16 }
            } else if b > 0.5 {
                '*' as u16
            } else if b > 0.3 {
                0xB7
            } else {
                '.' as u16
            };
            cv.set_cell(i, c, mix3([0.22, 0.27, 0.48], [1.0, 0.97, 0.9], b), b > 0.8);
        }
        // sky events: shooting stars, star showers, aurora (absolute-time schedule)
        self.draw_sky_events(&mut cv, fa, ui);
        // snow
        let snow_n = [260.0, 200.0, 60.0].map(|c| js_round(c * clamp(self.state.snow, 0.0, 1.0)));
        let mut seen = [0.0f64; 3];
        // far flakes
        for fl in &self.snow {
            if fl.layer == 0 {
                seen[0] += 1.0;
                if seen[0] - 1.0 < snow_n[0] {
                    self.draw_snow(&mut cv, fl, u);
                }
            }
        }
        // lights
        if self.state.lights {
            let br = clamp(self.state.brightness, 0.0, 1.6);
            for b in &self.bulbs {
                let inten = self.bulb_intensity(b, u) * br;
                let bc = bulb_color(&self.state, b.idx, b.sid, b.pattern);
                cv.set_cell(
                    b.i,
                    if inten > 0.45 { 0x25CF } else { 'o' as u16 },
                    mix3(
                        mix3(bc, [0.0, 0.0, 0.0], 0.6),
                        mix3(bc, [1.0, 1.0, 1.0], 0.35),
                        js_min(1.0, inten),
                    ),
                    inten > 0.45,
                );
                if inten > 0.2 {
                    cv.add_light(b.x as f64 + 0.5, b.y as f64 + 0.5, 4.2, 2.4, bc, 0.55 * inten);
                    cv.f.glows.push(Glow {
                        x: b.x as f64,
                        y: b.y as f64,
                        r: 3.2,
                        rgb: bc.map(|c| js_round(c * 255.0) as u8),
                        a: 0.30 * js_min(1.3, inten),
                    });
                }
            }
        } else {
            for b in &self.bulbs {
                cv.set_cell(b.i, 'o' as u16, [0.25, 0.26, 0.24], false);
            }
        }
        // tinsel shimmer
        for tc in &self.tinsel_cells {
            let g = pow(
                js_max(0.0, sin(TAU * (tc.pos as f64 / 23.0 - u * h(0.35) + tc.ph * 0.15))),
                10.0,
            );
            let k = js_min(1.0, g + pow(wave(u, h(1.1), tc.ph), 14.0) * 0.8);
            if k < 0.03 {
                continue;
            }
            cv.set_cell(
                tc.i,
                if !tc.fringe && k > 0.75 { '*' as u16 } else { tc.ch },
                mix3(tc.base, [1.0, 1.0, 0.92], k * 0.8),
                k > 0.4,
            );
        }
        // ornament + icicle glints
        for gc in &self.glint_cells {
            let k = pow(wave(u, h(0.3), gc.ph), 24.0);
            if k < 0.05 {
                continue;
            }
            let c = if k > 0.6 {
                if gc.ice { '+' as u16 } else { 0x2726 }
            } else {
                self.sch[gc.i]
            };
            cv.set_cell(gc.i, c, mix3(unpack(self.sfg[gc.i]), [1.0, 1.0, 1.0], k), true);
            if k > 0.5 {
                cv.f.glows.push(Glow {
                    x: (gc.i % COLS) as f64,
                    y: (gc.i / COLS) as f64,
                    r: 2.2,
                    rgb: [255, 255, 255],
                    a: 0.25 * k,
                });
            }
        }
        // ground sparkles
        for g in &ground_glints {
            if self.layer[g.i] != 3 {
                continue;
            }
            let k = pow(wave(u, g.h * h(0.2), g.ph), 30.0);
            if k < 0.1 {
                continue;
            }
            let base = if self.sfg[g.i] != 0 { self.sfg[g.i] } else { 0x8090b0 };
            cv.set_cell(
                g.i,
                if k > 0.6 { '+' as u16 } else { 0xB7 },
                mix3(unpack(base), [1.0, 1.0, 1.0], k),
                k > 0.6,
            );
        }
        // star topper: shimmer sweep, breathing rays, halo
        {
            let br = 0.75 + 0.25 * wave(u, h(0.25), 0.0);
            let sweep = (u * h(0.2)) % 1.0;
            for sc in &self.star_tpl {
                let (x, y) = ((sc.i % COLS) as f64, (sc.i / COLS) as f64);
                let d = ((x - STAR_CX) / ASP + (y - STAR_CY)) / (STAR_R * 2.5) + 0.5;
                let sw = pow(js_max(0.0, 1.0 - (d - (sweep * 1.6 - 0.3)).abs() * 5.0), 2.0);
                if sw < 0.05 {
                    continue;
                }
                cv.set_cell(sc.i, sc.ch, mix3(sc.base, [1.0, 1.0, 0.9], sw * 0.85), true);
            }
            for m in 0..8 {
                let a = m as f64 * PI / 4.0;
                let (len, main) = if m % 2 == 0 { (14.0, true) } else { (8.0, false) };
                let pul = if main {
                    wave(u, h(0.25), 0.0)
                } else {
                    wave(u, h(0.25), 0.5)
                };
                let len = len * (0.55 + 0.45 * pul);
                let (dx, dy) = (cos(a), sin(a));
                let g = dir_glyph(a);
                let mut q = STAR_R * 0.95;
                while q < STAR_R + len {
                    let (x, y) = ((STAR_CX + dx * q * ASP).floor(), (STAR_CY + dy * q).floor());
                    if x >= 0.0 && y >= 0.0 && x < COLS as f64 && y < ROWS as f64 {
                        let i = y as usize * COLS + x as usize;
                        if self.is_skyish(i) {
                            let fq = 1.0 - (q - STAR_R) / len;
                            let b = fq * (if main { 1.0 } else { 0.8 }) * (0.6 + 0.4 * pul);
                            if b >= 0.06 {
                                let c = if b > 0.5 {
                                    g
                                } else if fq > 0.25 {
                                    match g {
                                        b'|' => b':',
                                        b'-' => b'-',
                                        _ => b'.',
                                    }
                                } else {
                                    b'.'
                                };
                                cv.set_cell(i, c as u16, mix3([0.10, 0.12, 0.25], [1.0, 0.88, 0.55], b), b > 0.6);
                            }
                        }
                    }
                    q += 0.5;
                }
            }
            cv.f.glows.push(Glow {
                x: STAR_CX,
                y: STAR_CY,
                r: 26.0,
                rgb: [255, 205, 120],
                a: 0.20 * br,
            });
            cv.f.glows.push(Glow {
                x: STAR_CX,
                y: STAR_CY,
                r: 9.0,
                rgb: [255, 240, 200],
                a: 0.35 * br,
            });
        }
        // hover and selection: tint the ornament's cells, glow, outline
        if let Some(ui) = ui {
            for (is_sel, id) in [(false, ui.hover), (true, ui.selected)] {
                if id == 0 || (!is_sel && id == ui.selected) {
                    continue;
                }
                let Some(boxed) = i32::try_from(id).ok().and_then(|k| self.orn_box.get(&k)) else {
                    continue;
                };
                let cells: Vec<usize> = (0..N).filter(|&i| self.owner[i] as i64 == id as i64).collect();
                if cells.is_empty() {
                    continue;
                }
                let k = if is_sel {
                    0.32 + 0.18 * sin(TAU * fi as f64 / 12.0)
                } else {
                    0.22
                };
                for i in cells {
                    cv.touch(i);
                    if cv.f.ch[i] != 32 {
                        cv.f.fg[i] = pack(mix3(unpack(cv.f.fg[i]), [1.0, 0.97, 0.85], k)) | BOLD;
                    }
                }
                let (color, alpha, dash, width) = if is_sel {
                    (0xf3c94f, 0.95, vec![7.0, 5.0], 2.5)
                } else {
                    (0xe9edf7, 0.55, vec![3.0, 5.0], 1.5)
                };
                let (bx, by, rad, sprite) = match *boxed {
                    Sprite::Rect { x, y, w, h, .. } => (
                        x + w / 2.0,
                        y + h / 2.0,
                        h / 2.0,
                        Sprite::Rect {
                            x,
                            y,
                            w,
                            h,
                            alpha: Some(alpha),
                            color: Some(color),
                            width: Some(width),
                            dash,
                        },
                    ),
                    Sprite::Ring { x, y, rx, ry, .. } => (
                        x,
                        y,
                        ry,
                        Sprite::Ring {
                            x,
                            y,
                            rx,
                            ry,
                            alpha: Some(alpha),
                            color: Some(color),
                            width: Some(width),
                            dash,
                        },
                    ),
                    // ornament boxes are rings and rects only
                    _ => continue,
                };
                cv.f.glows.push(Glow {
                    x: bx - 0.5,
                    y: by - 0.5,
                    r: rad * 2.4,
                    rgb: [255, 225, 150],
                    a: if is_sel {
                        0.40 + 0.12 * sin(TAU * fi as f64 / 12.0)
                    } else {
                        0.26
                    },
                });
                cv.f.sprites.push(sprite);
            }
        }
        // mid flakes: grid cells in front of the tree
        for fl in &self.snow {
            if fl.layer == 1 {
                seen[1] += 1.0;
                if seen[1] - 1.0 < snow_n[1] {
                    self.draw_snow(&mut cv, fl, u);
                }
            }
        }
        // near flakes: off-grid sprites
        for fl in &self.snow {
            if fl.layer != 2 {
                continue;
            }
            seen[2] += 1.0;
            if seen[2] - 1.0 >= snow_n[2] {
                continue;
            }
            let (x, y, alpha) = flake_pos(fl, u);
            if y < -2.0 || y > ROWS as f64 + 1.0 || alpha * fl.b < 0.05 {
                continue;
            }
            cv.f.sprites.push(Sprite::Glyph {
                x,
                y,
                ch: '*',
                color: pack(mix3([0.6, 0.65, 0.8], fl.col, alpha * fl.b)),
                bg: None,
                alpha: alpha * fl.b,
                size: fl.size,
            });
        }
        // additive light on touched cells
        for n in 0..cv.s.touched.len() {
            let i = cv.s.touched[n] as usize;
            let o = i * 3;
            let (ar, ag, ab) = (cv.s.acc[o] as f64, cv.s.acc[o + 1] as f64, cv.s.acc[o + 2] as f64);
            if ar + ag + ab < 0.004 {
                continue;
            }
            if cv.f.ch[i] != 32 {
                let c = unpack(cv.f.fg[i]);
                cv.f.fg[i] = pack(tone([c[0] + ar * 0.9, c[1] + ag * 0.9, c[2] + ab * 0.9])) | (cv.f.fg[i] & BOLD);
            }
            if cv.f.bg[i] >= 0 {
                let bg = unpack(cv.f.bg[i] as u32);
                cv.f.bg[i] = pack([bg[0] + ar * 0.22, bg[1] + ag * 0.22, bg[2] + ab * 0.22]) as i32;
            }
        }
        // brush cursor (ui only): cell-aligned, drawn last so it shows the exact colours that will be painted
        if let Some(b) = ui.and_then(|u| u.brush.as_ref())
            && b.col.is_finite()
            && b.row.is_finite()
        {
            let pr = self.brush_profile(b.kind, &b.color, b.width);
            let (bx, by) = (b.col.floor(), b.row.floor());
            for q in &pr.cells {
                let (x, y) = (bx + q.dx as f64, by + q.dy as f64);
                if x < 0.0 || y < 0.0 || x >= COLS as f64 || y >= ROWS as f64 {
                    continue;
                }
                let i = y as usize * COLS + x as usize;
                cv.set_cell(i, q.ch as u32 as u16, unpack(q.color), q.bold);
                cv.f.bg[i] = brush_back(); // dark backing so the cursor's outline reads over busy branches
            }
            if let Some(g) = pr.glow
                && bx >= 0.0
                && by >= 0.0
                && bx < COLS as f64
                && by < ROWS as f64
            {
                cv.f.glows.push(Glow {
                    x: bx,
                    y: by,
                    r: 3.2,
                    rgb: g,
                    a: 0.45,
                });
            }
        }
        // the renderer only needs cells that differ from the static layer (light falloff touches many it leaves alone)
        std::mem::swap(&mut cv.s.touched, &mut cv.s.prev_touched);
        cv.f.touched.clear();
        for &i in &cv.s.prev_touched {
            let i = i as usize;
            if cv.f.ch[i] != self.sch[i] || cv.f.fg[i] != self.sfg[i] || cv.f.bg[i] != self.sbg[i] {
                cv.f.touched.push(i as i32);
            }
        }
        cv.f.index = fi;
        cv.f.t = t;
        cv.f.version = self.version;
        cv.f.yaw = self.composed_yaw;
        let s = cv.s;
        s.ground_glints = Some(ground_glints);
    }

    /// `drawSnow(f)`: a far or mid flake as a grid glyph, mixed with what is under it.
    fn draw_snow(&self, cv: &mut Canvas, fl: &crate::ambient::Flake, u: f64) {
        let (x, y, alpha) = flake_pos(fl, u);
        let (ix, iy) = (x.floor(), y.floor());
        if iy < 0.0 || iy >= ROWS as f64 {
            return;
        }
        let i = iy as usize * COLS + ix as usize;
        if fl.layer == 0 && !(self.is_skyish(i) || (self.layer[i] == 3 && iy < 84.0)) {
            return;
        }
        let (fr, b) = (y - iy, alpha * fl.b);
        if b < 0.08 {
            return;
        }
        let under = unpack(if cv.f.ch[i] == 32 { 0x0b1430 } else { cv.f.fg[i] });
        let c = if fr < 0.34 {
            '\'' as u16
        } else if fr < 0.67 {
            0xB7
        } else {
            '.' as u16
        };
        cv.set_cell(i, c, mix3(under, fl.col, b), false);
    }
}
