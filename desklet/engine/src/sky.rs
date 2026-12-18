//! Sky events (`tree_xl.js:1207-1468`): shooting stars, star showers and the aurora.
//!
//! Everything is a pure function of (settings, absolute frame index, seed): time is cut into fixed slots per event
//! type and hashing a slot's index decides whether it holds an event and all of that event's parameters, so any
//! frame renders without history. Events only draw on plain sky cells, so the tree, hills, moon and ground occlude
//! them. The manual triggers of the JS (`trigger`, `state.skyTriggers`) are not ported.
//!
//! The absolute frame is an `i64` (~3.6e10 in production). Slot indices and seeds are carried as `f64` (every
//! value is an exact integer well inside 2^53) and enter [`hash`] through [`to_int32`], exactly like the JS
//! `| 0` in `hash` itself, so the wrap-around is the same as V8's and never saturates.

use serde::{Deserialize, Serialize};

use crate::Core;
use crate::color::{pack, tone, unpack};
use crate::consts::{ASP, COLS, N, ROWS, TAU};
use crate::frame::{Canvas, Ui};
use crate::jsmath::{acos, cos, exp, hash, hypot, js_max, js_min, js_round, mix3, pow, sin, smooth, to_int32};
use crate::state::SkyRate;

/// `SKY_RATES[rate]`: slot lengths (frames) and the chance that a slot holds an event.
struct Rates {
    m_slot: f64,
    m_p: f64,
    s_slot: f64,
    s_p: f64,
    a_slot: f64,
    a_p: f64,
}

fn rates(r: SkyRate) -> Rates {
    match r {
        // shooting star ~33 s / shower ~5 min / aurora ~10 min
        SkyRate::Rare => Rates {
            m_slot: 80.0,
            m_p: 0.101,
            s_slot: 1200.0,
            s_p: 0.18,
            a_slot: 2400.0,
            a_p: 0.175,
        },
        // ~26 s / ~2.4 min / ~3.5 min
        SkyRate::Sometimes => Rates {
            m_slot: 80.0,
            m_p: 0.128,
            s_slot: 1200.0,
            s_p: 0.41,
            a_slot: 2400.0,
            a_p: 0.57,
        },
        // ~22 s / ~65 s / ~105 s
        SkyRate::Often => Rates {
            m_slot: 80.0,
            m_p: 0.152,
            s_slot: 600.0,
            s_p: 0.46,
            a_slot: 1400.0,
            a_p: 0.67,
        },
    }
}

/// Meteors per star shower (min, max): ~8-16 in flight at the peak.
const SHOWER_METEORS: [f64; 2] = [70.0, 90.0];
/// Launch window of a shower in frames (8..12 s).
const SHOWER_FRAMES: [f64; 2] = [160.0, 240.0];
/// Share of launches spread evenly over the window (the rest follow a sine: lower = peakier).
const SHOWER_EVEN: f64 = 0.35;

/// The kind of a scheduled event (`skySchedule`'s `type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkyKind {
    Meteor,
    Shower,
    Aurora,
}

/// One entry of [`Core::sky_schedule`] (`{type, start, dur?, meteors?}`): `dur` is absent for a single meteor,
/// `meteors` is the meteor count of a shower.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkyEventInfo {
    pub kind: SkyKind,
    pub start: i64,
    pub dur: Option<i64>,
    pub meteors: Option<usize>,
}

/// `hs(a, b, c, d)`: `hash(a, b, c, (d | 0) + (SEED | 0) * 977)`. The `+` is a JS number sum (exact here, well below
/// 2^53) that `hash` then reduces with `| 0`.
fn hs(seed: i32, a: f64, b: f64, c: f64, d: f64) -> f64 {
    hash(
        to_int32(a),
        to_int32(b),
        to_int32(c),
        to_int32(to_int32(d) as f64 + seed as f64 * 977.0),
    )
}

/// A glyph as the grid stores it.
fn gl(c: char) -> u16 {
    c as u16
}

#[derive(Clone, Debug)]
struct Meteor {
    start: i64,
    dur: i64,
    x0: f64,
    y0: f64,
    dx: f64,
    dy: f64,
    speed: f64,
    len: f64,
    bright: f64,
    head: u16,
    tint: f64,
    spark: f64,
}

