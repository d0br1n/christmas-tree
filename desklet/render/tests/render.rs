//! Renderer tests: the incremental paint must equal a fresh full paint bit for bit, and the damage rects must cover
//! every pixel that changed.

use engine::{Engine, EngineOptions, OrnamentSpec, Sprite, StatePatch, Ui};
use render::{Damage, DamageMode, Rect, Renderer};

const W: u32 = 800;
const H: u32 = 833;

fn new_engine() -> Engine {
    Engine::new(EngineOptions::default())
}

fn renderer() -> Renderer {
    Renderer::new(W, H)
}

fn inside(d: &Damage, x: usize, y: usize) -> bool {
    d.rects
        .iter()
        .any(|r: &Rect| (r.x..r.x + r.w).contains(&(x as i32)) && (r.y..r.y + r.h).contains(&(y as i32)))
}

fn area(d: &Damage) -> i64 {
    d.rects.iter().map(|r| i64::from(r.w) * i64::from(r.h)).sum()
}

/// Pixels of `a` and `b` that differ, as `(x, y)`.
fn diff(a: &[u32], b: &[u32]) -> Vec<(usize, usize)> {
    assert_eq!(a.len(), b.len());
    (0..a.len())
        .filter(|&i| a[i] != b[i])
        .map(|i| (i % W as usize, i / W as usize))
        .collect()
}

/// A selection / hover / brush overlay (ring + rect sprites, dashes) and a glyph sprite with a background.
fn extras(n: i64) -> Vec<Sprite> {
    let k = n as f64;
    vec![
        Sprite::Ring {
            x: 60.0 + k * 0.37,
            y: 40.0,
            rx: 4.0,
            ry: 3.0,
            alpha: Some(0.95),
            color: Some(0xf3c94f),
            width: Some(2.5),
            dash: vec![7.0, 5.0],
        },
        Sprite::Rect {
            x: 90.0,
            y: 30.0 + k * 0.5,
            w: 9.0,
            h: 6.0,
            alpha: Some(0.55),
            color: Some(0xe9edf7),
            width: Some(1.5),
            dash: vec![3.0, 5.0],
        },
        Sprite::Dot {
            x: 70.0,
            y: 60.0 + k * 0.21,
            r: 0.5,
            alpha: None,
            color: None,
            width: None,
            dash: vec![],
        },
        Sprite::Glyph {
            x: 20.3 + k * 0.7,
            y: 20.6 + k * 0.4,
            ch: '*',
            color: 0xffffff,
            bg: Some(0x203060),
            alpha: 0.8,
            size: 1.37,
        },
    ]
}

#[test]
fn incremental_equals_full_repaint() {
    let mut eng = new_engine();
    let mut inc = renderer();
    let mut distinct = 0;
    let mut last: Vec<u32> = Vec::new();
    for fi in 0..60 {
        inc.draw(&mut eng, fi, None, &[]);
        let mut fresh = renderer();
        fresh.draw(&mut eng, fi, None, &[]);
        let bad = diff(inc.pixels(), fresh.pixels());
        assert!(
            bad.is_empty(),
            "frame {fi}: {} pixels differ, first {:?}",
            bad.len(),
            &bad[..bad.len().min(5)]
        );
        if inc.pixels() != last.as_slice() {
            distinct += 1;
        }
        last = inc.pixels().to_vec();
    }
    assert!(
        distinct >= 50,
        "the animation actually changes the picture ({distinct} of 60 frames differ)"
    );
}

/// The same with the editor overlay (rings, rects, dashes, a glyph sprite with a fill) coming and going.
#[test]
fn incremental_equals_full_repaint_with_overlays() {
    let mut eng = new_engine();
    let mut inc = renderer();
    for fi in 0..30 {
        let ui = Ui {
            selected: if fi % 7 < 4 { 4 } else { 0 },
            hover: 9,
            ..Ui::default()
        };
        let extra = if fi % 5 == 4 { Vec::new() } else { extras(fi) };
        inc.draw(&mut eng, fi, Some(&ui), &extra);
        let mut fresh = renderer();
        fresh.draw(&mut eng, fi, Some(&ui), &extra);
        let bad = diff(inc.pixels(), fresh.pixels());
        assert!(
            bad.is_empty(),
            "frame {fi}: {} pixels differ, first {:?}",
            bad.len(),
            &bad[..bad.len().min(5)]
        );
    }
}

