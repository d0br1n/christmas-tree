//! Behaviour tests of the public `Engine`: the determinism / state / strand / brush / colour / pop-in checks of
//! `xl/build.js` (sections 1-9), plus the save file.

use std::collections::HashMap;

use engine::strands::StrandKind;
use engine::{
    BrushAt, Engine, EngineOptions, Frame, ORN_COLOR_NAMES, ORNAMENT_TYPES, OrnType, Ornament, OrnamentPatch,
    OrnamentSpec, SaveFile, StatePatch, Ui,
};
use serde_json::{Value, json};

/// What `build.js` `snap()` compares: the three grids plus the glow and sprite lists.
#[derive(Clone, Debug, PartialEq)]
struct Snap {
    ch: Vec<u16>,
    fg: Vec<u32>,
    bg: Vec<i32>,
    glows: Vec<engine::frame::Glow>,
    sprites: Vec<engine::ornaments::Sprite>,
}

fn snap(f: &Frame) -> Snap {
    Snap {
        ch: f.ch.clone(),
        fg: f.fg.clone(),
        bg: f.bg.clone(),
        glows: f.glows.clone(),
        sprites: f.sprites.clone(),
    }
}

fn new_engine() -> Engine {
    Engine::new(EngineOptions::default())
}

fn patch(v: Value) -> StatePatch {
    serde_json::from_value(v).expect("state patch")
}

fn set(e: &mut Engine, v: Value) {
    e.set(patch(v));
}

fn frame_snap(e: &mut Engine, fi: i64) -> Snap {
    snap(e.frame(fi, None))
}

const FRAMES: i64 = engine::consts::NFRAMES;

// ---------------------------------------------------------------------------------------------- 1. - 4.

/// Section 1: `frame(i)` does not depend on the order of calls; with sky events off it loops every `frames`.
#[test]
fn call_order_independence_and_loop_closure() {
    let mut e = new_engine();
    let a1 = frame_snap(&mut e, 17);
    e.frame(203, None);
    e.frame(5, None);
    assert_eq!(frame_snap(&mut e, 17), a1, "frame(17) depends on call order");
    set(&mut e, json!({"skyEvents": false}));
    assert_eq!(
        frame_snap(&mut e, 17 + FRAMES),
        frame_snap(&mut e, 17),
        "frame(i) != frame(i + frames) with sky events off"
    );
}

/// Section 2: A fresh engine gives the same output.
#[test]
fn fresh_engine_same_output() {
    let mut a = new_engine();
    let mut b = new_engine();
    assert_eq!(frame_snap(&mut a, 17), frame_snap(&mut b, 17), "build not reproducible");
}

/// Section 3: Rotating and changing settings away and back gives identical frames.
#[test]
fn state_round_trip() {
    let mut e = new_engine();
    let a1 = frame_snap(&mut e, 17);
    set(&mut e, json!({"yaw": 1.1}));
    e.frame(3, None);
    set(&mut e, json!({"messy": 0.9}));
    e.frame(3, None);
    set(&mut e, json!({"yaw": 0.0, "messy": 0.3}));
    assert_eq!(frame_snap(&mut e, 17), a1, "state round trip changed the frame");
}

/// Section 4: Spin mode loops exactly.
#[test]
fn spin_loops_exactly() {
    let mut e = new_engine();
    set(&mut e, json!({"spin": true, "skyLoop": FRAMES}));
    let s1 = frame_snap(&mut e, 9);
    e.frame(100, None);
    assert_eq!(frame_snap(&mut e, 9 + FRAMES), s1, "spin loop");
}

// ---------------------------------------------------------------------------------------------- 5.

/// Section 5: Painted strands and the UI highlight: deterministic, and the UI never leaks into plain frames.
#[test]
fn strands_and_ui_do_not_leak() {
    let mut e = new_engine();
    let a1 = frame_snap(&mut e, 17);
    let st = e.begin_strand(StrandKind::Tinsel, "gold", None);
    let sl = e.begin_strand(StrandKind::Lights, "", None);
    for k in 0..24 {
        set(&mut e, json!({"yaw": k as f64 * 0.12}));
        e.frame(0, None);
        e.extend_strand(st, 80.0, 40.0 + k as f64 * 0.6);
        e.extend_strand(sl, 70.0, 56.0 + k as f64 * 0.3);
    }
    e.end_strand(st);
    e.end_strand(sl);
    set(&mut e, json!({"yaw": 0.0}));
    let pts = |e: &Engine, id: u32| e.strands().iter().find(|s| s.id == id).expect("strand kept").pts.len();
    assert!(
        pts(&e, st) >= 5 && pts(&e, sl) >= 5,
        "strand painting added too few points"
    );
    let p1 = frame_snap(&mut e, 33);
    let (sel, hov) = (e.ornaments()[3].id, e.ornaments()[4].id);
    let ui = Ui {
        selected: sel,
        hover: hov,
        ..Default::default()
    };
    let with_ui = snap(e.frame(33, Some(&ui)));
    assert_ne!(with_ui, p1, "the UI highlight drew nothing");
    assert_eq!(frame_snap(&mut e, 33), p1, "ui highlight leaked into frame()");
    let spec = OrnamentSpec {
        r: Some(2.0),
        ..Default::default()
    };
    assert!(
        e.snap_preview(&spec, 80.0, 50.0).is_some(),
        "no snap preview on the tree front"
    );
    let stats = e.stats();
    assert!(stats.bulbs > 0 && stats.tinsel > 0);
    e.clear_strands();
    e.frame(0, None);
    assert_eq!(frame_snap(&mut e, 17), a1, "clearing strands did not restore the frame");
}

