//! Golden-fixture tests: the Rust engine against the JS engine (`xl/tree_xl.js`).
//!
//! Fixtures live in `tests/golden/*.json.gz`; their format is documented in the header comment of
//! `tools/dump_golden.js`. This file holds the reusable machinery (loader, typed-array decoders,
//! `assert_grid` + `Budget`, diff PNG writer) and the tests that use it. Later tasks add scenario
//! replay helpers and more tests below.
#![allow(dead_code)] // shared helpers: not every test binary section uses all of them yet

use std::io::Read;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde_json::Value;

use engine::ornaments::{OrnamentSpec, Sprite};
use engine::state::StatePatch;
use engine::strands::StrandKind;
use engine::{Core, GridRef as CoreGrid, cloud, color, jsmath};

// ====================================================================================== fixture loader

pub const COLS: usize = 160;
pub const ROWS: usize = 100;
pub const N: usize = COLS * ROWS;

pub struct Checkpoint {
    pub what: String,
    pub args: Value,
    pub data: Value,
}

pub struct Fixture {
    pub name: String,
    pub checkpoints: Vec<Checkpoint>,
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden")
}

/// Load and parse `tests/golden/<name>.json.gz`.
pub fn load(name: &str) -> Fixture {
    let path = golden_dir().join(format!("{name}.json.gz"));
    let file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
    let mut text = String::new();
    flate2::read::GzDecoder::new(file)
        .read_to_string(&mut text)
        .unwrap_or_else(|e| panic!("gunzip {}: {e}", path.display()));
    let mut root: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    let list = root["checkpoints"].take();
    let checkpoints = list
        .as_array()
        .unwrap_or_else(|| panic!("{name}: no checkpoints array"))
        .iter()
        .map(|c| Checkpoint {
            what: c["what"].as_str().expect("checkpoint.what").to_string(),
            args: c["args"].clone(),
            data: c["data"].clone(),
        })
        .collect();
    Fixture {
        name: name.to_string(),
        checkpoints,
    }
}

impl Fixture {
    /// All checkpoints of one kind, in file order.
    pub fn all(&self, what: &str) -> Vec<&Checkpoint> {
        self.checkpoints.iter().filter(|c| c.what == what).collect()
    }
    /// The `nth` checkpoint of kind `what`.
    pub fn nth(&self, what: &str, nth: usize) -> &Checkpoint {
        self.all(what)
            .get(nth)
            .copied()
            .unwrap_or_else(|| panic!("{}: no `{what}` checkpoint #{nth}", self.name))
    }
}

impl Checkpoint {
    /// base64 typed arrays stored under `data[key]` (little-endian).
    pub fn bytes(&self, key: &str) -> Vec<u8> {
        b64(self.data[key]
            .as_str()
            .unwrap_or_else(|| panic!("data.{key} is not a string")))
    }
    pub fn u8s(&self, key: &str) -> Vec<u8> {
        self.bytes(key)
    }
    pub fn u16s(&self, key: &str) -> Vec<u16> {
        chunks::<2, u16>(&self.bytes(key), u16::from_le_bytes)
    }
    pub fn u32s(&self, key: &str) -> Vec<u32> {
        chunks::<4, u32>(&self.bytes(key), u32::from_le_bytes)
    }
    pub fn i32s(&self, key: &str) -> Vec<i32> {
        chunks::<4, i32>(&self.bytes(key), i32::from_le_bytes)
    }
    pub fn f32s(&self, key: &str) -> Vec<f32> {
        chunks::<4, f32>(&self.bytes(key), f32::from_le_bytes)
    }
    pub fn f64s(&self, key: &str) -> Vec<f64> {
        chunks::<8, f64>(&self.bytes(key), f64::from_le_bytes)
    }
}

pub fn b64(s: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(s).expect("base64")
}

#[allow(clippy::chunks_exact_to_as_chunks)]
fn chunks<const W: usize, T>(bytes: &[u8], f: fn([u8; W]) -> T) -> Vec<T> {
    assert_eq!(bytes.len() % W, 0, "typed array length is not a multiple of {W}");
    bytes.chunks_exact(W).map(|c| f(c.try_into().unwrap())).collect()
}

/// A double stored as 16 lowercase hex digits of its IEEE-754 bit pattern (helpers fixtures).
pub fn fx(v: &Value) -> f64 {
    let s = v.as_str().unwrap_or_else(|| panic!("f64 hex expected, got {v}"));
    f64::from_bits(u64::from_str_radix(s, 16).unwrap_or_else(|e| panic!("bad f64 hex {s:?}: {e}")))
}

/// A `[r, g, b]` triple of f64 hex values.
pub fn fx3(v: &Value) -> [f64; 3] {
    let a = v.as_array().expect("array of 3");
    assert_eq!(a.len(), 3);
    [fx(&a[0]), fx(&a[1]), fx(&a[2])]
}

// ====================================================================================== grid comparison

/// Borrowed view of one composed frame / static grid. `bg` is -1 for "no background colour", otherwise 0xRRGGBB;
/// `fg` is 0xRRGGBB with bit 24 = bold. `decor`, when given, marks cells that belong to an ornament, bulb or strand
/// (the caller derives it, e.g. from `layer == 7`): those cells must match in glyph even under a lenient budget.
#[derive(Clone, Copy)]
pub struct GridRef<'a> {
    pub cols: usize,
    pub ch: &'a [u16],
    pub fg: &'a [u32],
    pub bg: &'a [i32],
    pub decor: Option<&'a [bool]>,
}

impl<'a> GridRef<'a> {
    /// A grid of the standard 160x100 size without a decoration mask.
    pub fn new(ch: &'a [u16], fg: &'a [u32], bg: &'a [i32]) -> Self {
        GridRef {
            cols: COLS,
            ch,
            fg,
            bg,
            decor: None,
        }
    }
    pub fn with_decor(mut self, decor: &'a [bool]) -> Self {
        self.decor = Some(decor);
        self
    }
    fn len(&self) -> usize {
        self.ch.len()
    }
}

/// How much a grid may deviate from the expected one.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// Largest fraction of cells that may differ.
    pub max_cell_fraction: f64,
    /// Largest allowed difference per colour channel (0..255) before a cell counts as different.
    pub channel_tol: u32,
    /// Cells flagged in `decor` (of either grid) must match in glyph: no decoration cell missing or added.
    pub strict_decor: bool,
}

impl Budget {
    /// Bit-exact: every cell must be identical.
    pub const EXACT: Budget = Budget {
        max_cell_fraction: 0.0,
        channel_tol: 0,
        strict_decor: true,
    };
    /// The spec's budget: at most 0.2 % of cells differ (32 of 16,000), colour within 2/255 per channel,
    /// no ornament / bulb / strand cell missing or added.
    pub const SPEC: Budget = Budget {
        max_cell_fraction: 0.002,
        channel_tol: 2,
        strict_decor: true,
    };

    fn max_cells(&self, n: usize) -> usize {
        (n as f64 * self.max_cell_fraction + 1e-9).floor() as usize
    }
}

fn channels(c: u32) -> [i32; 3] {
    [((c >> 16) & 255) as i32, ((c >> 8) & 255) as i32, (c & 255) as i32]
}

fn colour_differs(a: u32, b: u32, tol: u32) -> bool {
    let (x, y) = (channels(a), channels(b));
    (0..3).any(|k| (x[k] - y[k]).unsigned_abs() > tol)
}

#[derive(Default, Debug)]
pub struct Diff {
    pub cells: Vec<usize>,
    pub decor_cells: Vec<usize>,
}

/// Compare two grids under a budget (no panic, no file output).
pub fn diff_grids(got: GridRef, want: GridRef, budget: Budget) -> Diff {
    assert_eq!(got.len(), want.len(), "grid sizes differ");
    assert!(
        got.fg.len() == got.len() && got.bg.len() == got.len(),
        "got: ch/fg/bg lengths differ"
    );
    assert!(
        want.fg.len() == want.len() && want.bg.len() == want.len(),
        "want: ch/fg/bg lengths differ"
    );
    assert_eq!(got.cols, want.cols, "grids have different column counts");
    assert!(
        got.cols > 0 && got.len().is_multiple_of(got.cols),
        "grid length {} is not a multiple of cols {}",
        got.len(),
        got.cols
    );
    for (who, g) in [("got", got), ("want", want)] {
        if let Some(m) = g.decor {
            assert_eq!(
                m.len(),
                g.len(),
                "{who}: decor mask has {} cells but the grid has {}",
                m.len(),
                g.len()
            );
        }
    }
    let mut d = Diff::default();
    for i in 0..got.len() {
        let bold_differs = (got.fg[i] ^ want.fg[i]) & 0x100_0000 != 0;
        let bg_differs = match (got.bg[i] < 0, want.bg[i] < 0) {
            (true, true) => false,
            (false, false) => colour_differs(got.bg[i] as u32, want.bg[i] as u32, budget.channel_tol),
            _ => true,
        };
        let differs = got.ch[i] != want.ch[i]
            || bold_differs
            || bg_differs
            || colour_differs(got.fg[i], want.fg[i], budget.channel_tol);
        if !differs {
            continue;
        }
        d.cells.push(i);
        let decor = got.decor.is_some_and(|m| m[i]) || want.decor.is_some_and(|m| m[i]);
        if decor && (got.ch[i] != want.ch[i] || budget.channel_tol == 0) {
            d.decor_cells.push(i);
        }
    }
    d
}