/// The `o` argument of `meteorFrom`: parameters a shower fixes itself.
#[derive(Default)]
struct MeteorOpts {
    x0: Option<f64>,
    y0: Option<f64>,
    ang: Option<f64>,
    dur: Option<f64>,
    speed: Option<f64>,
    len: Option<f64>,
    bright: Option<f64>,
}

/// `meteorFrom(s1, s2, start, o)`: one meteor from two seeds; `start` in absolute frames.
fn meteor_from(seed: i32, s1: f64, s2: f64, start: i64, o: MeteorOpts) -> Meteor {
    let h = |c: f64| hs(seed, s1, s2, c, 1.0);
    let x0 = o.x0.unwrap_or_else(|| 6.0 + h(6.0) * 148.0);
    // mostly heads into the open sky
    let left = h(3.0) < 0.15 + 0.7 * x0 / 160.0;
    // 13..55 deg below horizontal
    let ang = o.ang.unwrap_or_else(|| 0.22 + h(4.0) * 0.75);
    let a = if left && o.ang.is_none() {
        std::f64::consts::PI - ang
    } else {
        ang
    };
    let dur = o.dur.unwrap_or_else(|| js_round(14.0 + h(5.0) * 18.0));
    let y0 = o.y0.unwrap_or_else(|| 1.0 + pow(h(7.0), 1.3) * 38.0);
    Meteor {
        start,
        dur: dur as i64,
        x0,
        y0,
        dx: cos(a),
        dy: sin(a) / ASP,
        speed: o.speed.unwrap_or_else(|| 1.6 + h(8.0) * 2.4),
        len: o.len.unwrap_or_else(|| 12.0 + h(9.0) * 20.0),
        bright: o.bright.unwrap_or_else(|| 0.7 + h(10.0) * 0.3),
        head: if h(11.0) < 0.35 { gl('@') } else { gl('*') },
        tint: h(12.0),
        spark: 0.45 + h(13.0) * 0.3,
    }
}

/// `openSky(x, y)`, analytically (independent of yaw / tree settings, so a shower stays a pure function of its
/// seed): screen margins, the tree cone + star, the moon and the hills.
fn open_sky(x: f64, y: f64) -> bool {
    x >= 1.0
        && x < COLS as f64 - 1.0
        && (0.0..58.0).contains(&y)
        && (x - 80.0).abs() >= 6.0 + 0.62 * js_max(0.0, y - 3.0)
        && !((x - 80.0).abs() < 14.0 && y < 10.0)
        && !(x > 121.0 && x < 150.0 && y > 2.0 && y < 22.0)
}

#[derive(Clone, Debug)]
struct Shower {
    start: i64,
    dur: i64,
    ms: Vec<Meteor>,
}

/// `showerFrom(s1, s2, start)`: many meteors streaming across the sky, all travelling to the same side but each
/// at its own descent angle (10..65 degrees), each with its own start point, time, speed, length and brightness.
fn shower_from(seed: i32, s1: f64, s2: f64, start: i64) -> Shower {
    let d = js_round(SHOWER_FRAMES[0] + hs(seed, s1, s2, 20.0, 2.0) * (SHOWER_FRAMES[1] - SHOWER_FRAMES[0]));
    let right = hs(seed, s1, s2, 21.0, 2.0) < 0.5;
    let n = js_round(SHOWER_METEORS[0] + hs(seed, s1, s2, 25.0, 2.0) * (SHOWER_METEORS[1] - SHOWER_METEORS[0]));
    let mut ms = Vec::with_capacity(n as usize);
    let mut j = 0.0;
    while j < n {
        let h = |q: f64| hs(seed, s1, s2 + j * 131.0, 30.0 + q, 3.0);
        // mostly ~sin: builds up, peaks, tails off
        let frac = if h(7.0) < SHOWER_EVEN {
            h(0.0)
        } else {
            acos(1.0 - 2.0 * h(0.0)) / std::f64::consts::PI
        };
        let t0 = start + js_round(d * frac) as i64;
        let dd = 0.175 + h(1.0) * 0.96;
        // own angle 10..65 deg below horizontal, same side for all
        let a = if right { dd } else { std::f64::consts::PI - dd };
        let (mut x0, mut y0) = (0.0, 0.0);
        // anywhere in the upper/middle open sky
        for tries in 0..8 {
            let hh = |q: f64| hs(seed, s1, s2 + j * 131.0 + tries as f64 * 7919.0, 40.0 + q, 3.0);
            x0 = 2.0 + hh(1.0) * (COLS as f64 - 4.0);
            y0 = pow(hh(2.0), 1.15) * 42.0;
            if open_sky(x0, y0) {
                break;
            }
        }
        ms.push(meteor_from(
            seed,
            s1 * 7.0 + j,
            s2 + 5.0,
            t0,
            MeteorOpts {
                ang: Some(a),
                x0: Some(x0),
                y0: Some(y0),
                dur: Some(js_round(12.0 + h(3.0) * 12.0)),
                speed: Some(1.6 + h(4.0) * 2.4),
                len: Some(8.0 + h(5.0) * 14.0),
                bright: Some(0.65 + h(6.0) * 0.35),
            },
        ));
        j += 1.0;
    }
    Shower {
        start,
        dur: d as i64 + 30,
        ms,
    }
}