// ---------------------------------------------------------------------------------------------- 6.

/// Section 6, tinsel width: the default (1) is the original look; same settings give identical frames, also on a fresh
/// engine.
#[test]
fn tinsel_width() {
    let mut e = new_engine();
    let a1 = frame_snap(&mut e, 17);
    assert_eq!(e.state().tinsel_width, 1);
    let nt1 = e.stats().tinsel;
    set(&mut e, json!({"tinselWidth": 4}));
    let w4 = frame_snap(&mut e, 17);
    let nt4 = e.stats().tinsel;
    assert_ne!(w4, a1, "tinsel width 4 did not change the frame");
    assert_ne!(nt4, nt1, "width 4 draws a different number of tinsel cells");
    e.frame(100, None);
    assert_eq!(frame_snap(&mut e, 17), w4, "width 4 frame not deterministic");
    let mut e3 = new_engine();
    set(&mut e3, json!({"tinselWidth": 4}));
    assert_eq!(
        frame_snap(&mut e3, 17),
        w4,
        "width 4 not reproducible on a fresh engine"
    );
    set(&mut e, json!({"tinselWidth": 5, "yaw": 1.3, "messy": 0.8}));
    let w5 = frame_snap(&mut e, 40);
    e.frame(3, None);
    assert_eq!(
        frame_snap(&mut e, 40),
        w5,
        "width 5 + rotation + messy not deterministic"
    );
    set(&mut e, json!({"tinselWidth": 1, "yaw": 0.0, "messy": 0.3}));
    assert_eq!(frame_snap(&mut e, 17), a1, "width round trip changed the frame");
    let st = e.begin_strand(StrandKind::Tinsel, "gold", Some(3));
    assert_eq!(
        e.strands().iter().find(|s| s.id == st).unwrap().width,
        3,
        "strand width not stored"
    );
    e.undo_strand();
    assert!(e.strands().is_empty());
}

// ---------------------------------------------------------------------------------------------- 7.

/// Section 7: Brush cursor: profile size per tinsel width, live colour / width, cell-aligned, never in plain frames.
#[test]
fn brush_cursor() {
    const ROWS_W: [i32; 6] = [0, 2, 4, 5, 6, 7];
    const TW: &str = "~',|!|;|:!':'.,*'+`.'`";
    let mut e = new_engine();
    let a1 = frame_snap(&mut e, 17);
    for w in 1u8..=5 {
        let pr = e.brush_profile(StrandKind::Tinsel, "gold", w);
        assert_eq!(
            (pr.rows, pr.cols),
            (ROWS_W[w as usize], 7),
            "brush width {w}: {}x{}",
            pr.rows,
            pr.cols
        );
        let ys: Vec<i32> = pr.cells.iter().map(|c| c.dy).collect();
        let xs: Vec<i32> = pr.cells.iter().map(|c| c.dx).collect();
        assert_eq!(
            ys.iter().max().unwrap() - ys.iter().min().unwrap() + 1,
            pr.rows,
            "brush cells do not span the reported rows, width {w}"
        );
        assert_eq!(
            xs.iter().max().unwrap() - xs.iter().min().unwrap() + 1,
            pr.cols,
            "brush cells do not span the reported cols, width {w}"
        );
        assert!(
            pr.cells.iter().all(|c| TW.contains(c.ch)),
            "brush uses a glyph tinsel never paints, width {w}"
        );
        assert_eq!(
            pr.cells.iter().filter(|c| c.dy == 0).count(),
            7,
            "brush core row incomplete, width {w}"
        );
    }
    assert_ne!(
        e.brush_profile(StrandKind::Tinsel, "red", 3).cells[0].color,
        e.brush_profile(StrandKind::Tinsel, "silver", 3).cells[0].color,
        "brush colour does not follow tinsel colour"
    );
    let lp = e.brush_profile(StrandKind::Lights, "", 0);
    assert!(
        lp.rows == 1 && lp.glow.is_some() && lp.cells.iter().any(|c| c.ch == '●'),
        "light-string brush"
    );

    let p0 = frame_snap(&mut e, 21);
    let ui = Ui {
        brush: Some(BrushAt {
            col: 80.6,
            row: 50.2,
            kind: StrandKind::Tinsel,
            color: "red".into(),
            width: 5,
        }),
        ..Default::default()
    };
    let f = e.frame(21, Some(&ui)).clone();
    let pr = e.brush_profile(StrandKind::Tinsel, "red", 5);
    for c in &pr.cells {
        let i = ((50 + c.dy) * 160 + 80 + c.dx) as usize;
        assert_eq!(f.ch[i], c.ch as u16, "brush glyph not cell-aligned at the pointer");
        assert_eq!(
            f.fg[i] & 0xff_ffff,
            c.color,
            "brush colour not cell-aligned at the pointer"
        );
    }
    assert_ne!(snap(&f), p0, "brush changed nothing");
    assert_eq!(frame_snap(&mut e, 21), p0, "brush cursor leaked into frame()");
    let ui = Ui {
        brush: Some(BrushAt {
            col: 60.0,
            row: 70.0,
            kind: StrandKind::Lights,
            color: String::new(),
            width: 0,
        }),
        ..Default::default()
    };
    e.frame(21, Some(&ui));
    assert_eq!(frame_snap(&mut e, 21), p0, "light brush leaked into frame()");
    assert_eq!(frame_snap(&mut e, 17), a1, "brush test changed the frame");
}

