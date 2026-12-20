//! `cargo run -p render --release --example frame_cost -- [--spin] [--paced] [--bounds | --bands H:G] [--trim] [--frames N] [--start FI]`
//!
//! CPU cost of the desklet's frames, without GTK: the default engine (as the app builds it) drawn by the renderer
//! for `N` consecutive frames (default 600 = 30 s of animation) after a warm-up. Prints the mean thread CPU time
//! (from `/proc/thread-self/schedstat`, so it does not count time the thread was not running) of `Engine::frame`
//! alone (on a second engine) and of the whole `Renderer::draw` (which calls the engine), the mean damage, and a hash
//! of every drawn picture (a renderer optimisation that keeps the look bit-exact keeps the hash). `--paced` sleeps
//! between frames as the widget does (50 ms per frame), so the clock and the caches behave as in the app. `--bounds`
//! asks for the damage as a bounding box, `--bands H:G` as merged boxes per band (see `DamageMode`); `--trim` calls `Engine::trim_memory` after the first
//! draw (as the widget does when the tree does not turn) and reports what it saves and what a rebuild costs.

use engine::{Engine, EngineOptions, StatePatch};
use render::{DamageMode, Renderer};

/// CPU time this thread has run, in ns.
fn cpu_ns() -> u64 {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

/// Resident memory of this process, in MB.
fn rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            let l = s.lines().find(|l| l.starts_with("VmRSS:"))?;
            l.split_whitespace().nth(1)?.parse::<f64>().ok()
        })
        .unwrap_or(0.0)
        / 1024.0
}

fn engine(spin: bool) -> Engine {
    let mut eng = Engine::new(EngineOptions::default());
    if spin {
        eng.set(StatePatch {
            spin: Some(true),
            ..StatePatch::default()
        });
    }
    eng
}

/// `--bounds`: one bounding box; `--bands H:G`: [`DamageMode::Bands`] (`G` = `max` for one box per band); else tiles.
fn damage_mode(args: &[String]) -> DamageMode {
    if args.iter().any(|a| a == "--bounds") {
        return DamageMode::Bounds;
    }
    let Some(spec) = args.iter().position(|a| a == "--bands").and_then(|i| args.get(i + 1)) else {
        return DamageMode::Tiles;
    };
    let (h, g) = spec.split_once(':').expect("--bands H:G");
    DamageMode::Bands {
        height: h.parse().expect("band height"),
        gap: if g == "max" { i32::MAX } else { g.parse().expect("gap") },
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let spin = args.iter().any(|a| a == "--spin");
    let paced = args.iter().any(|a| a == "--paced");
    let opt = |name: &str, def: i64| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1)?.parse().ok())
            .unwrap_or(def)
    };
    let frames = opt("--frames", 600);
    let start = opt("--start", 35_000_000_000);

    let m0 = rss_mb();
    let mut eng = engine(spin);
    let m1 = rss_mb();
    let t0 = cpu_ns();
    let mut eng2 = engine(spin);
    let t_new = cpu_ns() - t0;
    let m2 = rss_mb();
    let mut r = Renderer::new(800, 833);
    r.set_damage_mode(damage_mode(&args));
    let t0 = cpu_ns();
    r.draw(&mut eng, start, None, &[]);
    let t_first = cpu_ns() - t0;
    let m3 = rss_mb();
    if args.iter().any(|a| a == "--trim") {
        let before = rss_mb();
        eng.trim_memory();
        let after = rss_mb();
        let mut e3 = engine(spin);
        e3.frame(start, None);
        e3.trim_memory();
        e3.set(StatePatch {
            yaw: Some(0.3),
            ..StatePatch::default()
        });
        let t0 = cpu_ns();
        e3.frame(start, None);
        println!(
            "  trim_memory: rss {before:.1} -> {after:.1} MB; a later new view rebuilds the cloud and composes in {:.0} ms",
            (cpu_ns() - t0) as f64 / 1e6
        );
    }
    println!(
        "  rss: process {m0:.1} MB, + engine {:.1} (a second engine + {:.1}), + renderer and first draw {:.1} MB",
        m1 - m0,
        m2 - m1,
        m3 - m2
    );
    // warm-up (atlas sprite sizes, caches)
    for k in 1..=40 {
        r.draw(&mut eng, start + k, None, &[]);
        eng2.frame_with_static(start + k, None);
    }
    let base = start + 41;
    let t0 = cpu_ns();
    for k in 0..frames {
        eng2.frame_with_static(base + k, None);
    }
    let t_eng = cpu_ns() - t0;
    #[cfg(feature = "phase-timers")]
    {
        render::phase::take();
        engine::compose::phase::take();
    }
    let (mut area, mut nrects) = (0i64, 0usize);
    let mut t_draw = 0;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for k in 0..frames {
        if paced {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let t0 = cpu_ns();
        let d = r.draw(&mut eng, base + k, None, &[]);
        t_draw += cpu_ns() - t0;
        nrects += d.rects.len();
        area += d.rects.iter().map(|r| i64::from(r.w * r.h)).sum::<i64>();
        // FNV-1a over every pixel of every frame
        for &p in r.pixels() {
            hash = (hash ^ u64::from(p)).wrapping_mul(0x100_0000_01b3);
        }
    }
    #[cfg(feature = "phase-timers")]
    {
        let show = |names: &[&str], ms: &[f64], div: f64| {
            let v: Vec<String> = names
                .iter()
                .zip(ms)
                .map(|(n, v)| format!("{n} {:.3}", v / div))
                .collect();
            v.join(", ")
        };
        println!(
            "  draw phases, wall ms/frame: {}",
            show(&render::phase::NAMES, &render::phase::take(), frames as f64)
        );
        let composes = if spin { frames as f64 } else { 1.0 };
        println!(
            "  compose phases, wall ms/compose: {}",
            show(
                &engine::compose::phase::NAMES,
                &engine::compose::phase::take(),
                composes
            )
        );
    }
    let per = |ns: u64| ns as f64 / 1e6 / frames as f64;
    println!(
        "{}: engine new {:.1} ms, first draw {:.1} ms | per frame over {frames}: engine {:.3} ms, draw (incl. engine) {:.3} ms \
         => renderer ~{:.3} ms | damage {:.1} %, {:.0} rects | hash {hash:016x}",
        if spin { "spin" } else { "still" },
        t_new as f64 / 1e6,
        t_first as f64 / 1e6,
        per(t_eng),
        per(t_draw),
        per(t_draw) - per(t_eng),
        area as f64 / frames as f64 / (800.0 * 833.0) * 100.0,
        nrects as f64 / frames as f64,
    );
}