#[derive(Clone, Debug)]
struct Ribbon {
    y0: f64,
    x0: f64,
    hw: f64,
    bright: f64,
    hgt: f64,
    a1: f64,
    k1: f64,
    w1: f64,
    p1: f64,
    a2: f64,
    k2: f64,
    w2: f64,
    p2: f64,
    kh: f64,
    wh: f64,
    ph: f64,
    rf: [f64; 3],
    rw: [f64; 3],
    rp: [f64; 3],
    drift: f64,
}

#[derive(Clone, Debug)]
struct Aurora {
    start: i64,
    dur: i64,
    fin: i64,
    fout: i64,
    ribbons: Vec<Ribbon>,
    violet: f64,
}

/// `auroraFrom(s1, s2, start)`.
fn aurora_from(seed: i32, s1: f64, s2: f64, start: i64) -> Aurora {
    let h = |q: f64| hs(seed, s1, s2, 50.0 + q, 4.0);
    let fin = js_round(80.0 + h(0.0) * 50.0);
    let hold = js_round(500.0 + h(1.0) * 300.0);
    let fout = js_round(100.0 + h(2.0) * 70.0);
    let nr = if h(3.0) < 0.55 { 3 } else { 2 };
    let mut ribbons = Vec::with_capacity(nr);
    for r in 0..nr {
        let r = r as f64;
        let g = |q: f64| hs(seed, s1, s2 + r * 17.0, 70.0 + q, 5.0);
        ribbons.push(Ribbon {
            y0: 25.0 + h(4.0) * 6.0 - r * (5.0 + g(0.0) * 4.0),
            x0: 20.0 + g(1.0) * 120.0,
            hw: 45.0 + g(2.0) * 45.0,
            bright: if r == 0.0 { 1.0 } else { 0.6 + g(3.0) * 0.3 },
            hgt: 13.0 + g(4.0) * 11.0 - r * 2.0,
            a1: 2.0 + g(5.0) * 3.5,
            k1: 0.035 + g(6.0) * 0.04,
            w1: (0.010 + g(7.0) * 0.012) * (if g(8.0) < 0.5 { -1.0 } else { 1.0 }),
            p1: g(9.0) * TAU,
            a2: 0.8 + g(10.0) * 1.6,
            k2: 0.11 + g(11.0) * 0.08,
            w2: 0.018 + g(12.0) * 0.02,
            p2: g(13.0) * TAU,
            kh: 0.05 + g(14.0) * 0.05,
            wh: 0.008 + g(15.0) * 0.01,
            ph: g(16.0) * TAU,
            rf: [0.55 + g(17.0) * 0.5, 1.3 + g(18.0) * 0.6, 2.4 + g(19.0) * 0.9],
            rw: [0.02 + g(20.0) * 0.03, -0.03 - g(21.0) * 0.03, 0.05 + g(22.0) * 0.05],
            rp: [g(23.0) * TAU, g(24.0) * TAU, g(25.0) * TAU],
            drift: (g(26.0) - 0.5) * 0.05,
        });
    }
    Aurora {
        start,
        dur: fin as i64 + hold as i64 + fout as i64,
        fin: fin as i64,
        fout: fout as i64,
        ribbons,
        violet: 0.6 + h(5.0) * 0.4,
    }
}

enum Event {
    Meteor(Meteor),
    Shower(Shower),
    Aurora(Aurora),
}

/// The slot indices `floor(lo / slot) ..= floor(hi / slot)` as the `f64`s the hashes take. The counter is an `i64`,
/// so the loop ends whatever the frame (an `f64` counter stops advancing past 2^53).
fn slots(lo: f64, hi: f64, slot: f64) -> impl Iterator<Item = f64> {
    ((lo / slot).floor() as i64..=(hi / slot).floor() as i64).map(|k| k as f64)
}