// ---------------------------------------------------------------------------------------------- 8.

fn luminance(c: [f64; 3]) -> f64 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Section 8: Custom tinsel colours: any hex, validated, stored per strand, deterministic; extreme picks stay visible.
#[test]
fn custom_colours() {
    let mut e = new_engine();
    let a1 = frame_snap(&mut e, 17);
    assert_eq!(e.state().tinsel_color, "#4fc3ff");
    assert_eq!(e.state().prehung_color, "classic");
    set(&mut e, json!({"tinselColor": "banana"}));
    set(&mut e, json!({"tinselColor": "#12345"}));
    // JS `set({prehungColor: 42})`: a non-string cannot even be expressed as a typed patch
    assert!(serde_json::from_value::<StatePatch>(json!({"prehungColor": 42})).is_err());
    assert_eq!(e.state().tinsel_color, "#4fc3ff", "bad colour values were not ignored");
    assert_eq!(e.state().prehung_color, "classic");
    set(&mut e, json!({"tinselColor": "#A0F"}));
    assert_eq!(e.state().tinsel_color, "#aa00ff", "short hex not normalised");

    let vis = |c: [f64; 3]| {
        c.iter().cloned().fold(f64::MIN, f64::max) > 0.3
            && luminance(c) >= 0.3
            && c.iter().all(|x| (0.0..=1.0).contains(x))
    };
    for h in ["#000000", "#ffffff", "#001100", "#ff00ff", "#4fc3ff"] {
        assert!(
            vis(e.tinsel_rgb(h)),
            "tinsel colour not visible: {h} -> {:?}",
            e.tinsel_rgb(h)
        );
        for w in [1u8, 5] {
            for c in e.brush_profile(StrandKind::Tinsel, h, w).cells {
                let v = [
                    (c.color >> 16 & 255) as f64 / 255.0,
                    (c.color >> 8 & 255) as f64 / 255.0,
                    (c.color & 255) as f64 / 255.0,
                ];
                assert!(c.dy != 0 || luminance(v) >= 0.22, "brush core too dark for {h}");
            }
        }
    }
    // the brush follows the custom colour live
    set(&mut e, json!({"tinselColor": "#ff8800"}));
    let b_a = e.brush_profile(StrandKind::Tinsel, "custom", 3).cells[0].color;
    set(&mut e, json!({"tinselColor": "#00ff88"}));
    let b_b = e.brush_profile(StrandKind::Tinsel, "custom", 3).cells[0].color;
    assert_ne!(b_a, b_b, "brush did not follow the custom colour");

    // a custom strand stores its colour, renders it, and keeps it when the picker changes
    let st = e.begin_strand(StrandKind::Tinsel, "custom", Some(2));
    assert_eq!(
        e.strands().iter().find(|s| s.id == st).unwrap().color,
        "#00ff88",
        "strand did not store the custom colour"
    );
    for k in 0..24 {
        set(&mut e, json!({"yaw": k as f64 * 0.1}));
        e.frame(0, None);
        e.extend_strand(st, 80.0, 42.0 + k as f64 * 0.7);
    }
    e.end_strand(st);
    set(&mut e, json!({"yaw": 0.0}));
    let f1 = frame_snap(&mut e, 9);
    let fr = e.frame(9, None);
    let hits = fr
        .fg
        .iter()
        .filter(|&&fg| {
            let c = fg & 0xff_ffff;
            let (r, g, b) = (
                (c >> 16) as f64 / 255.0,
                (c >> 8 & 255) as f64 / 255.0,
                (c & 255) as f64 / 255.0,
            );
            g > 0.55 && r < 0.35 && b > 0.25 && b < 0.75
        })
        .count();
    assert!(hits >= 15, "custom strand colour not rendered ({hits} cells)");
    set(&mut e, json!({"tinselColor": "#ff0000"}));
    assert_eq!(
        frame_snap(&mut e, 9),
        f1,
        "changing the picker recoloured an existing strand"
    );
    e.frame(100, None);
    assert_eq!(frame_snap(&mut e, 9), f1, "custom strand frame not deterministic");

    // pre-hung colour
    e.clear_strands();
    set(&mut e, json!({"prehungColor": "#000000"}));
    let ph = frame_snap(&mut e, 17);
    assert_ne!(ph, a1, "pre-hung colour had no effect");
    e.frame(3, None);
    assert_eq!(frame_snap(&mut e, 17), ph, "pre-hung colour not deterministic");
    let mut e4 = new_engine();
    set(&mut e4, json!({"prehungColor": "#000000"}));
    assert_eq!(
        frame_snap(&mut e4, 17),
        ph,
        "pre-hung colour not reproducible on a fresh engine"
    );
    set(&mut e, json!({"prehungColor": "classic", "tinselColor": "#4fc3ff"}));
    e.clear_strands();
    assert_eq!(
        frame_snap(&mut e, 17),
        a1,
        "colour round trip changed the default frame"
    );
}

