//! `cargo run -p render --release --example render_png -- <scenario> <frame> <out.png>`
//!
//! Replays a golden scenario (`tools/golden_scenarios.json`) on the Rust engine through its public API, then draws
//! absolute frame `<frame>` with the software renderer and writes it as a PNG. `checkpoint` ops are skipped, except
//! that a `static` checkpoint's `yaw` is applied (as the golden harness does), so the scene is left in the state the
//! scenario ends in. Options: `--time` also prints the draw time of the next 240 frames and the mean damage;
//! `--overlay` draws the editor overlay (ornament 4 selected, 9 hovered, plus a dot and a glyph sprite).

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::time::Instant;

use engine::{Engine, EngineOptions, OrnamentSpec, Sprite, StatePatch, StrandKind, Ui};
use render::Renderer;
use serde_json::Value;

const W: u32 = 800;
const H: u32 = 833;

fn replay(name: &str) -> Engine {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/golden_scenarios.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let root: Value = serde_json::from_str(&text).expect("scenario file is JSON");
    let sc = root["scenarios"]
        .as_array()
        .expect("scenarios array")
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no scenario named {name}"));
    let opts = sc["opts"].as_object().expect("scenario opts");
    let mut eng = Engine::new(EngineOptions {
        seed: opts.get("seed").and_then(Value::as_u64).map_or(2026, |s| s as u32),
        ornaments: opts.get("ornaments").and_then(Value::as_u64).map_or(64, |n| n as usize),
    });
    for step in sc["steps"].as_array().expect("steps") {
        let (op, arg) = step.as_object().and_then(|o| o.iter().next()).expect("one op per step");
        match op.as_str() {
            "set" => eng.set(serde_json::from_value::<StatePatch>(arg.clone()).expect("set patch")),
            "clearOrnaments" => eng.clear_ornaments(),
            "autoDecorate" => eng.auto_decorate(arg.as_u64().expect("count") as usize),
            "addOrnament" => {
                let spec: OrnamentSpec = serde_json::from_value(arg[0].clone()).expect("ornament spec");
                eng.add_ornament(&spec, arg[1].as_f64().expect("col"), arg[2].as_f64().expect("row"));
            }
            "clearStrands" => eng.clear_strands(),
            "undoStrand" => eng.undo_strand(),
            "paint" => {
                let kind = if arg["kind"].as_str() == Some("lights") {
                    StrandKind::Lights
                } else {
                    StrandKind::Tinsel
                };
                let id = eng.begin_strand(
                    kind,
                    arg["color"].as_str().unwrap_or(""),
                    arg["width"].as_u64().map(|w| w as u8),
                );
                for pt in arg["path"].as_array().expect("path") {
                    eng.set(StatePatch {
                        yaw: pt[2].as_f64(),
                        ..Default::default()
                    });
                    eng.frame(0, None);
                    eng.extend_strand(id, pt[0].as_f64().expect("col"), pt[1].as_f64().expect("row"));
                }
                eng.end_strand(id);
            }
            "checkpoint" => {
                if let Some(yaw) = arg["yaw"].as_f64().filter(|_| arg["what"] == "static") {
                    eng.set(StatePatch {
                        yaw: Some(yaw),
                        ..Default::default()
                    });
                }
            }
            other => panic!("unimplemented scenario op {other}"),
        }
    }
    eng
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [name, frame, out, rest @ ..] = args.as_slice() else {
        eprintln!("usage: render_png <scenario> <frame> <out.png> [--time]");
        std::process::exit(2);
    };
    let frame: i64 = frame.parse().expect("frame is an integer");
    let mut eng = replay(name);
    let mut r = Renderer::new(W, H);
    let overlay = rest.iter().any(|a| a == "--overlay");
    let ui = overlay.then(|| Ui {
        selected: 4,
        hover: 9,
        ..Ui::default()
    });
    let extra: Vec<Sprite> = if overlay {
        vec![
            Sprite::Dot {
                x: 40.0,
                y: 30.0,
                r: 0.8,
                alpha: Some(0.8),
                color: Some(0xff6060),
                width: None,
                dash: vec![],
            },
            Sprite::Glyph {
                x: 120.4,
                y: 25.5,
                ch: '*',
                color: 0xffffff,
                bg: Some(0x203060),
                alpha: 0.8,
                size: 1.6,
            },
        ]
    } else {
        vec![]
    };
    let t0 = Instant::now();
    r.draw(&mut eng, frame, ui.as_ref(), &extra);
    eprintln!(
        "first draw (full paint + atlas warm-up): {:.1} ms",
        t0.elapsed().as_secs_f64() * 1e3
    );
    if rest.iter().any(|a| a == "--time") {
        let t0 = Instant::now();
        let mut area = 0i64;
        for k in 1..=240 {
            area += r
                .draw(&mut eng, frame + k, None, &[])
                .rects
                .iter()
                .map(|r| i64::from(r.w * r.h))
                .sum::<i64>();
        }
        let ms = t0.elapsed().as_secs_f64() * 1e3 / 240.0;
        eprintln!(
            "next 240 frames: {ms:.2} ms/frame, damage {:.1} %",
            area as f64 / 240.0 / f64::from(W * H) * 100.0
        );
        r.draw(&mut eng, frame, ui.as_ref(), &extra);
    }
    // ARGB32 -> RGBA8
    let mut rgba = Vec::with_capacity((W * H * 4) as usize);
    for &p in r.pixels() {
        rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
    }
    let file = BufWriter::new(File::create(out).unwrap_or_else(|e| panic!("create {out}: {e}")));
    let mut enc = png::Encoder::new(file, W, H);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("png header")
        .write_image_data(&rgba)
        .expect("png data");
    eprintln!("wrote {out}");
}