/// The slots `skySchedule(f0, f1)` visits: from `floor(f0 / slot) - 1` while `k * slot < f1`.
fn schedule_slots(f0: f64, f1: f64, slot: f64) -> impl Iterator<Item = f64> {
    (((f0 / slot).floor() as i64).saturating_sub(1)..)
        .take_while(move |&k| (k as f64) * slot < f1)
        .map(|k| k as f64)
}

/// `autoEvents(fa, out, kinds)` with every kind on: the auto events whose lifetime touches absolute frame `fa`.
fn auto_events(seed: i32, rate: SkyRate, fa: i64, out: &mut Vec<Event>) {
    let r = rates(rate);
    let fa = fa as f64;
    for k in slots(fa - 110.0, fa, r.m_slot) {
        if hs(seed, k, 1.0, 1.0, 0.0) < r.m_p {
            let st = k * r.m_slot + (hs(seed, k, 1.0, 2.0, 0.0) * r.m_slot).floor();
            out.push(Event::Meteor(meteor_from(
                seed,
                k,
                101.0,
                st as i64,
                MeteorOpts::default(),
            )));
            // sometimes two close together
            if hs(seed, k, 1.0, 3.0, 0.0) < 0.2 {
                let st2 = st + js_round(12.0 + hs(seed, k, 1.0, 4.0, 0.0) * 50.0);
                out.push(Event::Meteor(meteor_from(
                    seed,
                    k,
                    202.0,
                    st2 as i64,
                    MeteorOpts::default(),
                )));
            }
        }
    }
    for k in slots(fa - 300.0, fa, r.s_slot) {
        if hs(seed, k, 2.0, 1.0, 0.0) < r.s_p {
            let st = k * r.s_slot + (hs(seed, k, 2.0, 2.0, 0.0) * (r.s_slot - 300.0)).floor();
            out.push(Event::Shower(shower_from(seed, k, 303.0, st as i64)));
        }
    }
    for k in slots(fa - 1150.0, fa, r.a_slot) {
        if hs(seed, k, 3.0, 1.0, 0.0) < r.a_p {
            let st = k * r.a_slot + (hs(seed, k, 3.0, 2.0, 0.0) * (r.a_slot - 1150.0)).floor();
            out.push(Event::Aurora(aurora_from(seed, k, 404.0, st as i64)));
        }
    }
}

const METEOR_TINTS: [[f64; 3]; 4] = [[1.0, 0.96, 0.86], [0.85, 0.92, 1.0], [1.0, 0.9, 0.7], [0.8, 1.0, 0.9]];

/// `slopeGlyph(dx, dy)`.
fn slope_glyph(dx: f64, dy: f64) -> u16 {
    let s = dy.abs() / js_max(1e-6, dx.abs());
    if s < 0.22 {
        gl('-')
    } else if s > 1.7 {
        gl('|')
    } else if (dx > 0.0) == (dy > 0.0) {
        gl('\\')
    } else {
        gl('/')
    }
}

const AU_STOPS: [(f64, [f64; 3]); 6] = [
    (0.0, [0.78, 1.00, 0.84]),
    (0.08, [0.25, 1.00, 0.50]),
    (0.34, [0.12, 0.95, 0.55]),
    (0.50, [0.12, 0.80, 0.80]),
    (0.66, [0.52, 0.40, 1.00]),
    (1.0, [0.95, 0.28, 0.80]),
];

/// `auColor(q, violet)`.
fn au_color(q: f64, violet: f64) -> [f64; 3] {
    for k in 1..AU_STOPS.len() {
        if q <= AU_STOPS[k].0 {
            let (q0, c0) = AU_STOPS[k - 1];
            let (q1, c1) = AU_STOPS[k];
            let c = mix3(c0, c1, (q - q0) / (q1 - q0));
            return if q > 0.5 { mix3([0.12, 0.8, 0.8], c, violet) } else { c };
        }
    }
    AU_STOPS[AU_STOPS.len() - 1].1
}