// ---------------------------------------------------------------------------------------------- 9.

/// Section 9, no ornament pop-in / out while turning: a full-turn sweep at 0.01 rad, per-ornament visible cells and
/// visibility factor, at two messiness levels.
#[test]
fn ornament_pop_in_sweep() {
    const MAX_CELLS: usize = 12;
    const MAX_VIS: f64 = 0.2;
    for messy in [0.3, 0.8] {
        let mut e = new_engine();
        set(&mut e, json!({"messy": messy}));
        let mut prev: HashMap<u32, (usize, f64)> = HashMap::new();
        let (mut mc, mut mv, mut pops) = (0usize, 0.0f64, 0usize);
        let mut where_ = String::new();
        for k in 0..=629 {
            let yaw = k as f64 * 0.01;
            for c in e.coverage(Some(yaw)) {
                if let Some(&(pc, pv)) = prev.get(&c.id) {
                    let d = c.cells.abs_diff(pc);
                    if d > mc {
                        mc = d;
                        where_ = format!("#{} {pc}->{} at yaw {yaw:.2}", c.id, c.cells);
                    }
                    mv = mv.max((c.vis - pv).abs());
                    if (c.cells == 0 || pc == 0) && d >= 6 {
                        pops += 1;
                    }
                }
                prev.insert(c.id, (c.cells, c.vis));
            }
        }
        assert!(
            mc <= MAX_CELLS && pops == 0 && mv <= MAX_VIS,
            "ornament pop while turning (messy {messy}): max jump {mc} cells ({where_}), {pops} pops, max \
             visibility step {mv:.3}"
        );
        println!("turn sweep messy {messy}: max cell jump {mc} ({where_}), max visibility step {mv:.3}, pops {pops}");
    }
    let mut e = new_engine();
    let a1 = frame_snap(&mut e, 17);
    e.coverage(Some(2.0));
    assert_eq!(frame_snap(&mut e, 17), a1, "sweep changed the frame");
}

// ---------------------------------------------------------------------------------------------- the API

#[test]
fn constants_and_options() {
    assert_eq!(EngineOptions::default().seed, 2026);
    assert_eq!(EngineOptions::default().ornaments, 64);
    assert_eq!(ORNAMENT_TYPES.len(), 9);
    assert_eq!(ORNAMENT_TYPES[0], OrnType::Bauble);
    for (t, n) in ORNAMENT_TYPES.iter().zip(engine::consts::ORNAMENT_TYPES) {
        assert_eq!(t.name(), n);
    }
    let names: Vec<&str> = engine::consts::ORN_COLORS.iter().map(|c| c.0).collect();
    assert_eq!(ORN_COLOR_NAMES, names.as_slice());
    let e = new_engine();
    assert_eq!(e.ornaments().len(), 64);
    let s = e.stats();
    assert_eq!(s.ornaments, 64);
    assert!(s.samples > 1000);
    let bare = Engine::new(EngineOptions {
        ornaments: 0,
        ..Default::default()
    });
    assert!(bare.ornaments().is_empty());
}

type Check = fn(&Ornament) -> bool;