#[test]
fn damage_covers_every_changed_pixel() {
    let mut eng = new_engine();
    let mut r = renderer();
    r.draw(&mut eng, 0, None, &[]);
    let mut changed_frames = 0;
    for fi in 1..60 {
        let before = r.pixels().to_vec();
        let ui = (fi % 9 == 0).then(|| Ui {
            selected: 4,
            ..Ui::default()
        });
        let extra = if fi % 4 == 0 { extras(fi) } else { Vec::new() };
        let d = r.draw(&mut eng, fi, ui.as_ref(), &extra);
        let bad = diff(&before, r.pixels());
        assert!(!d.rects.is_empty(), "frame {fi}: an animated frame has damage");
        assert!(!bad.is_empty(), "frame {fi}: consecutive frames differ");
        changed_frames += 1;
        let outside: Vec<_> = bad.iter().filter(|&&(x, y)| !inside(&d, x, y)).collect();
        assert!(
            outside.is_empty(),
            "frame {fi}: {} changed pixels outside the damage, first {:?}",
            outside.len(),
            &outside[..outside.len().min(5)]
        );
        for rc in &d.rects {
            assert!(
                rc.w > 0 && rc.h > 0 && rc.x >= 0 && rc.y >= 0 && rc.x + rc.w <= W as i32 && rc.y + rc.h <= H as i32
            );
        }
    }
    assert_eq!(changed_frames, 59);
}

/// `DamageMode::Bounds` reports the bounding box of the tile damage, and draws the same pixels.
#[test]
fn bounds_only_damage_is_the_bounding_box() {
    let (mut e1, mut e2) = (new_engine(), new_engine());
    let (mut tiles, mut bounds) = (renderer(), renderer());
    bounds.set_damage_mode(DamageMode::Bounds);
    for fi in 0..30 {
        let d1 = tiles.draw(&mut e1, fi, None, &[]);
        let d2 = bounds.draw(&mut e2, fi, None, &[]);
        let bb = d1.rects.iter().fold(None::<Rect>, |b, r| {
            Some(b.map_or(*r, |b| {
                let (x0, y0) = (b.x.min(r.x), b.y.min(r.y));
                let (x1, y1) = ((b.x + b.w).max(r.x + r.w), (b.y + b.h).max(r.y + r.h));
                Rect {
                    x: x0,
                    y: y0,
                    w: x1 - x0,
                    h: y1 - y0,
                }
            }))
        });
        assert_eq!(d2.rects, bb.into_iter().collect::<Vec<_>>(), "frame {fi}");
        assert!(tiles.pixels() == bounds.pixels(), "frame {fi}: pixels differ");
    }
}

#[test]
fn damage_is_small_when_still() {
    let mut eng = new_engine();
    let mut r = renderer();
    r.draw(&mut eng, 239, None, &[]); // warm-up: the first paint is a full repaint and fills the atlas
    let total = i64::from(W) * i64::from(H);
    let mut sum = 0.0;
    for fi in 0..240 {
        let d = r.draw(&mut eng, fi, None, &[]);
        sum += area(&d) as f64 / total as f64;
    }
    let mean = sum / 240.0;
    assert!(
        mean < 0.35,
        "mean damaged area over 240 default frames = {:.1} % of the window (budget 35 %)",
        mean * 100.0
    );
}

#[test]
fn first_draw_is_a_full_repaint() {
    let mut eng = new_engine();
    let mut r = renderer();
    let d = r.draw(&mut eng, 0, None, &[]);
    assert_eq!(area(&d), i64::from(W) * i64::from(H));
    assert_eq!(r.pixels().len(), (W * H) as usize);
    assert!(r.pixels().iter().all(|&p| p >> 24 == 0xff), "opaque");
}

#[test]
fn same_input_same_pixels() {
    let (mut e1, mut e2) = (new_engine(), new_engine());
    let (mut r1, mut r2) = (renderer(), renderer());
    for fi in [0, 1, 2, 17, 74, 75, 203, 4] {
        r1.draw(&mut e1, fi, None, &[]);
        r2.draw(&mut e2, fi, None, &[]);
        assert!(r1.pixels() == r2.pixels(), "frame {fi}");
    }
}