/// `auroraLevel(a, fa, envLoop)`.
fn aurora_level(a: &Aurora, fa: i64, env_loop: f64) -> f64 {
    let age = fa - a.start;
    if age < 0 || age >= a.dur {
        return 0.0;
    }
    let age = age as f64;
    smooth(0.0, a.fin as f64, age) * (1.0 - smooth((a.dur - a.fout) as f64, a.dur as f64, age)) * env_loop
}

/// The aurora's per-cell accumulators (`auR/auG/auB/auI` are `Float32Array`s: every store rounds to f32) and the
/// list of cells it touched. Kept between frames, all-zero outside `draw_aurora`.
#[derive(Debug, Default)]
pub(crate) struct SkyScratch {
    au_r: Vec<f32>,
    au_g: Vec<f32>,
    au_b: Vec<f32>,
    au_i: Vec<f32>,
    au_list: Vec<usize>,
}

impl SkyScratch {
    fn ensure(&mut self) {
        if self.au_i.is_empty() {
            self.au_r = vec![0.0; N];
            self.au_g = vec![0.0; N];
            self.au_b = vec![0.0; N];
            self.au_i = vec![0.0; N];
        }
    }

    /// `addc(i, I, c)`.
    fn addc(&mut self, i: usize, intensity: f64, c: [f64; 3]) {
        if self.au_i[i] == 0.0 {
            self.au_list.push(i);
        }
        let add = |slot: &mut f32, v: f64| *slot = (*slot as f64 + v) as f32;
        add(&mut self.au_i[i], intensity);
        add(&mut self.au_r[i], c[0] * intensity);
        add(&mut self.au_g[i], c[1] * intensity);
        add(&mut self.au_b[i], c[2] * intensity);
    }
}

impl Core {
    /// `skySchedule(f0, f1)`: the auto events that start in `[f0, f1)` (for statistics and tests), by start frame.
    pub fn sky_schedule(&self, f0: i64, f1: i64) -> Vec<SkyEventInfo> {
        let seed = self.seed as i32;
        let r = rates(self.state.sky_rate);
        let (f0f, f1f) = (f0 as f64, f1 as f64);
        let mut out = Vec::new();
        for k in schedule_slots(f0f, f1f, r.m_slot) {
            if hs(seed, k, 1.0, 1.0, 0.0) < r.m_p {
                let st = k * r.m_slot + (hs(seed, k, 1.0, 2.0, 0.0) * r.m_slot).floor();
                out.push(SkyEventInfo {
                    kind: SkyKind::Meteor,
                    start: st as i64,
                    dur: None,
                    meteors: None,
                });
                if hs(seed, k, 1.0, 3.0, 0.0) < 0.2 {
                    out.push(SkyEventInfo {
                        kind: SkyKind::Meteor,
                        start: (st + js_round(12.0 + hs(seed, k, 1.0, 4.0, 0.0) * 50.0)) as i64,
                        dur: None,
                        meteors: None,
                    });
                }
            }
        }
        for k in schedule_slots(f0f, f1f, r.s_slot) {
            if hs(seed, k, 2.0, 1.0, 0.0) < r.s_p {
                let st = k * r.s_slot + (hs(seed, k, 2.0, 2.0, 0.0) * (r.s_slot - 300.0)).floor();
                let e = shower_from(seed, k, 303.0, st as i64);
                out.push(SkyEventInfo {
                    kind: SkyKind::Shower,
                    start: e.start,
                    dur: Some(e.dur),
                    meteors: Some(e.ms.len()),
                });
            }
        }
        for k in schedule_slots(f0f, f1f, r.a_slot) {
            if hs(seed, k, 3.0, 1.0, 0.0) < r.a_p {
                let st = k * r.a_slot + (hs(seed, k, 3.0, 2.0, 0.0) * (r.a_slot - 1150.0)).floor();
                let e = aurora_from(seed, k, 404.0, st as i64);
                out.push(SkyEventInfo {
                    kind: SkyKind::Aurora,
                    start: e.start,
                    dur: Some(e.dur),
                    meteors: None,
                });
            }
        }
        out.retain(|e| e.start >= f0 && e.start < f1);
        out.sort_by_key(|e| e.start); // stable, like Array.prototype.sort
        out
    }

    /// `skyOK(i)`: plain sky.
    fn sky_ok(&self, i: usize) -> bool {
        self.layer[i] == 0 && self.sch[i] == 32
    }