/// Every `OrnamentPatch` field changes the ornament and what is drawn, and leaves the others alone.
#[test]
fn ornament_patch_fields() {
    let mut e = new_engine();
    e.clear_ornaments();
    e.frame(0, None);
    let spec = OrnamentSpec {
        r: Some(2.5),
        color: Some("red".into()),
        ..Default::default()
    };
    let id = e.add_ornament(&spec, 80.0, 50.0).expect("anchor on the tree front");
    let get = |e: &Engine| e.ornaments().iter().find(|o| o.id == id).unwrap().clone();
    let base = get(&e);
    assert_eq!((base.r, base.band, base.stripes, base.dots), (2.5, false, false, false));
    let mut prev = frame_snap(&mut e, 5);
    let steps: [(OrnamentPatch, Check); 4] = [
        (
            OrnamentPatch {
                r: Some(3.5),
                ..Default::default()
            },
            |o| o.r == 3.5 && !o.band && !o.stripes && !o.dots,
        ),
        (
            OrnamentPatch {
                band: Some(true),
                ..Default::default()
            },
            |o| o.r == 3.5 && o.band && !o.stripes && !o.dots,
        ),
        (
            OrnamentPatch {
                stripes: Some(true),
                ..Default::default()
            },
            |o| o.band && o.stripes && !o.dots,
        ),
        (
            OrnamentPatch {
                dots: Some(true),
                ..Default::default()
            },
            |o| o.band && o.stripes && o.dots,
        ),
    ];
    for (n, (patch, check)) in steps.into_iter().enumerate() {
        assert!(e.set_ornament(id, patch));
        let o = get(&e);
        assert!(check(&o), "step {n}: {o:?}");
        assert_eq!(
            (o.id, o.kind, &o.color, o.local),
            (base.id, base.kind, &base.color, base.local)
        );
        let now = frame_snap(&mut e, 5);
        assert_ne!(now, prev, "step {n} did not redraw");
        prev = now;
    }
    // and back off again
    assert!(e.set_ornament(
        id,
        OrnamentPatch {
            band: Some(false),
            stripes: Some(false),
            dots: Some(false),
            ..Default::default()
        }
    ));
    let o = get(&e);
    assert!(!o.band && !o.stripes && !o.dots && o.r == 3.5);
}

#[test]
fn ornament_editing() {
    let mut e = new_engine();
    e.frame(0, None);
    let n = e.ornaments().len();
    let spec = OrnamentSpec {
        kind: OrnType::Star,
        ..Default::default()
    };
    let id = e.add_ornament(&spec, 80.0, 50.0).expect("anchor on the tree front");
    assert_eq!(e.ornaments().len(), n + 1);
    assert_eq!(id, n as u32 + 1, "ids keep counting from the 64 auto-decorated ones");
    let before = frame_snap(&mut e, 5);
    assert!(e.set_ornament(
        id,
        OrnamentPatch {
            color: Some("ice".into()),
            ..Default::default()
        }
    ));
    assert_eq!(e.ornaments().last().unwrap().color, "ice");
    assert_ne!(frame_snap(&mut e, 5), before, "recolouring an ornament did not redraw");
    assert!(!e.set_ornament(9999, OrnamentPatch::default()));

    let removed = e.ornaments().last().unwrap().clone();
    e.remove_ornament(id);
    assert_eq!(e.ornaments().len(), n);
    e.restore_ornament(removed.clone());
    assert_eq!(
        e.ornaments().last(),
        Some(&removed),
        "restore keeps the ornament and its id"
    );
    // restore keeps counting ids: a restored ornament with a high id pushes the counter past it
    let mut far = removed.clone();
    far.id = 500;
    e.restore_ornament(far);
    let next = e.add_ornament(&spec, 70.0, 60.0).expect("anchor on the tree front");
    assert_eq!(next, 501, "restore does not let a later add reuse ids");

    e.clear_ornaments();
    assert!(e.ornaments().is_empty());
    e.auto_decorate(10);
    assert_eq!(e.ornaments().len(), 10);
    e.auto_decorate(0);
    assert_eq!(e.ornaments().len(), 64, "autoDecorate(0) is 64 like `n || 64`");

    // pick / is_tree read the last compose: scan every cell of it
    let cover = e.coverage(Some(e.yaw_at(0)));
    let mut picked: HashMap<u32, usize> = HashMap::new();
    let mut tree_cells = 0;
    for row in 0..100 {
        for col in 0..160 {
            let (c, r) = (col as f64 + 0.5, row as f64 + 0.5);
            if let Some(id) = e.pick(c, r) {
                *picked.entry(id).or_default() += 1;
            }
            tree_cells += e.is_tree(c, r) as usize;
        }
    }
    let visible: Vec<_> = cover.iter().filter(|c| c.cells > 0).collect();
    assert!(visible.len() > 10, "most ornaments are visible from the front");
    for c in &cover {
        assert_eq!(
            picked.get(&c.id).copied().unwrap_or(0),
            c.cells,
            "pick finds exactly the cells ornament #{} owns",
            c.id
        );
    }
    assert!(picked.keys().all(|id| e.ornaments().iter().any(|o| o.id == *id)));
    assert!(tree_cells > 1500, "the tree covers many cells ({tree_cells})");
    assert!(e.is_tree(80.5, 60.5), "the middle of the tree is foliage");
    assert!(!e.is_tree(3.5, 3.5), "the sky corner is not");
    assert!(!e.is_tree(-1.0, 0.0) && !e.is_tree(160.0, 5.0) && !e.is_tree(5.0, 100.0));
    assert_eq!(e.pick(3.5, 3.5), None, "no ornament in the sky");
    assert_eq!(e.pick(f64::NAN, 3.0), None);
    assert!(!e.preview_ornament(&OrnamentSpec::default()).is_empty());
}