/// Assert `got` matches `want` within `budget`. On failure writes `target/golden-diff/<name>-<label>.png`
/// (left: expected grid, right: expected grid dimmed with the differing cells in red) and panics with a summary.
pub fn assert_grid(name: &str, label: &str, got: GridRef, want: GridRef, budget: Budget) {
    let d = diff_grids(got, want, budget);
    let allowed = budget.max_cells(got.len());
    let too_many = d.cells.len() > allowed;
    let decor_bad = budget.strict_decor && !d.decor_cells.is_empty();
    if !too_many && !decor_bad {
        return;
    }
    let png = write_diff_png(name, label, got, want, &d);
    let first: Vec<String> = d
        .cells
        .iter()
        .take(8)
        .map(|&i| {
            format!(
                "  cell {i} (x={}, y={}): got ch={:#06x} fg={:#09x} bg={}  want ch={:#06x} fg={:#09x} bg={}",
                i % got.cols,
                i / got.cols,
                got.ch[i],
                got.fg[i],
                got.bg[i],
                want.ch[i],
                want.fg[i],
                want.bg[i]
            )
        })
        .collect();
    panic!(
        "{name}/{label}: {} of {} cells differ (allowed {allowed}), {} decoration cells differ; diff image: {}\n{}",
        d.cells.len(),
        got.len(),
        d.decor_cells.len(),
        png.display(),
        first.join("\n")
    );
}

const PX: usize = 4; // pixels per cell in the diff image

fn diff_dir() -> PathBuf {
    // <workspace>/target/golden-diff  (engine's manifest dir is <workspace>/engine)
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("target")
        .join("golden-diff")
}

fn render_cell(fg: u32, bg: i32, ch: u16, dim: f64) -> [u8; 3] {
    let src = if ch != 32 && ch != 0 {
        fg & 0xff_ffff
    } else if bg >= 0 {
        bg as u32
    } else {
        0
    };
    let c = channels(src);
    [0, 1, 2].map(|k| (c[k] as f64 * dim) as u8)
}