    /// `drawMeteor(m, fa, env)`.
    fn draw_meteor(&self, cv: &mut Canvas, m: &Meteor, fa: i64, env: f64) {
        let age = fa - m.start;
        if age < 0 || age >= m.dur {
            return;
        }
        let agef = age as f64;
        let tau = agef / m.dur as f64;
        let travelled = m.speed * agef;
        let b = m.bright * env * smooth(0.0, 0.18, tau) * (1.0 - smooth(0.62, 1.0, tau));
        if b < 0.02 {
            return;
        }
        let hx = m.x0 + m.dx * travelled;
        let hy = m.y0 + m.dy * travelled * 1.0;
        let len = js_min(m.len * (0.4 + 0.6 * smooth(0.0, 0.35, tau)), travelled + 0.5);
        let col = mix3(METEOR_TINTS[(m.tint * 4.0).floor() as usize], [1.0, 1.0, 1.0], 0.25);
        let sg = slope_glyph(m.dx, m.dy);
        // unit step of one column-width along the path
        let dl = hypot(&[m.dx, m.dy * ASP]);
        let (ux, uy) = (m.dx / dl, m.dy / dl);
        let mut last_i = -1i64;
        let mut cells: Vec<(usize, f64)> = Vec::new();
        let mut s = 0.0;
        while s <= len {
            let (x, y) = ((hx - ux * s).floor(), (hy - uy * s).floor());
            if x >= 0.0 && y >= 0.0 && x < COLS as f64 && y < ROWS as f64 {
                let i = y as i64 * COLS as i64 + x as i64;
                if i != last_i {
                    last_i = i;
                    cells.push((i as usize, s / js_max(len, 1e-6)));
                }
            }
            s += 0.45;
        }
        // tail first, head last
        for k in (0..cells.len()).rev() {
            let (i, q) = cells[k];
            if !self.sky_ok(i) {
                continue;
            }
            let hv = hash(i as i32, to_int32(m.start as f64), 3, 9);
            let f = b * pow(1.0 - q, 1.05);
            if f < 0.05 {
                continue;
            }
            if k == 0 {
                let sparkle = tau > m.spark && tau < m.spark + 0.12;
                let ch = if sparkle { 0x2726 } else { m.head };
                cv.set_cell(i, ch, mix3(col, [1.0, 1.0, 1.0], if sparkle { 0.6 } else { 0.2 }), true);
                cv.f.bg[i] = pack(mix3([0.03, 0.05, 0.10], col, (if sparkle { 0.55 } else { 0.32 }) * b)) as i32;
                continue;
            }
            let ch = if q < 0.3 {
                sg
            } else if q < 0.65 {
                if sg == gl('-') {
                    if hv < 0.5 { gl('~') } else { gl('-') }
                } else if hv < 0.6 {
                    sg
                } else {
                    gl('-')
                }
            } else if hv < 0.45 {
                gl('.')
            } else if hv < 0.75 {
                gl('\'')
            } else {
                gl('`')
            };
            cv.set_cell(
                i,
                ch,
                mix3([0.10, 0.13, 0.26], col, js_min(1.0, f * 1.15)),
                q < 0.35 && f > 0.45,
            );
            if q < 0.18 {
                cv.f.bg[i] = pack(mix3([0.03, 0.05, 0.10], col, 0.14 * f)) as i32;
            }
        }
    }