// ---------------------------------------------------------------------------------------------- save file

fn painted_engine() -> Engine {
    let mut e = new_engine();
    e.auto_decorate(48);
    set(
        &mut e,
        json!({"messy": 0.8, "tinselWidth": 3, "lightMode": "chase", "snow": 0.25, "tinselColor": "#ff8800", "yaw": 0.7}),
    );
    e.frame(0, None);
    // hand-placed ornaments (anchored on a cloud sample at messy 0.8) must come back where they were
    for (kind, col, row) in [
        (OrnType::Bauble, 80.0, 50.0),
        (OrnType::Star, 72.0, 62.0),
        (OrnType::Bell, 90.0, 70.0),
    ] {
        let spec = OrnamentSpec {
            kind,
            ..Default::default()
        };
        e.add_ornament(&spec, col, row).expect("anchor on the tree front");
    }
    let st = e.begin_strand(StrandKind::Tinsel, "custom", None);
    let sl = e.begin_strand(StrandKind::Lights, "", None);
    for k in 0..20 {
        set(&mut e, json!({"yaw": 0.7 + k as f64 * 0.1}));
        e.frame(0, None);
        e.extend_strand(st, 80.0, 42.0 + k as f64 * 0.7);
        e.extend_strand(sl, 70.0, 56.0 + k as f64 * 0.3);
    }
    e.end_strand(st);
    e.end_strand(sl);
    set(&mut e, json!({"yaw": 0.7}));
    assert!(e.strands().len() == 2 && e.strands().iter().all(|s| s.pts.len() >= 5));
    e
}

#[test]
fn save_load_round_trip() {
    let mut e = painted_engine();
    let want = frame_snap(&mut e, 17);
    let json = serde_json::to_string(&e.save()).expect("serialize");
    let (mut loaded, warnings) = Engine::load_json(&json).expect("parse");
    assert!(warnings.is_empty(), "a saved file loads without warnings: {warnings:?}");
    assert_eq!(loaded.state(), e.state());
    for (a, b) in loaded.ornaments().iter().zip(e.ornaments()) {
        assert_eq!(a, b, "ornament #{} moved on load", b.id);
    }
    assert_eq!(loaded.ornaments().len(), e.ornaments().len());
    assert_eq!(loaded.strands().len(), 2);
    for (a, b) in loaded.strands().iter().zip(e.strands()) {
        assert_eq!(
            (a.id, a.kind, &a.color, a.width, &a.pts),
            (b.id, b.kind, &b.color, b.width, &b.pts)
        );
    }
    assert_eq!(
        frame_snap(&mut loaded, 17),
        want,
        "frame(17) differs after save -> load"
    );
    // the counters carry over, so new ornaments / strands get the same ids
    assert_eq!(
        loaded.begin_strand(StrandKind::Lights, "", None),
        e.begin_strand(StrandKind::Lights, "", None)
    );
    let spec = OrnamentSpec::default();
    assert_eq!(
        loaded.add_ornament(&spec, 80.0, 50.0),
        e.add_ornament(&spec, 80.0, 50.0)
    );
    // the typed entry point agrees
    let (mut typed, w) = Engine::load(e.save());
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(frame_snap(&mut typed, 17), frame_snap(&mut e, 17));
}