fn write_diff_png(name: &str, label: &str, got: GridRef, want: GridRef, d: &Diff) -> PathBuf {
    let dir = diff_dir();
    std::fs::create_dir_all(&dir).expect("create golden-diff dir");
    let path = dir.join(format!("{name}-{label}.png"));
    let (cols, rows) = (want.cols, want.len() / want.cols);
    let (w, h) = (cols * PX * 2 + 8, rows * PX);
    let mut img = vec![0u8; w * h * 3];
    let mut differing = vec![false; want.len()];
    for &i in &d.cells {
        differing[i] = true;
    }
    for i in 0..want.len() {
        let (cx, cy) = (i % cols, i / cols);
        let left = render_cell(want.fg[i], want.bg[i], want.ch[i], 1.0);
        let right = if differing[i] {
            // red where it differs; brighter when it is a decoration cell
            if got.decor.is_some_and(|m| m[i]) || want.decor.is_some_and(|m| m[i]) {
                [255, 255, 0]
            } else {
                [255, 0, 0]
            }
        } else {
            render_cell(want.fg[i], want.bg[i], want.ch[i], 0.35)
        };
        for py in 0..PX {
            for px in 0..PX {
                let y = cy * PX + py;
                for (x0, c) in [(cx * PX + px, left), (cols * PX + 8 + cx * PX + px, right)] {
                    let o = (y * w + x0) * 3;
                    img[o..o + 3].copy_from_slice(&c);
                }
            }
        }
    }
    let file = std::fs::File::create(&path).expect("create diff png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("png header")
        .write_image_data(&img)
        .expect("png data");
    path
}

// ====================================================================================== self-tests of the harness

fn grid(ch: u16, fg: u32, bg: i32) -> (Vec<u16>, Vec<u32>, Vec<i32>) {
    (vec![ch; 100], vec![fg; 100], vec![bg; 100])
}

#[test]
fn budget_semantics() {
    let (c, f, b) = grid(65, 0x102030, -1);
    let want = GridRef {
        cols: 10,
        ch: &c,
        fg: &f,
        bg: &b,
        decor: None,
    };
    // identical
    assert_grid("selftest", "same", want, want, Budget::EXACT);
    // one cell off by 2/255 in one channel: fails EXACT, passes SPEC
    let mut f2 = f.clone();
    f2[5] = 0x102232;
    let got = GridRef { fg: &f2, ..want };
    assert_eq!(diff_grids(got, want, Budget::EXACT).cells, vec![5]);
    assert!(diff_grids(got, want, Budget::SPEC).cells.is_empty());
    // 3/255 off counts as a differing cell under SPEC but 1 cell of 100 is over the 0.2 % allowance
    f2[5] = 0x102233;
    let got = GridRef { fg: &f2, ..want };
    assert_eq!(diff_grids(got, want, Budget::SPEC).cells, vec![5]);
    // bold bit and bg presence count as differences
    f2[5] = 0x1102030;
    let got = GridRef { fg: &f2, ..want };
    assert_eq!(diff_grids(got, want, Budget::SPEC).cells, vec![5]);
    let mut b2 = b.clone();
    b2[7] = 0;
    let got = GridRef { bg: &b2, ..want };
    assert_eq!(diff_grids(got, want, Budget::SPEC).cells, vec![7]);
    // decoration: glyph mismatch on a decor cell is flagged, a colour-only (in tolerance) one is not even a difference
    let mut c2 = c.clone();
    c2[9] = 66;
    let mut decor = vec![false; 100];
    decor[9] = true;
    let got = GridRef {
        ch: &c2,
        decor: Some(&decor),
        ..want
    };
    assert_eq!(diff_grids(got, want, Budget::SPEC).decor_cells, vec![9]);
    // budget count: 16,000 cells allow 32
    assert_eq!(Budget::SPEC.max_cells(16_000), 32);
    assert_eq!(Budget::EXACT.max_cells(16_000), 0);
}

#[test]
fn assert_grid_writes_diff_image_on_failure() {
    let (c, f, b) = grid(65, 0x102030, -1);
    let want = GridRef {
        cols: 10,
        ch: &c,
        fg: &f,
        bg: &b,
        decor: None,
    };
    let mut c2 = c.clone();
    c2[3] = 70;
    let got = GridRef { ch: &c2, ..want };
    let r = std::panic::catch_unwind(|| assert_grid("selftest", "fail", got, want, Budget::EXACT));
    assert!(r.is_err(), "EXACT must fail on a differing cell");
    assert!(diff_dir().join("selftest-fail.png").exists());
}

/// A COLSxROWS grid of one glyph for the SPEC-boundary tests.
fn full_grid(ch: u16) -> (Vec<u16>, Vec<u32>, Vec<i32>) {
    (vec![ch; N], vec![0x336699; N], vec![-1; N])
}

/// Run `assert_grid` on the standard grid where the first `n` cells have a different glyph; true when it passed.
fn spec_with_differing_cells(n: usize, label: &str) -> bool {
    let (c, f, b) = full_grid(65);
    let want = GridRef::new(&c, &f, &b);
    let mut c2 = c.clone();
    c2[..n].fill(66);
    let got = GridRef::new(&c2, &f, &b);
    std::panic::catch_unwind(|| assert_grid("selftest", label, got, want, Budget::SPEC)).is_ok()
}

#[test]
fn assert_grid_spec_boundary_is_32_cells_of_16000() {
    assert!(
        spec_with_differing_cells(32, "boundary-32"),
        "32 of 16,000 differing cells must pass SPEC"
    );
    assert!(
        !spec_with_differing_cells(33, "boundary-33"),
        "33 of 16,000 differing cells must fail SPEC"
    );
}

#[test]
fn assert_grid_strict_decor_fails_a_missing_decoration_cell() {
    let (c, f, b) = full_grid(65);
    let mut decor = vec![false; N];
    decor[1234] = true;
    // the expected grid has a decoration glyph that the actual grid lacks
    let mut c_want = c.clone();
    c_want[1234] = 79;
    let want = GridRef::new(&c_want, &f, &b).with_decor(&decor);
    let got = GridRef::new(&c, &f, &b);
    // one cell is well inside the 32-cell allowance, but it is a decoration cell
    let strict = std::panic::catch_unwind(|| assert_grid("selftest", "decor-missing", got, want, Budget::SPEC));
    assert!(
        strict.is_err(),
        "a missing decoration cell must fail under strict_decor"
    );
    let lenient = Budget {
        strict_decor: false,
        ..Budget::SPEC
    };
    assert_grid("selftest", "decor-lenient", got, want, lenient);
}

#[test]
#[should_panic(expected = "decor mask has 10 cells")]
fn diff_grids_rejects_a_decor_mask_of_the_wrong_size() {
    let (c, f, b) = full_grid(65);
    let short = vec![false; 10];
    let want = GridRef::new(&c, &f, &b);
    let got = GridRef::new(&c, &f, &b).with_decor(&short);
    diff_grids(got, want, Budget::EXACT);
}

#[test]
#[should_panic(expected = "different column counts")]
fn diff_grids_rejects_different_column_counts() {
    let (c, f, b) = full_grid(65);
    let want = GridRef::new(&c, &f, &b);
    let got = GridRef { cols: 80, ..want };
    diff_grids(got, want, Budget::EXACT);
}

// ====================================================================================== helpers_match_js

/// Every vector of `helpers.json.gz`: floats bit-for-bit (NaN: both NaN), integers `==`.
#[test]
fn helpers_match_js() {
    let fix = load("helpers");
    let cp = fix.nth("helpers", 0);
    let h = &cp.data;
    let arr = |k: &str| h[k].as_array().unwrap_or_else(|| panic!("helpers.{k} missing")).clone();
    let mut counts: Vec<(&str, usize)> = Vec::new();

    // equal bits, except that every NaN matches every NaN (the fixture stores NaN canonically)
    let same = |got: f64, want: f64| got.is_nan() && want.is_nan() || got.to_bits() == want.to_bits();
    macro_rules! check {
        ($name:expr, $got:expr, $want:expr, $ctx:expr) => {{
            let (g, w): (f64, f64) = ($got, $want);
            assert!(
                same(g, w),
                "{}: got {g:?} ({:#018x}) want {w:?} ({:#018x}) for {}",
                $name,
                g.to_bits(),
                w.to_bits(),
                $ctx
            );
        }};
    }
    macro_rules! check3 {
        ($name:expr, $got:expr, $want:expr, $ctx:expr) => {{
            let (g, w): ([f64; 3], [f64; 3]) = ($got, $want);
            for k in 0..3 {
                assert!(
                    same(g[k], w[k]),
                    "{}[{k}]: got {:?} want {:?} for {}",
                    $name,
                    g[k],
                    w[k],
                    $ctx
                );
            }
        }};
    }

    for v in arr("hash") {
        let a: Vec<f64> = v["in"].as_array().unwrap().iter().map(fx).collect();
        let got = jsmath::hash(
            jsmath::to_int32(a[0]),
            jsmath::to_int32(a[1]),
            jsmath::to_int32(a[2]),
            jsmath::to_int32(a[3]),
        );
        check!("hash", got, fx(&v["out"]), format!("{a:?}"));
    }
    counts.push(("hash", arr("hash").len()));

    for v in arr("rng") {
        let seed = fx(&v["seed"]);
        let mut r = jsmath::Rng::new(seed);
        for (i, o) in v["out"].as_array().unwrap().iter().enumerate() {
            check!("rng", r.next(), fx(o), format!("seed {seed:?} output {i}"));
        }
    }
    counts.push(("rng", arr("rng").len()));

    for v in arr("pack") {
        let c = fx3(&v["in"]);
        assert_eq!(color::pack(c) as i64, v["out"].as_i64().unwrap(), "pack {c:?}");
    }
    for v in arr("unpack") {
        let p = v["in"].as_i64().unwrap() as i32 as u32; // JS ints (possibly negative) -> the same 32 bits
        check3!("unpack", color::unpack(p), fx3(&v["out"]), format!("{p:#x}"));
    }
    counts.push(("pack", arr("pack").len()));
    counts.push(("unpack", arr("unpack").len()));

    for v in arr("round") {
        let x = fx(&v["in"]);
        check!("round", jsmath::js_round(x), fx(&v["out"]), format!("{x:?}"));
    }
    for v in arr("floorceil") {
        let x = fx(&v["in"]);
        check!("floor", x.floor(), fx(&v["floor"]), format!("{x:?}"));
        check!("ceil", x.ceil(), fx(&v["ceil"]), format!("{x:?}"));
    }
    for v in arr("maxmin") {
        let (a, b) = (fx(&v["a"]), fx(&v["b"]));
        check!("max", jsmath::js_max(a, b), fx(&v["max"]), format!("{a:?},{b:?}"));
        check!("min", jsmath::js_min(a, b), fx(&v["min"]), format!("{a:?},{b:?}"));
    }
    counts.push(("round", arr("round").len()));
    counts.push(("floorceil", arr("floorceil").len()));
    counts.push(("maxmin", arr("maxmin").len()));

    for v in arr("toint") {
        let x = fx(&v["in"]);
        assert_eq!(
            jsmath::to_int32(x) as i64,
            v["i32"].as_i64().unwrap(),
            "to_int32({x:?})"
        );
        assert_eq!(
            jsmath::to_uint32(x) as i64,
            v["u32"].as_i64().unwrap(),
            "to_uint32({x:?})"
        );
    }
    for v in arr("imul") {
        let (a, b) = (v["a"].as_i64().unwrap() as i32, v["b"].as_i64().unwrap() as i32);
        assert_eq!(jsmath::imul(a, b) as i64, v["out"].as_i64().unwrap(), "imul({a},{b})");
    }
    for v in arr("shift") {
        // shifts are plain Rust shifts with the count masked to 5 bits, as JS does
        let (a, n) = (v["a"].as_i64().unwrap() as i32, v["n"].as_u64().unwrap() as u32);
        assert_eq!((a << (n & 31)) as i64, v["shl"].as_i64().unwrap(), "{a} << {n}");
        assert_eq!((a >> (n & 31)) as i64, v["shr"].as_i64().unwrap(), "{a} >> {n}");
        assert_eq!(
            ((a as u32) >> (n & 31)) as i64,
            v["ushr"].as_i64().unwrap(),
            "{a} >>> {n}"
        );
    }
    counts.push(("toint", arr("toint").len()));
    counts.push(("imul", arr("imul").len()));
    counts.push(("shift", arr("shift").len()));

    macro_rules! unary {
        ($key:expr, $f:expr) => {{
            let v = arr($key);
            for e in &v {
                let x = fx(&e["in"]);
                check!($key, $f(x), fx(&e["out"]), format!("{x:?}"));
            }
            counts.push(($key, v.len()));
        }};
    }
    unary!("sin", jsmath::sin);
    unary!("cos", jsmath::cos);
    unary!("exp", jsmath::exp);
    unary!("acos", jsmath::acos);
    unary!("sqrt", jsmath::sqrt);

    macro_rules! binary {
        ($key:expr, $f:expr) => {{
            let v = arr($key);
            for e in &v {
                let (a, b) = (fx(&e["a"]), fx(&e["b"]));
                check!($key, $f(a, b), fx(&e["out"]), format!("{a:?},{b:?}"));
            }
            counts.push(($key, v.len()));
        }};
    }
    binary!("pow", jsmath::pow);
    binary!("atan2", jsmath::atan2);
    for key in ["hypot2"] {
        let v = arr(key);
        for e in &v {
            let (a, b) = (fx(&e["a"]), fx(&e["b"]));
            check!(key, jsmath::hypot(&[a, b]), fx(&e["out"]), format!("{a:?},{b:?}"));
        }
        counts.push((key, v.len()));
    }
    let v = arr("hypot3");
    for e in &v {
        let (a, b, c) = (fx(&e["a"]), fx(&e["b"]), fx(&e["c"]));
        check!(
            "hypot3",
            jsmath::hypot(&[a, b, c]),
            fx(&e["out"]),
            format!("{a:?},{b:?},{c:?}")
        );
    }
    counts.push(("hypot3", v.len()));

    for e in arr("clamp") {
        let (x, a, b) = (fx(&e["x"]), fx(&e["a"]), fx(&e["b"]));
        check!(
            "clamp",
            jsmath::clamp(x, a, b),
            fx(&e["out"]),
            format!("{x:?},{a:?},{b:?}")
        );
    }
    for e in arr("smooth") {
        let (a, b, x) = (fx(&e["a"]), fx(&e["b"]), fx(&e["x"]));
        check!(
            "smooth",
            jsmath::smooth(a, b, x),
            fx(&e["out"]),
            format!("{a:?},{b:?},{x:?}")
        );
    }
    for e in arr("mix") {
        let (a, b, t) = (fx(&e["a"]), fx(&e["b"]), fx(&e["t"]));
        check!("mix", jsmath::mix(a, b, t), fx(&e["out"]), format!("{a:?},{b:?},{t:?}"));
    }
    for e in arr("mix3") {
        let (a, b, t) = (fx3(&e["a"]), fx3(&e["b"]), fx(&e["t"]));
        check3!(
            "mix3",
            jsmath::mix3(a, b, t),
            fx3(&e["out"]),
            format!("{a:?},{b:?},{t:?}")
        );
    }
    for e in arr("norm3") {
        let v = fx3(&e["in"]);
        check3!("norm3", jsmath::norm3(v), fx3(&e["out"]), format!("{v:?}"));
    }
    for k in ["clamp", "smooth", "mix", "mix3", "norm3"] {
        counts.push((k, arr(k).len()));
    }

    for e in arr("tone1") {
        let x = fx(&e["in"]);
        check!("tone1", color::tone1(x), fx(&e["out"]), format!("{x:?}"));
    }
    for e in arr("tone") {
        let c = fx3(&e["in"]);
        check3!("tone", color::tone(c), fx3(&e["out"]), format!("{c:?}"));
    }
    for e in arr("lum") {
        let c = fx3(&e["in"]);
        check!("lum", color::lum(c), fx(&e["out"]), format!("{c:?}"));
    }
    for e in arr("hex") {
        let s = e["in"].as_str().unwrap();
        check3!("hex", color::hex(s), fx3(&e["out"]), s);
    }
    for k in ["tone1", "tone", "lum", "hex"] {
        counts.push((k, arr(k).len()));
    }

    for e in arr("palette") {
        let p: Vec<(f64, [f64; 3])> = e["P"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (fx(&s[0]), color::hex(s[1].as_str().unwrap())))
            .collect();
        let v = fx(&e["v"]);
        check3!(
            "palette",
            color::palette(&p, v),
            fx3(&e["out"]),
            format!("{p:?} @ {v:?}")
        );
    }
    counts.push(("palette", arr("palette").len()));

    for e in arr("normHex") {
        let want = e["out"].as_str().map(str::to_string);
        match e["in"].as_str() {
            Some(s) => assert_eq!(color::norm_hex(s), want, "norm_hex({s:?})"),
            // non-string JSON values (numbers, null, booleans, arrays, objects) are not representable as &str
            // and normHex answers null for all of them
            None => assert!(want.is_none(), "non-string input {} must normalise to null", e["in"]),
        }
    }
    counts.push(("normHex", arr("normHex").len()));

    for e in arr("tinselBase") {
        let s = e["in"].as_str().unwrap();
        check3!("tinselBase", color::tinsel_base(s), fx3(&e["out"]), s);
    }
    counts.push(("tinselBase", arr("tinselBase").len()));
    // `tinselRGB` depends on engine state (state.tinselColor) and is ported with the engine proper.

    for (k, n) in &counts {
        assert!(*n > 0, "helpers section {k} is empty");
    }
    // every section the fixture holds (bar the one deferred above) must have been looked at
    let seen: Vec<&str> = counts.iter().map(|(k, _)| *k).collect();
    for key in h.as_object().unwrap().keys() {
        let covered = seen.contains(&key.as_str()) || key == "tinselRGB";
        assert!(covered, "helpers section {key} is not checked");
    }
}

// ====================================================================================== cloud_matches_js

const CLOUD_STRIDE: usize = 61;

fn f32_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(bytes);
    c.sum()
}