/// The desklet resumes after the decorator drew with the same engine: ornaments, snow and the UI changed under it.
#[test]
fn two_renderers_one_engine() {
    let mut eng = new_engine();
    let mut a = renderer();
    for fi in 0..20 {
        a.draw(&mut eng, fi, None, &[]);
    }
    let mut b = renderer();
    let ui = Ui {
        brush: Some(engine::BrushAt {
            col: 80.0,
            row: 50.0,
            kind: engine::StrandKind::Tinsel,
            color: "gold".into(),
            width: 0,
        }),
        ..Ui::default()
    };
    for fi in 100..110 {
        b.draw(&mut eng, fi, Some(&ui), &[]);
    }
    let spec = OrnamentSpec::default();
    assert!(eng.add_ornament(&spec, 80.0, 45.0).is_some(), "an ornament was added");
    eng.set(StatePatch {
        snow: Some(0.9),
        ..StatePatch::default()
    });
    b.draw(&mut eng, 111, None, &[]);
    let d = a.draw(&mut eng, 21, None, &[]);
    let mut fresh = renderer();
    fresh.draw(&mut eng, 21, None, &[]);
    let bad = diff(a.pixels(), fresh.pixels());
    assert!(
        bad.is_empty(),
        "{} pixels differ, first {:?}",
        bad.len(),
        &bad[..bad.len().min(5)]
    );
    assert!(area(&d) > 0);
}

fn assert_same_as_fresh(r: &Renderer, eng: &mut Engine, fi: i64, what: &str) {
    let mut fresh = renderer();
    fresh.draw(eng, fi, None, &[]);
    let bad = diff(r.pixels(), fresh.pixels());
    assert!(
        bad.is_empty(),
        "{what}: {} pixels differ, first {:?}",
        bad.len(),
        &bad[..bad.len().min(5)]
    );
}

/// The static grid changes under the renderer: a few cells (an ornament, a setting) or a new view angle repaint
/// the cells that changed; every result must equal a fresh paint.
#[test]
fn static_changes_repaint_exactly() {
    let mut eng = new_engine();
    let mut r = renderer();
    for fi in 0..3 {
        r.draw(&mut eng, fi, None, &[]);
    }
    let id = eng.add_ornament(&OrnamentSpec::default(), 80.0, 45.0);
    assert!(id.is_some());
    let d = r.draw(&mut eng, 3, None, &[]);
    assert!(
        area(&d) < i64::from(W) * i64::from(H) * 6 / 10,
        "an ornament does not repaint the window"
    );
    assert_same_as_fresh(&r, &mut eng, 3, "ornament added");
    eng.remove_ornament(id.unwrap());
    r.draw(&mut eng, 4, None, &[]);
    assert_same_as_fresh(&r, &mut eng, 4, "ornament removed");
    eng.set(StatePatch {
        tinsel: Some(false),
        icicles: Some(false),
        ..StatePatch::default()
    });
    r.draw(&mut eng, 5, None, &[]);
    assert_same_as_fresh(&r, &mut eng, 5, "tinsel and icicles off");
    eng.set(StatePatch {
        yaw: Some(0.4),
        ..StatePatch::default()
    });
    // a new view repaints only the cells it changed (not the whole window, as `syncStatic` does), and the damage
    // still covers every pixel that changed
    let before = r.pixels().to_vec();
    let d = r.draw(&mut eng, 6, None, &[]);
    for (x, y) in diff(&before, r.pixels()) {
        assert!(inside(&d, x, y), "yaw: changed pixel ({x}, {y}) outside the damage");
    }
    assert_same_as_fresh(&r, &mut eng, 6, "yaw");
    eng.set(StatePatch {
        spin: Some(true),
        ..StatePatch::default()
    });
    for fi in 7..12 {
        r.draw(&mut eng, fi * 9, None, &[]);
        assert_same_as_fresh(&r, &mut eng, fi * 9, "spin");
    }
}