/// Review Focus 1: a damaged save loads what it can and says what it dropped or fixed.
#[test]
fn load_tolerates_bad_input() {
    let mut e = new_engine();
    e.auto_decorate(12);
    let mut v = serde_json::to_value(e.save()).unwrap();
    v["state"].as_object_mut().unwrap().remove("snow");
    v["state"]["tinselWidth"] = json!(42);
    let mut unicorn = v["ornaments"][0].clone();
    unicorn["id"] = json!(99);
    unicorn["type"] = json!("unicorn");
    v["ornaments"].as_array_mut().unwrap().push(unicorn);
    v["strands"] = json!([
        {"id": 1, "kind": "tinsel", "color": "gold", "width": 2, "pts": [[0.1, 3.0, 5.0]]},
        {"id": 2, "kind": "tinsel", "color": "silver", "width": 9, "pts": [[0.1, 3.0, 5.0], [0.5, 4.0, 5.0], [0.9, 5.0, 5.0]]}
    ]);
    let (mut loaded, warnings) = Engine::load_json(&v.to_string()).expect("parse");
    assert_eq!(loaded.state().snow, 0.6, "a missing key takes the default");
    assert_eq!(loaded.state().tinsel_width, 5, "tinselWidth is clamped like set()");
    assert_eq!(loaded.ornaments().len(), 12, "only the unicorn is dropped");
    assert!(loaded.ornaments().iter().all(|o| o.id != 99));
    assert_eq!(loaded.strands().len(), 1, "the one-point strand is dropped");
    assert_eq!(loaded.strands()[0].id, 2);
    assert_eq!(loaded.strands()[0].width, 5, "strand width is clamped to 1..=5");
    let all = warnings.join("\n");
    assert!(all.contains("unicorn"), "{all}");
    assert!(all.contains("strand #1"), "{all}");
    assert!(all.contains("tinselWidth"), "{all}");
    loaded.frame(0, None); // and it renders
}