/// The 16 cloud arrays in the fixture's order, as (JS name, element width, first `ns` elements as LE bytes).
fn cloud_arrays(c: &cloud::Cloud) -> Vec<(&'static str, usize, Vec<u8>)> {
    let f = |name, v: &Vec<f32>| (name, 4, f32_bytes(&v[..c.ns]));
    vec![
        f("CXs", &c.x),
        f("CYs", &c.y),
        f("CZs", &c.z),
        f("CNX", &c.nx),
        f("CNY", &c.ny),
        f("CNZ", &c.nz),
        f("CS", &c.s),
        f("CH", &c.h),
        f("CTONE", &c.tone),
        f("CW", &c.w),
        f("CPHI", &c.phi),
        f("CSX", &c.sx),
        f("CSY", &c.sy),
        f("CSZ", &c.sz),
        ("CK", 1, c.k[..c.ns].to_vec()),
        ("CM", 1, c.m[..c.ns].to_vec()),
    ]
}

/// First element index where `got` and `want` differ (compared over their common length, in whole elements).
fn first_element_diff(got: &[u8], want: &[u8], width: usize) -> Option<usize> {
    let n = got.len().min(want.len()) / width * width;
    (0..n / width).find(|&i| got[i * width..(i + 1) * width] != want[i * width..(i + 1) * width])
}

fn check_cloud(name: &str, messy: f64) {
    let fix = load(name);
    let cp = fix.nth("cloud", 0);
    let d = &cp.data;
    let (tiers, cloud) = cloud::build_cloud(2026, messy);
    let mut errors: Vec<String> = Vec::new();

    let want_ns = d["ns"].as_u64().expect("ns") as usize;
    if cloud.ns != want_ns {
        errors.push(format!("ns: got {} want {want_ns}", cloud.ns));
    }

    // tier table: [k, yA, drop, yR, Rr, nB, off] per tier, f64 bits
    let want_t = cp.f64s("tiers");
    if tiers.len() * 7 != want_t.len() {
        errors.push(format!("tier count: got {} want {}", tiers.len(), want_t.len() / 7));
    }
    for (i, t) in tiers.iter().enumerate() {
        let got = [t.k as f64, t.y_a, t.drop, t.y_r, t.rr, t.n_b as f64, t.off];
        for (j, fname) in ["k", "yA", "drop", "yR", "Rr", "nB", "off"].iter().enumerate() {
            let want = want_t[i * 7 + j];
            if got[j].to_bits() != want.to_bits() {
                errors.push(format!(
                    "tier {i}.{fname}: got {:?} ({:#018x}) want {want:?} ({:#018x})",
                    got[j],
                    got[j].to_bits(),
                    want.to_bits()
                ));
            }
        }
    }

    assert_eq!(d["stride"].as_u64(), Some(CLOUD_STRIDE as u64));
    let prefix_n = d["prefix"].as_u64().expect("prefix") as usize;
    let b64_of = |group: &str, arr: &str| {
        b64(d[group][arr]
            .as_str()
            .unwrap_or_else(|| panic!("{group}.{arr} missing")))
    };
    for (arr, width, bytes) in cloud_arrays(&cloud) {
        let want_crc = d["crc32"][arr]
            .as_u64()
            .unwrap_or_else(|| panic!("crc32.{arr} missing")) as u32;
        let got_crc = crc32(&bytes);
        if got_crc == want_crc && cloud.ns == want_ns {
            continue;
        }
        // locate the first mismatch for the failure message: sample (every 61st element) and the stored prefix
        let sample_want = b64_of("sample", arr);
        let sample_got: Vec<u8> = (0..cloud.ns.div_ceil(CLOUD_STRIDE))
            .flat_map(|i| bytes[i * CLOUD_STRIDE * width..(i * CLOUD_STRIDE + 1) * width].to_vec())
            .collect();
        let at_sample = first_element_diff(&sample_got, &sample_want, width).map(|i| i * CLOUD_STRIDE);
        let prefix_want = b64_of("arrays", arr);
        let at_prefix = first_element_diff(&bytes[..prefix_n.min(cloud.ns) * width], &prefix_want, width);
        errors.push(format!(
            "{arr}: crc32 got {got_crc:#010x} want {want_crc:#010x}; first mismatch in prefix: {at_prefix:?}, in stride-61 sample: element {at_sample:?}"
        ));
    }
    assert!(
        errors.is_empty(),
        "{name}: {} mismatches\n{}",
        errors.len(),
        errors.join("\n")
    );
}

#[test]
fn cloud_matches_js() {
    check_cloud("cloud_m0", 0.0);
    check_cloud("cloud_m30", 0.3);
    check_cloud("cloud_m90", 0.9);
}

// ====================================================================================== background

fn f32_bits_diff(name: &str, got: &[f32], want: &[f32], errors: &mut Vec<String>) {
    if got.len() != want.len() {
        errors.push(format!("{name}: length got {} want {}", got.len(), want.len()));
        return;
    }
    let bad: Vec<usize> = (0..got.len())
        .filter(|&i| got[i].to_bits() != want[i].to_bits())
        .collect();
    if let Some(&i) = bad.first() {
        errors.push(format!(
            "{name}: {} elements differ, first at {i} (cell {},{}): got {:?} want {:?}",
            bad.len(),
            i % COLS,
            i / COLS,
            got[i],
            want[i]
        ));
    }
}

fn check_background(name: &str) {
    let fix = load(name);
    let cp = fix.nth("background", 0);
    let (want_ch, want_fg, want_bg) = (cp.u16s("bch"), cp.u32s("bfg"), cp.i32s("bbg"));
    let want_layer = cp.u8s("blayer");
    let f32s = |k: &str| cp.f32s(k);

    // create() builds the background from the default (messy 0.3) cloud; the cloud_m90 scenario then does
    // set({messy: 0.9}), which rebuilds only the cloud. So the expected background is the default one for both.
    let core = Core::new(2026);
    let (bgd, sm) = (&core.bg, &core.sm);

    let mut errors = Vec::new();
    f32_bits_diff("smap", &sm.data, &f32s("smap"), &mut errors);
    f32_bits_diff("bzb", &bgd.zb, &f32s("bzb"), &mut errors);
    f32_bits_diff("bLIT", &bgd.lit, &f32s("bLIT"), &mut errors);
    if bgd.layer != want_layer {
        let n = (0..N).filter(|&i| bgd.layer[i] != want_layer[i]).count();
        errors.push(format!("blayer: {n} cells differ"));
    }
    assert!(errors.is_empty(), "{name}: {}", errors.join("\n"));
    assert_grid(
        name,
        "background",
        GridRef::new(&bgd.ch, &bgd.fg, &bgd.bg),
        GridRef::new(&want_ch, &want_fg, &want_bg),
        Budget::EXACT,
    );
}

#[test]
fn background_matches_js() {
    check_background("cloud_m30");
    check_background("cloud_m90");
}

// ====================================================================================== scenario replay

/// `tools/golden_scenarios.json`: the scenario list the fixtures were dumped from.
fn scenarios_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tools")
        .join("golden_scenarios.json")
}

fn scenario(name: &str) -> Value {
    let path = scenarios_path();
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let root: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    root["scenarios"]
        .as_array()
        .expect("scenarios array")
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no scenario named {name}"))
        .clone()
}

/// Replay scenario `name` on a fresh Rust `Core` (`tools/dump_golden.js` header documents the ops) and call
/// `on_checkpoint(core, checkpoint, n)` for every `checkpoint` op, `n` counting the checkpoints of that scenario
/// from 0. `checkpoint` carries the fixture's args and data for that op.
///
/// The engine is created like JS `create({seed, ornaments})`: it starts auto-decorated (default 64 ornaments).
/// Any scenario `opts` key other than `seed` / `ornaments` panics, as does an op the Rust engine cannot apply
/// (`unimplemented op <name>`). For `static` checkpoints the harness does what the dumper does before reading the
/// grid: `set({yaw})` when `yaw` is given, then a compose at the current yaw (`ensure(state.yaw)`, which equals
/// the dumper's `frame(0)`: frame 0 has yaw offset 0 even while `spin` is on).
///
/// `paint` replays `beginStrand; for each point: set({yaw}); frame(0); extendStrand; endStrand` exactly, `frame(0)`
/// included (it composes at the new yaw and, like in JS, reuses the frame buffers). `undoStrand` / `clearStrands`
/// map directly.
///
/// `skip` lists checkpoint kinds this test does not check (e.g. `"frame"` for a test of the static grid); a
/// skipped checkpoint is still consumed (its op side effects are not replayed) and the callback is not called.
/// Returns how many checkpoints were skipped so the test can assert the number, keeping every skip visible.
pub fn replay(name: &str, skip: &[&str], mut on_checkpoint: impl FnMut(&mut Core, &Checkpoint, usize)) -> usize {
    let sc = scenario(name);
    let fix = load(name);
    let opts = sc["opts"].as_object().expect("scenario opts object");
    for key in opts.keys() {
        assert!(
            key == "seed" || key == "ornaments",
            "{name}: unrecognised scenario opt `{key}`"
        );
    }
    let seed = opts.get("seed").and_then(Value::as_u64).map_or(2026, |s| s as u32);
    // JS: `opts.ornaments == null ? 64 : opts.ornaments`
    let ornaments = opts.get("ornaments").and_then(Value::as_u64).map_or(64, |n| n as u32);
    let mut core = Core::with_ornaments(seed, ornaments);
    let mut next_cp = 0;
    let mut skipped = 0;
    for step in sc["steps"].as_array().expect("steps") {
        let (op, arg) = step
            .as_object()
            .and_then(|o| o.iter().next())
            .expect("an op object has exactly one key");
        match op.as_str() {
            "set" => {
                let patch: StatePatch =
                    serde_json::from_value(arg.clone()).unwrap_or_else(|e| panic!("{name}: bad set patch {arg}: {e}"));
                core.set(patch);
            }
            "clearOrnaments" => core.clear_ornaments(),
            "autoDecorate" => core.auto_decorate(arg.as_u64().expect("autoDecorate count") as u32),
            "addOrnament" => {
                let spec: OrnamentSpec = serde_json::from_value(arg[0].clone())
                    .unwrap_or_else(|e| panic!("{name}: bad ornament spec {}: {e}", arg[0]));
                core.add_ornament(&spec, arg[1].as_f64().expect("col"), arg[2].as_f64().expect("row"));
            }
            "clearStrands" => core.clear_strands(),
            "undoStrand" => core.undo_strand(),
            "paint" => {
                let kind = match arg["kind"].as_str() {
                    Some("lights") => StrandKind::Lights,
                    _ => StrandKind::Tinsel,
                };
                // absent / null colour and width: the JS defaults
                let color = arg["color"].as_str().unwrap_or("");
                let width = arg["width"].as_u64().map(|w| w as u8);
                let id = core.begin_strand(kind, color, width);
                for pt in arg["path"].as_array().expect("paint path") {
                    let yaw = pt[2].as_f64().expect("yaw");
                    core.set(StatePatch {
                        yaw: Some(yaw),
                        ..Default::default()
                    });
                    core.frame(0, None);
                    core.extend_strand(id, pt[0].as_f64().expect("col"), pt[1].as_f64().expect("row"));
                }
                core.end_strand(id);
            }
            "checkpoint" => {
                let cp = &fix.checkpoints[next_cp];
                assert_eq!(
                    cp.what, arg["what"],
                    "{name}: checkpoint #{next_cp} is not what the scenario says"
                );
                if cp.what == "static" {
                    if let Some(yaw) = arg["yaw"].as_f64() {
                        core.set(StatePatch {
                            yaw: Some(yaw),
                            ..Default::default()
                        });
                    }
                    let yaw = core.state.yaw;
                    core.ensure(yaw);
                }
                if skip.contains(&cp.what.as_str()) {
                    skipped += 1;
                } else {
                    on_checkpoint(&mut core, cp, next_cp);
                }
                next_cp += 1;
            }
            other => panic!("{name}: unimplemented op {other}"),
        }
    }
    assert_eq!(
        next_cp,
        fix.checkpoints.len(),
        "{name}: not every checkpoint was visited"
    );
    skipped
}