/// The soft-mask margins really contain every glyph the engine can draw (a bigger overflow would be clipped).
#[test]
fn glyph_overflow_fits_the_margins() {
    let mut atlas = render::Atlas::new(5.0, 25.0 / 3.0);
    let chars: Vec<char> = ('!'..='~').chain("¦°·∞●✦".chars()).collect();
    for &ch in &chars {
        for bold in [false, true] {
            for phase in 0..3u8 {
                let m = atlas.get(ch, bold, 1.0, phase).clone();
                if m.w == 0 {
                    continue;
                }
                let bottom = (f64::from(phase) * 25.0 / 3.0).fract() + 25.0 / 3.0;
                let (left, right) = (-m.ox, m.ox + m.w as i32 - 5);
                let (top, below) = (-m.oy, m.oy + m.h as i32 - bottom.ceil() as i32);
                assert!(
                    left <= render::MARGIN_L
                        && right <= render::MARGIN_R
                        && top <= render::MARGIN_T
                        && below <= render::MARGIN_B,
                    "{ch:?} bold={bold} phase={phase} overflows by l{left} r{right} t{top} b{below}"
                );
            }
        }
    }
}

/// Every sprite has its own continuous size, but the atlas only gets one entry per 0.1 px of font size (and phase).
#[test]
fn sprite_sizes_are_quantised() {
    let mut eng = new_engine();
    let mut r = renderer();
    r.draw(&mut eng, 7, None, &[]);
    let base = r.cached_masks();
    // 400 sizes from 1.0 to 1.28 = 5.4 px of font: 54 steps of 0.1 px; one row phase
    for k in 0..400 {
        let s = Sprite::Glyph {
            x: 10.0 + f64::from(k) * 0.3,
            y: 10.0,
            ch: '*',
            color: 0xffffff,
            bg: None,
            alpha: 1.0,
            size: 1.0 + f64::from(k) * 0.0007,
        };
        r.draw(&mut eng, 7, None, std::slice::from_ref(&s));
    }
    let added = r.cached_masks() - base;
    assert!(
        (50..=60).contains(&added),
        "{added} atlas masks for 400 distinct sizes (expected about 55)"
    );
    // and the snowy sky: dozens of flake sizes, a bounded atlas
    eng.set(StatePatch {
        snow: Some(1.0),
        ..StatePatch::default()
    });
    for fi in 0..120 {
        r.draw(&mut eng, fi, None, &[]);
    }
    assert!(
        r.cached_masks() < 600,
        "{} masks after 120 snowy frames",
        r.cached_masks()
    );
}

/// Shape sprites draw something where they are and nothing elsewhere.
#[test]
fn shapes_draw_inside_their_bounds_only() {
    let mut eng = new_engine();
    let mut r = renderer();
    r.draw(&mut eng, 7, None, &[]);
    let before = r.pixels().to_vec();
    let extra = [
        Sprite::Ring {
            x: 30.0,
            y: 70.0,
            rx: 5.0,
            ry: 4.0,
            alpha: None,
            color: Some(0xff0000),
            width: None,
            dash: vec![],
        },
        Sprite::Rect {
            x: 120.0,
            y: 70.0,
            w: 10.0,
            h: 6.0,
            alpha: None,
            color: Some(0x00ff00),
            width: Some(3.0),
            dash: vec![4.0, 2.0],
        },
        Sprite::Dot {
            x: 150.0,
            y: 20.0,
            r: 1.0,
            alpha: Some(0.5),
            color: Some(0x0000ff),
            width: None,
            dash: vec![],
        },
    ];
    let d = r.draw(&mut eng, 7, None, &extra);
    let bad = diff(&before, r.pixels());
    assert!(bad.len() > 100, "the shapes are visible ({} px)", bad.len());
    assert!(bad.iter().all(|&(x, y)| inside(&d, x, y)));
    // ring: red ink right on the ellipse (30 + 5 cells = 175 px, 70 rows = 583 px), none in its middle
    let px = |x: usize, y: usize| r.pixels()[y * W as usize + x];
    let on = px(30 * 5 + 5 * 5, 70 * 25 / 3);
    assert!(on >> 16 & 255 > 100, "{on:08x}");
    assert_eq!(px(30 * 5, 70 * 25 / 3), before[(70 * 25 / 3) * W as usize + 150]);
    // erased again: the picture is back to the plain frame
    r.draw(&mut eng, 7, None, &[]);
    assert!(diff(&before, r.pixels()).is_empty());
}