    /// `drawAurora(a, fa, E)`: accumulated per cell over its ribbons, then turned into ray glyphs with dark fills.
    fn draw_aurora(&self, cv: &mut Canvas, sc: &mut SkyScratch, a: &Aurora, fa: i64, e: f64) {
        if e < 0.01 {
            return;
        }
        sc.ensure();
        let t = (fa - a.start) as f64;
        sc.au_list.clear();
        for r in &a.ribbons {
            for x in 0..COLS {
                let xf = x as f64;
                let ext = smooth(r.hw, r.hw * 0.45, (xf - r.x0 - r.drift * t).abs());
                if ext <= 0.01 {
                    continue;
                }
                let mut ray = 0.0;
                for k in 0..3 {
                    let wgt = if k == 0 {
                        0.5
                    } else if k == 1 {
                        0.3
                    } else {
                        0.2
                    };
                    ray += (0.5 + 0.5 * sin(r.rf[k] * xf + r.rw[k] * t + r.rp[k])) * wgt;
                }
                // rays with dark gaps + fine streaks
                ray = 0.3
                    + 0.85 * pow(ray, 1.9)
                    + 0.2
                        * hash(
                            x as i32,
                            to_int32(r.p1 * 1000.0),
                            to_int32((t / 9.0 + xf * 0.37).floor()),
                            4,
                        );
                let patch = 0.45
                    + 0.55
                        * pow(
                            0.5 + 0.5 * sin(0.043 * xf - 0.0045 * t + r.ph) * sin(0.017 * xf + 0.003 * t + r.p2),
                            0.8,
                        );
                let bb = e * ext * r.bright * ray * patch * 1.15;
                if bb < 0.03 {
                    continue;
                }
                let yb = r.y0 + r.a1 * sin(r.k1 * xf + r.w1 * t + r.p1) + r.a2 * sin(r.k2 * xf - r.w2 * t + r.p2);
                // bright rays reach higher
                let hgt = r.hgt * (0.62 + 0.24 * sin(r.kh * xf + r.wh * t + r.ph) + 0.3 * js_min(1.0, ray - 0.3));
                let y_top = js_max(0.0, (yb - hgt).floor()) as i64;
                let y_bot = js_min(ROWS as f64 - 1.0, (yb + 1.6).floor()) as i64;
                for y in y_top..=y_bot {
                    let i = y as usize * COLS + x;
                    if self.layer[i] != 0 {
                        continue;
                    }
                    let d = yb - (y as f64 + 0.5);
                    if d < 0.0 {
                        // faint pink lower fringe
                        let inten = bb * 0.5 * (1.0 + d / 1.6);
                        if inten > 0.01 {
                            sc.addc(i, inten, [1.0, 0.36, 0.6]);
                        }
                        continue;
                    }
                    let q = d / hgt;
                    let prof = (if q < 0.05 {
                        0.85 + q / 0.05 * 0.6
                    } else {
                        1.45 * exp(-1.45 * (q - 0.05))
                    }) * (1.0 - smooth(0.6, 1.0, q))
                        + 0.24 * smooth(0.42, 0.62, q) * (1.0 - smooth(0.82, 1.0, q));
                    // shimmer travelling up the rays
                    let pulse = 0.82 + 0.18 * sin(0.09 * t - 0.75 * y as f64 + 0.4 * xf);
                    sc.addc(i, bb * prof * pulse, au_color(q, a.violet));
                }
            }
        }
        for n in 0..sc.au_list.len() {
            let i = sc.au_list[n];
            let inten = sc.au_i[i] as f64;
            let v = js_min(1.2, inten);
            // quantised: fewer distinct colours to paint
            let c = [
                js_round(sc.au_r[i] as f64 / inten * 24.0) / 24.0,
                js_round(sc.au_g[i] as f64 / inten * 24.0) / 24.0,
                js_round(sc.au_b[i] as f64 / inten * 24.0) / 24.0,
            ];
            sc.au_i[i] = 0.0;
            sc.au_r[i] = 0.0;
            sc.au_g[i] = 0.0;
            sc.au_b[i] = 0.0;
            // moon / hills / tree in front
            if self.sch[i] != 32 {
                continue;
            }
            let hv = hash(i as i32, 5, 11, 3);
            let vq = js_round(v * 16.0) / 16.0;
            let star_here = cv.f.ch[i] != 32;
            // soft edges: thin out the faint glyphs
            if v < 0.2 && hv > v * 5.5 {
                continue;
            }
            let ch = if v > 0.85 {
                gl('|')
            } else if v > 0.6 {
                if hv < 0.75 { gl('|') } else { gl('!') }
            } else if v > 0.42 {
                if hv < 0.6 { gl('!') } else { gl('|') }
            } else if v > 0.3 {
                if hv < 0.6 { gl(':') } else { gl('!') }
            } else if v > 0.19 {
                if hv < 0.5 {
                    gl(';')
                } else if hv < 0.8 {
                    gl(':')
                } else {
                    gl('\'')
                }
            } else if hv < 0.5 {
                gl('\'')
            } else if hv < 0.8 {
                gl('`')
            } else {
                gl('.')
            };
            if star_here && v < 0.45 {
                // a star behind a thin curtain: keep it, dimmed and tinted
                let (star_ch, star_fg) = (cv.f.ch[i], cv.f.fg[i]);
                cv.set_cell(
                    i,
                    star_ch,
                    mix3(mix3(unpack(star_fg), [0.0, 0.0, 0.0], 0.45), c, v),
                    false,
                );
            } else {
                let m = 0.42 + 0.95 * vq;
                cv.set_cell(i, ch, tone([c[0] * m, c[1] * m, c[2] * m]), v > 0.62);
            }
            if v > 0.22 {
                let k = js_min(1.0, (vq - 0.15) * 0.5);
                cv.f.bg[i] = pack([
                    0.03 * (1.0 - k) + c[0] * k,
                    0.05 * (1.0 - k) + c[1] * k,
                    0.10 * (1.0 - k) + c[2] * k * 0.95,
                ]) as i32;
            }
        }
    }