/// Compare the Core's static grid with a `static` checkpoint's `{ch, fg, bg, layer}`.
fn check_static(name: &str, label: &str, core: &Core, cp: &Checkpoint, budget: Budget) {
    let CoreGrid { ch, fg, bg, .. } = core.static_grid();
    let (want_ch, want_fg, want_bg, want_layer) = (cp.u16s("ch"), cp.u32s("fg"), cp.i32s("bg"), cp.u8s("layer"));
    // layer 7 is the star topper: those cells must match in glyph even under a lenient budget
    let decor: Vec<bool> = (0..N).map(|i| core.layer[i] == 7 || want_layer[i] == 7).collect();
    assert_grid(
        name,
        label,
        GridRef::new(ch, fg, bg).with_decor(&decor),
        GridRef::new(&want_ch, &want_fg, &want_bg),
        budget,
    );
}

#[test]
fn static_bare_matches_js() {
    let mut seen = 0;
    let skipped = replay("bare", &[], |core, cp, n| {
        assert_eq!(cp.what, "static");
        check_static("bare", &format!("static{n}"), core, cp, Budget::EXACT);
        seen += 1;
    });
    assert_eq!(skipped, 0);
    assert_eq!(seen, 3, "bare has three static checkpoints (yaw 0, 1.1, 3)");
}

#[test]
fn static_strings_matches_js() {
    // `strings_bare` = the `strings` steps on a tree whose 64 ornaments were cleared first
    let mut seen = 0;
    let skipped = replay("strings_bare", &[], |core, cp, n| {
        assert_eq!(cp.what, "static");
        check_static("strings_bare", &format!("static{n}"), core, cp, Budget::EXACT);
        seen += 1;
    });
    assert_eq!(skipped, 0);
    assert_eq!(seen, 18, "strings has 5 widths x 3 colours + 3 toggle checkpoints");
}

// ---------------------------------------------------------------------------------------- ornaments

/// Check one checkpoint of kind static / pick / snap / preview against the fixture.
fn check_ornament_cp(name: &str, core: &mut Core, cp: &Checkpoint, n: usize) {
    let label = format!("{}{n}", cp.what);
    match cp.what.as_str() {
        "static" => check_static(name, &label, core, cp, Budget::EXACT),
        "pick" => {
            let (col, row) = (cp.args["col"].as_f64().unwrap(), cp.args["row"].as_f64().unwrap());
            let got = core.pick(col, row).map(|o| o.id as u64);
            assert_eq!(got, cp.data["id"].as_u64(), "{name}/{label}: pick({col}, {row})");
        }
        "snap" => {
            let spec: OrnamentSpec = serde_json::from_value(cp.args["spec"].clone()).unwrap();
            let (col, row) = (cp.args["col"].as_f64().unwrap(), cp.args["row"].as_f64().unwrap());
            let got = core.snap_preview(&spec, col, row);
            match (&got, cp.data.as_array()) {
                (None, None) => {
                    assert!(cp.data.is_null(), "{name}/{label}: unexpected snap data {}", cp.data);
                }
                (Some(sprites), Some(want)) => {
                    assert_eq!(sprites.len(), want.len(), "{name}/{label}: sprite count");
                    for (s, w) in sprites.iter().zip(want) {
                        let (shape, fields): (&str, Vec<(&str, f64)>) = match *s {
                            Sprite::Ring { x, y, rx, ry, .. } => {
                                ("ring", vec![("x", x), ("y", y), ("rx", rx), ("ry", ry)])
                            }
                            Sprite::Rect { x, y, w, h, .. } => ("rect", vec![("x", x), ("y", y), ("w", w), ("h", h)]),
                            Sprite::Dot { x, y, r, .. } => ("dot", vec![("x", x), ("y", y), ("r", r)]),
                            Sprite::Glyph { .. } => panic!("{name}/{label}: a glyph sprite in a snap preview"),
                        };
                        assert_eq!(w["shape"], shape, "{name}/{label}: shape");
                        for (key, got) in fields {
                            let want = w[key]
                                .as_f64()
                                .unwrap_or_else(|| panic!("{name}/{label}: no {key} in {w}"));
                            assert!(
                                (got - want).abs() <= 1e-9,
                                "{name}/{label}: {shape}.{key} = {got}, want {want}"
                            );
                        }
                    }
                }
                _ => panic!("{name}/{label}: snap is {got:?}, want {}", cp.data),
            }
        }
        "preview" => {
            let spec: OrnamentSpec = serde_json::from_value(cp.args["spec"].clone()).unwrap();
            let got = engine::ornaments::preview_ornament(&spec);
            let want = cp.data.as_array().expect("preview data array");
            assert_eq!(
                got.len(),
                want.len(),
                "{name}/{label}: preview cell count for {}",
                cp.args["spec"]
            );
            for (k, (g, w)) in got.iter().zip(want).enumerate() {
                assert_eq!(
                    (g.dx as i64, g.dy as i64, g.ch.to_string(), g.color as i64, g.bg as i64),
                    (
                        w["dx"].as_i64().unwrap(),
                        w["dy"].as_i64().unwrap(),
                        w["ch"].as_str().unwrap().to_string(),
                        w["color"].as_i64().unwrap(),
                        w["bg"].as_i64().unwrap()
                    ),
                    "{name}/{label}: preview cell {k} for {}",
                    cp.args["spec"]
                );
            }
        }
        other => panic!("{name}: unexpected checkpoint kind {other}"),
    }
}

/// Replay `name`, checking every checkpoint kind except those in `skip`, and return how many of each were checked.
fn run_ornament_scenario(name: &str, skip: &[&str]) -> (std::collections::BTreeMap<String, usize>, usize) {
    let mut seen = std::collections::BTreeMap::new();
    let skipped = replay(name, skip, |core, cp, n| {
        check_ornament_cp(name, core, cp, n);
        *seen.entry(cp.what.clone()).or_insert(0) += 1;
    });
    (seen, skipped)
}

#[test]
fn static_decorated_matches_js() {
    let (seen, skipped) = run_ornament_scenario("decorated_yaws", &["pick", "snap", "preview"]);
    assert_eq!(seen["static"], 10, "8 yaws + a return to 0 + the initial one");
    assert_eq!(
        skipped,
        12 + 30 + 37,
        "pick / snap / preview are checked by their own tests"
    );
}

#[test]
fn pick_matches_js() {
    let (seen, skipped) = run_ornament_scenario("decorated_yaws", &["static", "snap", "preview"]);
    assert_eq!(seen["pick"], 12);
    assert_eq!(skipped, 10 + 30 + 37);
}

#[test]
fn snap_preview_matches_js() {
    let (seen, skipped) = run_ornament_scenario("decorated_yaws", &["static", "pick", "preview"]);
    assert_eq!(seen["snap"], 30);
    assert_eq!(skipped, 10 + 12 + 37);
}

#[test]
fn preview_matches_js() {
    let (seen, skipped) = run_ornament_scenario("decorated_yaws", &["static", "pick", "snap"]);
    assert_eq!(seen["preview"], 37);
    assert_eq!(skipped, 10 + 12 + 30);
}

/// Everything in `decorated_yaws` in order (pick after the static compose, snap after the picks, ...).
#[test]
fn decorated_yaws_all_checkpoints_in_order() {
    let (seen, skipped) = run_ornament_scenario("decorated_yaws", &[]);
    assert_eq!(skipped, 0);
    assert_eq!(seen.values().sum::<usize>(), 10 + 12 + 30 + 37);
}

#[test]
fn static_strings_decorated_matches_js() {
    // the original `strings` scenario: 64 auto-decorated ornaments under the strings
    let (seen, skipped) = run_ornament_scenario("strings", &[]);
    assert_eq!((seen["static"], skipped), (18, 0));
}