/// Drawing into lent memory gives the same pictures (still, then turning), and taking the buffer back keeps the
/// picture.
#[test]
fn lent_output_draws_the_same() {
    let (mut e1, mut e2) = (new_engine(), new_engine());
    let (mut own, mut lent) = (renderer(), renderer());
    own.draw(&mut e1, 0, None, &[]);
    lent.draw(&mut e2, 0, None, &[]);
    let mut mem = vec![0u32; (W * H) as usize];
    // SAFETY: `mem` outlives the lending (reclaimed below) and is not touched while lent
    unsafe { lent.lend_output(std::ptr::NonNull::new(mem.as_mut_ptr()).unwrap()) };
    for fi in 1..20 {
        own.draw(&mut e1, fi, None, &[]);
        lent.draw(&mut e2, fi, None, &[]);
        assert!(own.pixels() == lent.pixels(), "frame {fi}");
        if fi == 10 {
            for e in [&mut e1, &mut e2] {
                e.set(StatePatch {
                    spin: Some(true),
                    ..StatePatch::default()
                });
            }
        }
    }
    lent.reclaim_output();
    assert!(mem.as_slice() == own.pixels(), "the lent memory holds the picture");
    own.draw(&mut e1, 20, None, &[]);
    lent.draw(&mut e2, 20, None, &[]);
    assert!(own.pixels() == lent.pixels(), "after reclaim");
}

/// `DamageMode::Bands` reports non-overlapping rectangles inside the window that cover every damaged tile (the
/// `Tiles` damage) and so every changed pixel, and draws the same pixels; still, then turning.
#[test]
fn band_damage_covers_the_tiles() {
    let modes = [
        DamageMode::Bands {
            height: 64,
            gap: i32::MAX,
        },
        DamageMode::Bands { height: 16, gap: 32 },
        DamageMode::Bands { height: 4, gap: 0 },
    ];
    for mode in modes {
        let (mut e1, mut e2) = (new_engine(), new_engine());
        let (mut tiles, mut bands) = (renderer(), renderer());
        bands.set_damage_mode(mode);
        for fi in 0..40 {
            if fi == 20 {
                for e in [&mut e1, &mut e2] {
                    e.set(StatePatch {
                        spin: Some(true),
                        ..StatePatch::default()
                    });
                }
            }
            let before = bands.pixels().to_vec();
            let d1 = tiles.draw(&mut e1, fi, None, &[]);
            let d2 = bands.draw(&mut e2, fi, None, &[]);
            assert!(tiles.pixels() == bands.pixels(), "{mode:?} frame {fi}: pixels differ");
            let mut cover = vec![false; (W * H) as usize];
            for r in &d2.rects {
                assert!(r.w > 0 && r.h > 0 && r.x >= 0 && r.y >= 0 && r.x + r.w <= W as i32 && r.y + r.h <= H as i32);
                for y in r.y..r.y + r.h {
                    let row = y as usize * W as usize;
                    cover[row + r.x as usize..row + (r.x + r.w) as usize].fill(true);
                }
            }
            let covered = cover.iter().filter(|&&c| c).count() as i64;
            assert_eq!(covered, area(&d2), "{mode:?} frame {fi}: rectangles overlap");
            for r in &d1.rects {
                for y in r.y..r.y + r.h {
                    for x in r.x..r.x + r.w {
                        assert!(
                            cover[y as usize * W as usize + x as usize],
                            "{mode:?} frame {fi}: tile not covered"
                        );
                    }
                }
            }
            for (x, y) in diff(&before, bands.pixels()) {
                assert!(
                    cover[y * W as usize + x],
                    "{mode:?} frame {fi}: changed pixel not covered"
                );
            }
        }
    }
}

/// A whole turn of the spinning tree, frame after frame: every frame equals a fresh paint, and its damage covers
/// every pixel that changed.
#[test]
fn spinning_frames_equal_fresh_paint() {
    let mut eng = new_engine();
    eng.set(StatePatch {
        spin: Some(true),
        ..StatePatch::default()
    });
    let mut inc = renderer();
    inc.draw(&mut eng, 0, None, &[]);
    for fi in 1..=240 {
        let before = inc.pixels().to_vec();
        let d = inc.draw(&mut eng, fi, None, &[]);
        let outside = diff(&before, inc.pixels())
            .into_iter()
            .filter(|&(x, y)| !inside(&d, x, y))
            .count();
        assert_eq!(outside, 0, "frame {fi}: changed pixels outside the damage");
        let mut fresh = renderer();
        fresh.draw(&mut eng, fi, None, &[]);
        let bad = diff(inc.pixels(), fresh.pixels());
        assert!(
            bad.is_empty(),
            "frame {fi}: {} pixels differ from a fresh paint",
            bad.len()
        );
    }
}