#[test]
fn load_accepts_snake_case_state_keys() {
    let (e, w) = Engine::load_json(r#"{"state": {"tinsel_width": 42, "light_mode": "warm"}}"#).unwrap();
    assert_eq!(e.state().tinsel_width, 5);
    assert_eq!(e.state().light_mode, engine::state::LightMode::Warm);
    assert!(
        w.iter().any(|m| m.contains("tinsel_width")),
        "the key as written: {w:?}"
    );
}

/// A save with no ornaments is an undecorated tree; nothing runs autoDecorate.
#[test]
fn load_does_not_redecorate() {
    let (e, w) = Engine::load_json(r#"{"version": 1, "ornaments": []}"#).unwrap();
    assert!(e.ornaments().is_empty(), "{w:?}");
    let (e, _) = Engine::load_json("{}").unwrap();
    assert!(e.ornaments().is_empty());
    assert_eq!(e.state(), &engine::state::State::default());
    let mut empty = Engine::new(EngineOptions {
        ornaments: 0,
        ..Default::default()
    });
    let mut e = e;
    assert_eq!(frame_snap(&mut e, 4), frame_snap(&mut empty, 4));
}

#[test]
fn load_rejects_unreadable_and_repairs_readable() {
    use engine::save::LoadError;
    // unreadable: not JSON, or JSON that is not an object -> Err (the app renames the file to `.bad`)
    assert!(matches!(Engine::load_json("not json"), Err(LoadError::Json(_))));
    assert!(matches!(Engine::load_json(""), Err(LoadError::Json(_))));
    for text in ["[1, 2]", "null", "5", "\"x\"", "true", "[]"] {
        assert!(
            matches!(Engine::load_json(text), Err(LoadError::NotAnObject)),
            "{text} is not a save"
        );
    }
    assert!(matches!(Engine::load_value(json!([1])), Err(LoadError::NotAnObject)));
    assert!(Engine::load_json("[1]").err().unwrap().to_string().contains("object"));
    // readable: an object, however damaged -> Ok with warnings
    let (e, w) = Engine::load_json("{}").unwrap();
    assert!(w.is_empty() && e.ornaments().is_empty());
    let (e, w) = Engine::load_json(r#"{"version": 7, "state": 5, "ornaments": {}, "strands": "x"}"#).unwrap();
    assert_eq!(e.state().snow, 0.6);
    assert!(w.len() >= 4, "{w:?}");
}

#[test]
fn load_validates_each_ornament_and_strand_field() {
    let good = json!({"id": 3, "type": "bauble", "color": "red", "r": 2.0, "local": [1.0, 2.0, 3.0], "tier": 4,
                      "phi": 0.5, "s": 0.6, "rad": 3.4, "band": true});
    let bad = |k: &str, v: Value| {
        let mut o = good.clone();
        o["id"] = json!(100 + k.len());
        o[k] = v;
        o
    };
    let save = json!({
        "ornaments": [good, bad("local", json!([1.0, 2.0])), bad("local", json!([1.0, "x", 3.0])),
                      bad("type", json!(5)), bad("tier", json!(200)), bad("rad", json!(-1.0)), {"id": 3, "type": "star", "local": [0, 0, 0]}],
        "next_id": 2,
        "strand_seq": 1,
        "strands": [
            {"id": 7, "kind": "lights", "color": "red", "width": 2, "pts": [[0.0, 1.0, 5.0], [0.0, "x", 5.0], [0.5, 2.0, 5.0], [0.9, 3.0, 5.0]]},
            {"id": 8, "kind": "ribbon", "pts": [[0.0, 1.0, 5.0], [0.5, 2.0, 5.0]]},
            {"id": 7, "kind": "tinsel", "pts": [[0.0, 1.0, 5.0], [0.5, 2.0, 5.0]]},
        ]
    });
    let (mut e, w) = Engine::load_json(&save.to_string()).unwrap();
    let ids: Vec<u32> = e.ornaments().iter().map(|o| o.id).collect();
    // good, the one with a tier outside the tiers (kept, unanchored), the one with a bad radius (fixed)
    assert_eq!(ids, vec![3, 104, 103], "{w:?}");
    assert_eq!(e.ornaments()[1].tier, None);
    assert!(e.ornaments()[2].rad > 0.0);
    assert_eq!(e.strands().len(), 1, "{w:?}");
    assert_eq!(e.strands()[0].pts.len(), 3, "the bad point is skipped");
    // counters: max(saved, max id + 1)
    let spec = OrnamentSpec::default();
    e.frame(0, None);
    let id = e.add_ornament(&spec, 80.0, 50.0).expect("anchor on the tree front");
    assert_eq!(id, 105);
    assert_eq!(e.begin_strand(StrandKind::Lights, "", None), 8);
    assert!(w.len() >= 6, "{w:?}");
    e.frame(0, None);
}

#[test]
fn load_applies_saved_messy_like_set() {
    let mut a = new_engine();
    set(&mut a, json!({"messy": 0.8}));
    let mut b = new_engine();
    set(&mut b, json!({"messy": 0.8}));
    let json = serde_json::to_string(&b.save()).unwrap();
    let (mut loaded, w) = Engine::load_json(&json).unwrap();
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(frame_snap(&mut loaded, 11), frame_snap(&mut a, 11));
    // out-of-range messy is clamped rather than trusted
    let (e, w) = Engine::load_json(r#"{"state": {"messy": 1e6}}"#).unwrap();
    assert_eq!(e.state().messy, 1.0);
    assert!(w.iter().any(|m| m.contains("messy")), "{w:?}");
}

#[test]
fn save_file_defaults() {
    let s: SaveFile = serde_json::from_str("{}").unwrap();
    assert_eq!((s.version, s.next_id, s.strand_seq), (1, 1, 1));
    assert!(s.ornaments.is_empty() && s.strands.is_empty());
    assert_eq!(s.state, engine::state::State::default());
    let ser = serde_json::to_value(new_engine().save()).unwrap();
    assert_eq!(ser["version"], 1);
    assert_eq!(ser["state"]["tinselWidth"], 1);
}

/// `trim_memory` drops the cloud and the engine rebuilds it when it needs it: every output stays the same as an
/// engine that never trimmed (animated frames, a new view, spin, ornaments, strands, a messy rebuild).
#[test]
fn trim_memory_changes_nothing() {
    let (mut a, mut b) = (new_engine(), new_engine());
    b.trim_memory();
    for fi in [0, 7, 100] {
        assert_eq!(frame_snap(&mut a, fi), frame_snap(&mut b, fi), "frame {fi}");
    }
    assert_eq!(a.stats(), b.stats());
    for e in [&mut a, &mut b] {
        set(e, json!({"yaw": 0.9}));
    }
    assert_eq!(frame_snap(&mut a, 3), frame_snap(&mut b, 3), "new view");
    b.trim_memory();
    let spec = OrnamentSpec::default();
    assert_eq!(a.add_ornament(&spec, 80.0, 50.0), b.add_ornament(&spec, 80.0, 50.0));
    assert_eq!(frame_snap(&mut a, 4), frame_snap(&mut b, 4), "ornament added");
    b.trim_memory();
    for e in [&mut a, &mut b] {
        let id = e.begin_strand(StrandKind::Tinsel, "gold", Some(2));
        for (c, r) in [(70.0, 40.0), (75.0, 42.0), (82.0, 45.0)] {
            e.extend_strand(id, c, r);
        }
        e.end_strand(id);
    }
    assert_eq!(format!("{:?}", a.strands()), format!("{:?}", b.strands()));
    assert_eq!(frame_snap(&mut a, 5), frame_snap(&mut b, 5), "strand");
    b.trim_memory();
    for e in [&mut a, &mut b] {
        set(e, json!({"spin": true}));
    }
    for fi in [6, 50] {
        assert_eq!(frame_snap(&mut a, fi), frame_snap(&mut b, fi), "spin frame {fi}");
    }
    b.trim_memory();
    for e in [&mut a, &mut b] {
        set(e, json!({"spin": false, "messy": 0.7}));
    }
    assert_eq!(frame_snap(&mut a, 8), frame_snap(&mut b, 8), "messy rebuild");
    assert_eq!(a.stats(), b.stats());
}