#[test]
fn custom_orn_matches_js() {
    // statics + picks; the frame checkpoint is checked by `frames_match_js`
    let (seen, skipped) = run_ornament_scenario("custom_orn", &["frame"]);
    assert_eq!((seen["static"], seen["pick"], skipped), (4, 9, 1));
}

#[test]
fn seed7_matches_js() {
    // seed 7 with 20 ornaments: also proves the shared-RNG pine stream at a non-default seed
    let (seen, skipped) = run_ornament_scenario("seed7", &["frame"]);
    assert_eq!((seen["static"], skipped), (2, 2));
}

// ---------------------------------------------------------------------------------------- strands

/// Compare `Core::brush_profile` with a `brush` checkpoint (`brushProfile(kind, color, width)`).
fn check_brush(core: &Core, cp: &Checkpoint, n: usize) {
    let label = format!("brush{n}");
    let kind = match cp.args["kind"].as_str() {
        Some("lights") => StrandKind::Lights,
        Some("tinsel") => StrandKind::Tinsel,
        other => panic!("{label}: kind {other:?}"),
    };
    let color = cp.args["color"].as_str().unwrap_or("");
    let width = cp.args["width"].as_u64().map_or(0, |w| w as u8);
    let got = core.brush_profile(kind, color, width);
    let want = &cp.data;
    let what = format!("{label} ({})", cp.args);
    assert_eq!(
        want["kind"],
        if kind == StrandKind::Lights { "lights" } else { "tinsel" }
    );
    let want_cells = want["cells"].as_array().expect("cells");
    assert_eq!(got.cells.len(), want_cells.len(), "{what}: cell count");
    for (k, (g, w)) in got.cells.iter().zip(want_cells).enumerate() {
        assert_eq!(
            (g.dx as i64, g.dy as i64, g.ch.to_string(), g.color as i64, g.bold),
            (
                w["dx"].as_i64().unwrap(),
                w["dy"].as_i64().unwrap(),
                w["ch"].as_str().unwrap().to_string(),
                w["color"].as_i64().unwrap(),
                w["bold"].as_bool().unwrap()
            ),
            "{what}: cell {k}"
        );
    }
    assert_eq!(
        (got.rows as i64, got.cols as i64, got.top as i64),
        (
            want["rows"].as_i64().unwrap(),
            want["cols"].as_i64().unwrap(),
            want["top"].as_i64().unwrap()
        ),
        "{what}: rows / cols / top"
    );
    match kind {
        StrandKind::Lights => {
            let glow: Vec<u64> = want["glow"]
                .as_array()
                .expect("glow")
                .iter()
                .map(|v| v.as_u64().unwrap())
                .collect();
            let g = got.glow.expect("lights brush has a glow");
            assert_eq!(g.map(u64::from).to_vec(), glow, "{what}: glow");
        }
        StrandKind::Tinsel => {
            assert!(
                got.glow.is_none() && want.get("glow").is_none(),
                "{what}: tinsel has no glow"
            );
            assert_eq!(got.width as u64, want["width"].as_u64().unwrap(), "{what}: width");
        }
    }
}

#[test]
fn strands_static_matches_js() {
    // static grids only: the frame checkpoints are checked by `frames_match_js`, the brush ones have their own test
    let mut seen = 0;
    let skipped = replay("strands", &["frame", "brush"], |core, cp, n| {
        assert_eq!(cp.what, "static");
        check_static("strands", &format!("static{n}"), core, cp, Budget::EXACT);
        seen += 1;
    });
    assert_eq!(seen, 4, "strands has four static checkpoints");
    assert_eq!(skipped, 10 + 60, "10 frame checkpoints + 60 brush checkpoints");
}

#[test]
fn brush_profile_matches_js() {
    let mut seen = 0;
    let skipped = replay("strands", &["static", "frame"], |core, cp, n| {
        assert_eq!(cp.what, "brush");
        check_brush(core, cp, n);
        seen += 1;
    });
    assert_eq!(seen, 60, "2 lights + 58 tinsel brush checkpoints");
    assert_eq!(skipped, 4 + 10);
}

#[test]
fn strand_with_one_point_is_dropped() {
    let mut core = Core::with_ornaments(2026, 0);
    core.ensure(0.0);
    // the foliage under the middle of the tree
    let (col, row) = (80.0, 50.0);
    let id = core.begin_strand(StrandKind::Tinsel, "silver", None);
    assert!(core.extend_strand(id, col, row));
    assert!(
        !core.extend_strand(id, col, row),
        "the same cell is under the 1.2 minimum distance"
    );
    assert_eq!(core.strands.len(), 1);
    core.end_strand(id);
    assert!(core.strands.is_empty(), "a one-point strand is dropped by endStrand");
    // two points survive, undo and clear remove them
    let id = core.begin_strand(StrandKind::Lights, "", Some(9));
    assert_eq!(id, 2, "ids come from the shared counter");
    assert!(core.extend_strand(id, col, row));
    assert!(core.extend_strand(id, col, row + 6.0));
    core.end_strand(id);
    assert_eq!(core.strands.len(), 1);
    assert_eq!((core.strands[0].width, core.strands[0].color.as_str()), (5, "gold"));
    core.undo_strand();
    assert!(core.strands.is_empty());
    let a = core.begin_strand(StrandKind::Tinsel, "red", Some(2));
    core.end_strand(a);
    core.begin_strand(StrandKind::Tinsel, "red", Some(2));
    core.clear_strands();
    assert!(core.strands.is_empty());
}

// ---------------------------------------------------------------------------------------- frame

use engine::frame::{BrushAt, Frame, Ui};

/// The `ui` argument of a `frame` checkpoint (`{selected?, hover?, brush?, noEvents?, loop?, loopFrom?}`).
fn ui_from_args(ui: &Value) -> Option<Ui> {
    if ui.is_null() {
        return None;
    }
    let brush = ui.get("brush").filter(|b| !b.is_null()).map(|b| BrushAt {
        col: b["col"].as_f64().expect("brush.col"),
        row: b["row"].as_f64().expect("brush.row"),
        kind: match b["kind"].as_str() {
            Some("lights") => StrandKind::Lights,
            Some("tinsel") => StrandKind::Tinsel,
            other => panic!("brush kind {other:?}"),
        },
        color: b["color"].as_str().unwrap_or("").to_string(),
        // absent width: 0, which `brush_profile` reads as the state's tinsel width
        width: b["width"].as_u64().map_or(0, |w| w as u8),
    });
    Some(Ui {
        selected: ui["selected"].as_u64().unwrap_or(0) as u32,
        hover: ui["hover"].as_u64().unwrap_or(0) as u32,
        brush,
        no_events: ui["noEvents"].as_bool().unwrap_or(false),
        loop_len: ui["loop"].as_f64(),
        loop_from: ui["loopFrom"].as_f64(),
    })
}

/// Compare one frame sprite with the fixture's object: same key set, exact numbers.
fn sprite_matches(got: &Sprite, want: &Value) -> Result<(), String> {
    let obj = want.as_object().ok_or("sprite is not an object")?;
    let num = |k: &str| -> Result<f64, String> {
        obj.get(k)
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("no number `{k}` in {want}"))
    };
    let dash = |k: &str| -> Result<Vec<f64>, String> {
        obj.get(k)
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|v| v.as_f64().unwrap()).collect())
            .ok_or_else(|| format!("no array `{k}` in {want}"))
    };
    let mut fields: Vec<(&str, f64)> = Vec::new();
    let mut dashes: Option<Vec<f64>> = None;
    let keys: usize;
    match got {
        Sprite::Glyph {
            x,
            y,
            ch,
            color,
            bg,
            alpha,
            size,
        } => {
            if obj.get("ch").and_then(Value::as_str) != Some(&ch.to_string()) {
                return Err(format!("ch {ch:?} vs {want}"));
            }
            assert!(bg.is_none(), "frame glyph sprites carry no bg");
            fields.extend([
                ("x", *x),
                ("y", *y),
                ("color", *color as f64),
                ("size", *size),
                ("alpha", *alpha),
            ]);
            keys = 6;
        }
        Sprite::Ring {
            x,
            y,
            rx,
            ry,
            alpha,
            color,
            width,
            dash: d,
        } => {
            if obj.get("shape").and_then(Value::as_str) != Some("ring") {
                return Err(format!("shape ring vs {want}"));
            }
            fields.extend([("x", *x), ("y", *y), ("rx", *rx), ("ry", *ry)]);
            fields.extend([
                ("alpha", alpha.ok_or("ring without alpha")?),
                ("color", color.ok_or("ring without colour")? as f64),
                ("width", width.ok_or("ring without width")?),
            ]);
            dashes = Some(d.clone());
            keys = 9;
        }
        Sprite::Rect {
            x,
            y,
            w,
            h,
            alpha,
            color,
            width,
            dash: d,
        } => {
            if obj.get("shape").and_then(Value::as_str) != Some("rect") {
                return Err(format!("shape rect vs {want}"));
            }
            fields.extend([("x", *x), ("y", *y), ("w", *w), ("h", *h)]);
            fields.extend([
                ("alpha", alpha.ok_or("rect without alpha")?),
                ("color", color.ok_or("rect without colour")? as f64),
                ("width", width.ok_or("rect without width")?),
            ]);
            dashes = Some(d.clone());
            keys = 9;
        }
        Sprite::Dot { .. } => return Err("a dot sprite in a frame".into()),
    }
    if obj.len() != keys {
        return Err(format!("{} keys in {want}, expected {keys}", obj.len()));
    }
    for (k, v) in fields {
        if num(k)? != v {
            return Err(format!("{k} = {v:?}, want {:?} in {want}", num(k)?));
        }
    }
    if let Some(d) = dashes
        && dash("dash")? != d
    {
        return Err(format!("dash {d:?} in {want}"));
    }
    Ok(())
}