    /// `tintGround(E)`: faint green light on the snow and hill crests (a fixed sparse set of glyph cells).
    fn tint_ground(&self, cv: &mut Canvas, e: f64) {
        let cells = self.ground_tint.get_or_init(|| {
            (0..N)
                .filter(|&i| {
                    (self.bg.layer[i] == 2 || self.bg.layer[i] == 3)
                        && self.bg.ch[i] != 32
                        && hash(i as i32, 3, 5, 8) < 0.55
                })
                .map(|i| i as u32)
                .collect()
        });
        let k = 0.22 * e;
        for &i in cells {
            let i = i as usize;
            if self.layer[i] != 2 && self.layer[i] != 3 {
                continue;
            }
            let (ch, fg) = (cv.f.ch[i], cv.f.fg[i]);
            let c = unpack(fg);
            cv.set_cell(
                i,
                ch,
                [c[0] * (1.0 - k * 0.4), js_min(1.0, c[1] + k * 0.55), c[2] + k * 0.15],
                (fg & 0x100_0000) != 0,
            );
        }
    }

    /// `drawSkyEvents(fa, ui)`: a pure function of the absolute frame. `ui.no_events` suppresses it; a loop length
    /// (`ui.loop_len` or `state.sky_loop`) clips to the events of `[A, A + L)` and fades them at the seam.
    pub(crate) fn draw_sky(&self, cv: &mut Canvas, fa: i64, ui: Option<&Ui>, sc: &mut SkyScratch) {
        if ui.is_some_and(|u| u.no_events) {
            return;
        }
        // `ui && ui.loop ? Math.round(ui.loop) : state.skyLoop | 0`
        let loop_l = match ui.and_then(|u| u.loop_len).filter(|v| *v != 0.0 && !v.is_nan()) {
            Some(v) => js_round(v) as i64,
            None => to_int32(self.state.sky_loop as f64) as i64,
        };
        let a0 = match ui.and_then(|u| u.loop_from) {
            Some(v) => js_round(v) as i64,
            None => to_int32(self.state.sky_loop_from as f64) as i64,
        };
        let t = if loop_l > 0 {
            a0.saturating_add(fa.saturating_sub(a0).rem_euclid(loop_l))
        } else {
            fa
        };
        let seed = self.seed as i32;
        let mut evs = Vec::new();
        if self.state.sky_events {
            auto_events(seed, self.state.sky_rate, t, &mut evs);
        }
        let in_clip = |s: i64, d: i64| loop_l <= 0 || (s >= a0 && s.saturating_add(d) <= a0.saturating_add(loop_l));
        let clip_env = if loop_l > 0 {
            smooth(0.0, 30.0, t.saturating_sub(a0) as f64)
                * smooth(
                    0.0,
                    30.0,
                    a0.saturating_add(loop_l).saturating_sub(1).saturating_sub(t) as f64,
                )
        } else {
            1.0
        };
        // aurora first (behind the meteors)
        let mut a_e = 0.0;
        for ev in &evs {
            if let Event::Aurora(a) = ev {
                let e = aurora_level(a, t, clip_env);
                if e > 0.01 {
                    self.draw_aurora(cv, sc, a, t, e);
                    a_e = js_max(a_e, e);
                }
            }
        }
        if a_e > 0.01 {
            self.tint_ground(cv, a_e);
        }
        for ev in &evs {
            match ev {
                Event::Meteor(m) => {
                    if in_clip(m.start, m.dur) {
                        self.draw_meteor(cv, m, t, 1.0);
                    }
                }
                Event::Shower(sh) => {
                    if t < sh.start || t >= sh.start + sh.dur + 30 {
                        continue;
                    }
                    for m in &sh.ms {
                        if in_clip(m.start, m.dur) {
                            self.draw_meteor(cv, m, t, 1.0);
                        }
                    }
                }
                Event::Aurora(_) => {}
            }
        }
    }
}