/// A frame checkpoint: grids, `touched` (list, in order), `glows`, `sprites`, `index`, `t` and `yaw`, all exact.
/// (`version` is the engine's compose counter: informational.)
fn check_frame(name: &str, core: &mut Core, cp: &Checkpoint, n: usize) {
    assert_eq!(cp.what, "frame");
    let label = format!("frame{n}@{}", cp.args["index"]);
    let fi = cp.args["index"].as_i64().expect("frame index");
    let ui = ui_from_args(&cp.args["ui"]);
    let fr = core.frame(fi, ui.as_ref()).clone();
    let (want_ch, want_fg, want_bg) = (cp.u16s("ch"), cp.u32s("fg"), cp.i32s("bg"));
    // the Rust engine's own static layer for this view marks the decoration cells (the star topper is layer 7)
    let decor: Vec<bool> = core.layer.iter().map(|&l| l == 7).collect();
    assert_grid(
        name,
        &label,
        GridRef::new(&fr.ch, &fr.fg, &fr.bg).with_decor(&decor),
        GridRef::new(&want_ch, &want_fg, &want_bg),
        Budget::EXACT,
    );
    let want_touched = cp.i32s("touched");
    assert_eq!(fr.touched, want_touched, "{name}/{label}: touched list (order matters)");
    let want_glows = cp.data["glows"].as_array().expect("glows");
    assert_eq!(fr.glows.len(), want_glows.len(), "{name}/{label}: glow count");
    for (k, (g, w)) in fr.glows.iter().zip(want_glows).enumerate() {
        let w: Vec<f64> = w.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let got = [g.x, g.y, g.r, g.rgb[0] as f64, g.rgb[1] as f64, g.rgb[2] as f64, g.a];
        assert_eq!(got.to_vec(), w, "{name}/{label}: glow {k}");
    }
    let want_sprites = cp.data["sprites"].as_array().expect("sprites");
    assert_eq!(fr.sprites.len(), want_sprites.len(), "{name}/{label}: sprite count");
    for (k, (s, w)) in fr.sprites.iter().zip(want_sprites).enumerate() {
        if let Err(e) = sprite_matches(s, w) {
            panic!("{name}/{label}: sprite {k}: {e}");
        }
    }
    assert_eq!(fr.index, cp.data["index"].as_i64().unwrap(), "{name}/{label}: index");
    assert_eq!(fr.t, cp.data["t"].as_f64().unwrap(), "{name}/{label}: t");
    assert_eq!(fr.yaw, cp.data["yaw"].as_f64().unwrap(), "{name}/{label}: yaw");
}

/// Replay `name` and check every `frame` and `static` checkpoint (sky events are drawn now, whatever the setting).
/// Returns (frames checked, statics checked, other checkpoints skipped by kind).
fn run_frame_scenario(name: &str, skip: &[&str]) -> (usize, usize, usize) {
    let (mut frames, mut statics) = (0, 0);
    let skipped = replay(name, skip, |core, cp, n| match cp.what.as_str() {
        "static" => {
            check_static(name, &format!("static{n}"), core, cp, Budget::EXACT);
            statics += 1;
        }
        "frame" => {
            check_frame(name, core, cp, n);
            frames += 1;
        }
        other => panic!("{name}: unexpected checkpoint kind {other}"),
    });
    (frames, statics, skipped)
}

#[test]
fn frames_match_js() {
    // sky events off everywhere here; the checkpoint kinds that other tests own are skipped by kind
    assert_eq!(run_frame_scenario("default", &[]), (4, 1, 0));
    assert_eq!(run_frame_scenario("lightsnow", &[]), (45, 0, 0));
    assert_eq!(run_frame_scenario("strands", &["brush"]), (10, 4, 60));
    assert_eq!(run_frame_scenario("custom_orn", &["pick"]), (1, 4, 9));
    assert_eq!(run_frame_scenario("seed7", &[]), (2, 2, 0));
}

/// Check every frame of `name`. Returns the count.
fn run_all_frames(name: &str, skip: &[&str]) -> usize {
    let mut frames = 0;
    replay(name, skip, |core, cp, n| {
        check_frame(name, core, cp, n);
        frames += 1;
    });
    frames
}

/// Selection / hover rings, the brush cursor in every shape (tinsel, lights, clipped at an edge, with a selection)
/// and a spinning tree. These scenarios run with the sky events on; the frames here (the ui ones at 21 and 33,
/// `spin` at 0 / 9 / 120 / 249) have no event in flight.
#[test]
fn ui_overlays_and_spin_match_js() {
    assert_eq!(run_all_frames("ui", &["static"]), 9);
    let mut statics = 0;
    let skipped = replay("ui", &["frame"], |core, cp, n| {
        check_static("ui", &format!("static{n}"), core, cp, Budget::EXACT);
        statics += 1;
    });
    assert_eq!((statics, skipped), (1, 9));
    assert_eq!(run_all_frames("spin", &[]), 4);
}

fn frames_equal(a: &Frame, b: &Frame) -> bool {
    // `version` is the compose counter, not part of the picture
    a.ch == b.ch
        && a.fg == b.fg
        && a.bg == b.bg
        && a.touched == b.touched
        && a.glows == b.glows
        && a.sprites == b.sprites
        && a.index == b.index
        && a.t == b.t
        && a.yaw == b.yaw
}

#[test]
fn ui_never_leaks() {
    let mut core = Core::new(2026);
    core.set(StatePatch {
        sky_events: Some(false),
        ..Default::default()
    });
    let (a, b) = (core.ornaments[3].id, core.ornaments[10].id);
    let before = core.frame(33, None).clone();
    let ui = Ui {
        selected: a,
        hover: b,
        brush: Some(BrushAt {
            col: 80.6,
            row: 50.2,
            kind: StrandKind::Tinsel,
            color: "red".into(),
            width: 5,
        }),
        ..Default::default()
    };
    let with_ui = core.frame(33, Some(&ui)).clone();
    assert!(!frames_equal(&before, &with_ui), "the ui overlay must draw something");
    assert!(!with_ui.sprites.is_empty() && with_ui.sprites.len() > before.sprites.len());
    let after = core.frame(33, None);
    assert!(
        frames_equal(&before, after),
        "frame(33) after a ui frame differs from before"
    );
}

#[test]
fn loop_closes() {
    for spin in [false, true] {
        let mut core = Core::new(2026);
        core.set(StatePatch {
            sky_events: Some(false),
            spin: Some(spin),
            ..Default::default()
        });
        for i in [0i64, 1, 17, 119, 239] {
            let a = core.frame(i, None).clone();
            let b = core.frame(i + 240, None);
            assert!(frames_equal(&a, b), "spin {spin}: frame({i}) != frame({})", i + 240);
            let c = core.frame(i - 240, None);
            assert!(frames_equal(&a, c), "spin {spin}: frame({i}) != frame({})", i - 240);
        }
    }
}

#[test]
fn yaw_at_wraps_like_js() {
    let mut core = Core::new(2026);
    core.set(StatePatch {
        yaw: Some(0.5),
        ..Default::default()
    });
    assert_eq!(core.yaw_at(-7), 0.5, "spin off: the yaw is the state's");
    core.set(StatePatch {
        spin: Some(true),
        ..Default::default()
    });
    assert_eq!(core.yaw_at(0), 0.5);
    assert_eq!(core.yaw_at(-1), core.yaw_at(239));
    assert_eq!(core.yaw_at(240 + 17), core.yaw_at(17));
    assert_eq!(core.yaw_at(120), 0.5 + std::f64::consts::TAU * 120.0 / 240.0);
}

// ---------------------------------------------------------------------------------------- sky events

use engine::sky::{SkyEventInfo, SkyKind};

/// The checkpoints of `name` that the JS draws with manual `skyTriggers` (not ported): every checkpoint from the
/// `set` that gives `skyTriggers` entries up to (not including) the `set` that resets it to `[]`.
/// Returns the checkpoint numbers.
fn trigger_window(name: &str) -> std::ops::Range<usize> {
    let sc = scenario(name);
    let (mut cps, mut first, mut last) = (0usize, None, None);
    for step in sc["steps"].as_array().expect("steps") {
        if let Some(set) = step.get("set") {
            match set.get("skyTriggers").and_then(Value::as_array) {
                Some(t) if t.is_empty() => last = last.or(Some(cps)),
                Some(_) => first = first.or(Some(cps)),
                None => {}
            }
        }
        if step.get("checkpoint").is_some() {
            cps += 1;
        }
    }
    match (first, last) {
        (Some(f), Some(l)) => f..l,
        (None, None) => 0..0,
        other => panic!("{name}: unbalanced skyTriggers {other:?}"),
    }
}

/// Every frame of `sky` and `bigclock` (all three rates, aurora / shower / meteor frames, `noEvents`, a loop clip,
/// frames at 3.6e10) at `Budget::EXACT`: grid, touched order, glows, sprites. The frames drawn with manual triggers
/// in JS (`sky` checkpoints 21..=29, between the `skyTriggers` set and its reset) are skipped, counted.
#[test]
fn sky_frames_match_js() {
    let (mut checked, mut skipped_triggers, mut with_events) = (0, 0, 0);
    let window = trigger_window("sky");
    assert_eq!(window, 21..30, "the skyTriggers window of the sky scenario");
    let skipped = replay("sky", &["schedule"], |core, cp, n| {
        if window.contains(&n) {
            skipped_triggers += 1;
            return;
        }
        check_frame("sky", core, cp, n);
        checked += 1;
        // the fixture is not an event-free picture: drawing with `noEvents` gives a different grid
        let fi = cp.args["index"].as_i64().unwrap();
        let quiet = Ui {
            no_events: true,
            ..Default::default()
        };
        if core.frame(fi, Some(&quiet)).ch != cp.u16s("ch") {
            with_events += 1;
        }
    });
    assert_eq!((checked, skipped_triggers, skipped), (20, 9, 3));
    assert_eq!(with_events, 18, "frames of the sky scenario that show an event");
    assert_eq!(trigger_window("bigclock"), 0..0);
    let (mut checked, mut statics) = (0, 0);
    let skipped = replay("bigclock", &["schedule"], |core, cp, n| match cp.what.as_str() {
        "frame" => {
            check_frame("bigclock", core, cp, n);
            checked += 1;
        }
        _ => {
            check_static("bigclock", &format!("static{n}"), core, cp, Budget::EXACT);
            statics += 1;
        }
    });
    assert_eq!((checked, statics, skipped), (9, 0, 2));
}

fn schedule_from_json(data: &Value) -> Vec<SkyEventInfo> {
    data.as_array()
        .expect("schedule array")
        .iter()
        .map(|e| SkyEventInfo {
            kind: match e["type"].as_str() {
                Some("meteor") => SkyKind::Meteor,
                Some("shower") => SkyKind::Shower,
                Some("aurora") => SkyKind::Aurora,
                other => panic!("schedule type {other:?}"),
            },
            start: e["start"].as_i64().expect("start"),
            dur: e.get("dur").map(|d| d.as_i64().expect("dur")),
            meteors: e.get("meteors").map(|m| m.as_u64().expect("meteors") as usize),
        })
        .collect()
}

/// `skySchedule(f0, f1)` checkpoints of `sky` (three rates) and `bigclock` (f0 ~ 3.6e10): the same events, starts,
/// durations and meteor counts, in the same order.
#[test]
fn sky_schedule_matches_js() {
    let mut n = 0;
    for name in ["sky", "bigclock"] {
        replay(name, &["frame"], |core, cp, k| {
            assert_eq!(cp.what, "schedule");
            let (f0, f1) = (cp.args["f0"].as_i64().unwrap(), cp.args["f1"].as_i64().unwrap());
            let want = schedule_from_json(&cp.data);
            let got = core.sky_schedule(f0, f1);
            assert!(!want.is_empty(), "{name}#{k}: an empty schedule proves nothing");
            assert_eq!(got.len(), want.len(), "{name}#{k}: event count");
            for (j, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!(g, w, "{name}#{k}: event {j}");
            }
            n += 1;
        });
    }
    assert_eq!(n, 5);
}

/// Frames at absolute index ~3e9 neither panic nor change the sky-free picture (the loop is a pure mod 240).
#[test]
fn huge_frame_index_is_fine() {
    let mut core = Core::new(2026);
    core.set(StatePatch {
        sky_events: Some(false),
        ..Default::default()
    });
    let base = core.frame(0, None).clone();
    for fi in [3_000_000_000i64, 3_000_000_000 + 240, 36_000_000_000, -3_000_000_000] {
        let f = core.frame(fi, None);
        assert_eq!(
            (&f.ch, &f.fg, &f.bg),
            (&base.ch, &base.fg, &base.bg),
            "frame({fi}) base layer"
        );
    }
    // sky on: the events are all hashed from a wrapped i32; nothing panics or overflows
    core.set(StatePatch {
        sky_events: Some(true),
        sky_rate: Some(engine::state::SkyRate::Often),
        ..Default::default()
    });
    for fi in [
        3_000_000_000i64,
        3_000_000_000 + 240,
        36_000_000_000,
        1_000_000_000_000,
        -3_000_000_000,
    ] {
        core.frame(fi, None);
        core.sky_schedule(fi, fi + 5000);
    }
    // extreme indices: frames must not overflow-panic (debug builds check arithmetic), also under extreme UI
    // loop values; `sky_schedule` narrows to windows that fit its f64 slot maths
    let ui = |len: Option<f64>, from: Option<f64>| Ui {
        loop_len: len,
        loop_from: from,
        ..Default::default()
    };
    for fi in [i64::MAX / 2, i64::MIN / 2, i64::MAX, i64::MIN] {
        core.frame(fi, None);
        for (len, from) in [
            (Some(240.0), None),
            (Some(1e300), Some(-1e300)),
            (Some(f64::MAX), Some(f64::MAX)),
            (Some(1e18), Some(9.2e18)),
            (Some(-5.0), Some(f64::MIN)),
        ] {
            core.frame(fi, Some(&ui(len, from)));
        }
    }
    for fi in [i64::MAX / 2, i64::MIN / 2] {
        core.sky_schedule(fi, fi.saturating_add(5000));
    }
}

/// `set` validates like JS: bad colours are ignored, `tinselWidth` is rounded and clamped, unknown names ignored.
#[test]
fn set_validates_like_js() {
    fn patch(v: serde_json::Value) -> StatePatch {
        serde_json::from_value(v).expect("patch")
    }
    let mut core = Core::new(2026);
    for (input, want) in [("banana", "#4fc3ff"), ("#12345", "#4fc3ff"), ("#A0F", "#aa00ff")] {
        core.set(patch(serde_json::json!({ "tinselColor": input })));
        assert_eq!(core.state.tinsel_color, want, "tinselColor {input}");
    }
    core.set(patch(serde_json::json!({ "tinselColor": "  #FFaa00 " })));
    assert_eq!(core.state.tinsel_color, "#ffaa00");
    for (input, want) in [
        (serde_json::json!(0), 1),
        (serde_json::json!(9), 5),
        (serde_json::json!(42), 5),
        (serde_json::json!(-1), 1),
        (serde_json::json!(2.6), 3),
        (serde_json::json!(2.5), 3),
        (serde_json::json!(0.4), 1),
        (serde_json::json!(4), 4),
    ] {
        core.set(patch(serde_json::json!({ "tinselWidth": input })));
        assert_eq!(core.state.tinsel_width, want, "tinselWidth {input}");
    }
    // prehungColor: classic, a preset name or a hex (normalised); anything else ignored
    for (input, want) in [
        ("gold", "gold"),
        ("constructor", "gold"),
        ("banana", "gold"),
        ("#F00", "#ff0000"),
        ("#12", "#ff0000"),
        ("silver", "silver"),
        ("classic", "classic"),
        ("toString", "classic"),
    ] {
        core.set(patch(serde_json::json!({ "prehungColor": input })));
        assert_eq!(core.state.prehung_color, want, "prehungColor {input}");
    }
    core.set(patch(serde_json::json!({ "skyRate": "often" })));
    assert_eq!(core.state.sky_rate, engine::state::SkyRate::Often);
    // an unknown rate is ignored on its own: the rest of the patch still applies
    for bad in [
        serde_json::json!("weekly"),
        serde_json::json!(7),
        serde_json::json!(null),
    ] {
        let yaw = core.state.yaw;
        core.ensure(yaw);
        core.set(patch(serde_json::json!({ "skyRate": bad, "snow": 0.25 })));
        assert_eq!(core.state.sky_rate, engine::state::SkyRate::Often, "skyRate {bad}");
        assert_eq!(core.state.snow, 0.25, "snow beside a bad skyRate {bad}");
        assert!(!core.dirty, "a bad skyRate (and snow) must not dirty the compose");
        core.set(patch(serde_json::json!({ "snow": 0.6 })));
    }
    // skyLoop: round, at least 0; skyLoopFrom: round, at least -1e12
    core.set(patch(serde_json::json!({ "skyLoop": 239.6, "skyLoopFrom": -5e12 })));
    assert_eq!(
        (core.state.sky_loop, core.state.sky_loop_from),
        (240, -1_000_000_000_000)
    );
    core.set(patch(serde_json::json!({ "skyLoop": -4, "skyLoopFrom": 12.4 })));
    assert_eq!((core.state.sky_loop, core.state.sky_loop_from), (0, 12));
    // a changed prehung colour / tinsel width recomposes; an invalid one does not
    let yaw = core.state.yaw;
    core.ensure(yaw);
    core.set(patch(
        serde_json::json!({ "prehungColor": "banana", "tinselColor": "nope" }),
    ));
    assert!(!core.dirty, "ignored values must not dirty the compose");
    core.set(patch(serde_json::json!({ "prehungColor": "red" })));
    assert!(core.dirty);
}

/// `ui.loop` / `ui.loopFrom` (and `state.skyLoop`): the clip wraps (`frame(f)` = `frame(f + L)`), fades the events
/// near its seam, and the state's `skyLoop` does the same as the ui's. (The one loop frame in the golden `sky` scenario
/// has no event in flight, so this is the only check of the clip beyond that.)
#[test]
fn loop_clip_wraps_and_fades_at_the_seam() {
    let mut core = Core::new(2026);
    let (a0, len) = (24200.0, 720.0); // 720 = 3 loops, so f and f + 720 are the same loop frame
    let ui = Ui {
        loop_len: Some(len),
        loop_from: Some(a0),
        ..Default::default()
    };
    // an aurora is up around 24219 (see the `sky` fixture)
    let mid = core.frame(24219, Some(&ui)).clone();
    let wrapped = core.frame(24219 + 720, Some(&ui)).clone();
    assert!(mid.ch == wrapped.ch && mid.fg == wrapped.fg && mid.bg == wrapped.bg);
    let free = core.frame(24219, None).clone();
    assert!(
        mid.ch != free.ch || mid.fg != free.fg,
        "the clip's fade near its start changes the aurora"
    );
    // the state's skyLoop / skyLoopFrom give the same picture as the ui's
    core.set(StatePatch {
        sky_loop: Some(len),
        sky_loop_from: Some(a0),
        ..Default::default()
    });
    let from_state = core.frame(24219, None).clone();
    assert!(from_state.ch == mid.ch && from_state.fg == mid.fg && from_state.bg == mid.bg);
    // the very start of the loop is faded out: the aurora is gone
    let quiet = Ui {
        no_events: true,
        ..Default::default()
    };
    let start = core.frame(24200, None).clone();
    let none = core.frame(24200, Some(&quiet)).clone();
    assert!(start.ch == none.ch && start.fg == none.fg && start.bg == none.bg);
}
