//! Rust port of the deterministic glyph Christmas tree engine (`xl/tree_xl.js`).
//!
//! [`Engine`] is the public API: build one with [`Engine::new`], change settings with [`Engine::set`], edit
//! ornaments and painted strands, and read the animated picture with [`Engine::frame`]. [`Engine::save`] /
//! [`Engine::load_json`] persist everything the user changed.
//!
//! The crate is GUI-free: pure computation plus serde types. JS semantics (`|0`, `>>>`, `Math.round`,
//! `Math.max` NaN propagation, `Math.hypot`, ...) live in [`jsmath`] so the rest of the port can call them
//! instead of re-deriving them.

pub mod ambient;
mod arm_pow;
mod arm_pow_data;
pub mod background;
pub mod cloud;
pub mod color;
pub mod compose;
pub mod consts;
mod fdlibm_trig;
pub mod frame;
pub mod jsmath;
pub mod ornaments;
pub mod save;
pub mod sky;
pub mod state;
pub mod strands;
pub mod strings;

pub use frame::{BrushAt, Frame, Glow, Ui};
pub use ornaments::{OrnType, Ornament, OrnamentPatch, OrnamentSpec, PreviewCell, Sprite};
pub use save::{LoadError, SaveFile};
pub use state::{LightColors, LightMode, SkyRate, State, StatePatch};
pub use strands::{BrushCell, BrushProfile, Strand, StrandKind};

use ambient::{Flake, SkyStar};
use background::{Background, ShadowMap, build_background};
use cloud::{Cloud, Tier, build_cloud};
use compose::{RenderScratch, StarCell, build_star_template};
use std::collections::HashMap;
use std::sync::OnceLock;

use consts::N;
use jsmath::Rng;
use ornaments::OrnOcclusion;
use strings::{Bulb, Glint, IcicleDef, StringDef, TinselCell, build_strings};

/// Borrowed view of a composed grid, row-major, `cols` cells per row. `bg` is -1 for "none", otherwise 0xRRGGBB;
/// `fg` is 0xRRGGBB with bit 24 = bold.
#[derive(Clone, Copy, Debug)]
pub struct GridRef<'a> {
    pub cols: usize,
    pub ch: &'a [u16],
    pub fg: &'a [u32],
    pub bg: &'a [i32],
}

/// The engine core: everything `create()` builds and the per-view composed grids. Fields use the JS names
/// (snake-cased). Exposed (hidden) so the golden tests can drive it; the public `Engine` of Task 11 wraps it.
#[doc(hidden)]
pub struct Core {
    pub seed: u32,
    pub state: State,
    pub tiers: Vec<Tier>,
    pub cloud: Cloud,
    pub bg: Background,
    /// Key-light shadow map (`smap`); `render_tree` re-splats it for the view being composed.
    pub sm: ShadowMap,
    pub sky_stars: Vec<SkyStar>,
    pub snow: Vec<Flake>,
    pub star_tpl: Vec<StarCell>,
    /// Pre-strung tinsel / light strings and icicle defs (`strings`, `icicleDefs`); rebuilt with the cloud.
    pub strings: Vec<StringDef>,
    pub icicle_defs: Vec<IcicleDef>,
    /// Cells drawn by the last compose that the frame animates (`bulbs`, `tinselCells`, `glintCells`).
    pub bulbs: Vec<Bulb>,
    pub tinsel_cells: Vec<TinselCell>,
    pub glint_cells: Vec<Glint>,
    /// The placed ornaments (`ornaments`) and the id the next one gets (`nextId`, starts at 1).
    pub ornaments: Vec<Ornament>,
    pub next_id: u32,
    /// Per compose: the outline of every drawn ornament by id (`ornBox`) and its visibility (`ornVis`).
    pub orn_box: HashMap<i32, Sprite>,
    pub orn_vis: HashMap<u32, f64>,
    /// The painted strands (`userStrands`) and the id the next one gets (`strandSeq`, starts at 1).
    pub strands: Vec<Strand>,
    pub strand_seq: u32,
    /// `curKind`: the decoration kind `dput` writes (1 = strings; ornaments use others).
    pub cur_kind: u8,
    // static grid (`sch`, `sfg`, `sbg`, `layer`) and per-view buffers
    pub sch: Vec<u16>,
    pub sfg: Vec<u32>,
    pub sbg: Vec<i32>,
    pub layer: Vec<u8>,
    pub zb: Vec<f32>,
    pub sidx: Vec<i32>,
    pub lit: Vec<f32>,
    pub dz: Vec<f32>,
    pub dkind: Vec<u8>,
    pub owner: Vec<i32>,
    pub composed_yaw: f64,
    pub version: u32,
    pub dirty: bool,
    /// The cloud was dropped by [`Core::trim_memory`] (`cloud_ns` samples); the next user rebuilds it.
    pub(crate) cloud_trimmed: bool,
    pub(crate) cloud_ns: usize,
    /// `groundTint`: the sparse set of snow / hill glyph cells the aurora tints (built on first use).
    pub(crate) ground_tint: OnceLock<Vec<u32>>,
    pub(crate) occlusion: OrnOcclusion,
    pub(crate) scratch: RenderScratch,
    /// The animated frame handed out by `frame()` and its reusable working buffers (the JS `ach`/`afg`/`abg`, ...).
    pub(crate) frame_out: frame::Frame,
    pub(crate) frame_scratch: frame::FrameScratch,
}

impl Core {
    /// See [`Engine::trim_memory`].
    pub fn trim_memory(&mut self) {
        if !self.cloud_trimmed {
            self.cloud_ns = self.cloud.ns;
            self.cloud = Cloud::default();
            self.cloud_trimmed = true;
            // the tree's shadow map is rebuilt by every compose and read only there (1.6 MB)
            self.sm.data = Vec::new();
        }
    }

    /// Rebuild the cloud dropped by [`Core::trim_memory`] (`buildCloud` is a pure function of the seed and `messy`).
    pub(crate) fn ensure_cloud(&mut self) {
        if self.cloud_trimmed {
            self.cloud = build_cloud(self.seed, self.state.messy).1;
            self.cloud_trimmed = false;
        }
    }

    /// `create({seed})`: auto-decorated with the default 64 ornaments.
    pub fn new(seed: u32) -> Core {
        Core::with_ornaments(seed, 64)
    }

    /// `create({seed, ornaments})`: the sky stars and snow flakes draw from the shared `rng(seed)` stream first,
    /// then the background (hill pines) continues it. Strings and icicles are built here, as `buildCloud` does,
    /// and `autoDecorate(ornaments)` runs last from its own stream.
    pub fn with_ornaments(seed: u32, ornaments: u32) -> Core {
        let mut rng = Rng::new(seed as f64);
        let sky_stars = ambient::gen_sky_stars(&mut rng);
        let snow = ambient::gen_snow(&mut rng);
        let state = State::default();
        let (tiers, cloud) = build_cloud(seed, state.messy);
        let (bg, sm) = build_background(&cloud, &mut rng);
        let (strings, icicle_defs) = build_strings(seed, state.messy, &tiers);
        let mut core = Core {
            seed,
            state,
            tiers,
            cloud,
            bg,
            sm,
            sky_stars,
            snow,
            star_tpl: build_star_template(),
            strings,
            icicle_defs,
            bulbs: Vec::new(),
            tinsel_cells: Vec::new(),
            glint_cells: Vec::new(),
            ornaments: Vec::new(),
            next_id: 1,
            orn_box: HashMap::new(),
            orn_vis: HashMap::new(),
            strands: Vec::new(),
            strand_seq: 1,
            cur_kind: 1,
            sch: vec![0; N],
            sfg: vec![0; N],
            sbg: vec![0; N],
            layer: vec![0; N],
            zb: vec![0.0; N],
            sidx: vec![0; N],
            lit: vec![0.0; N],
            dz: vec![0.0; N],
            dkind: vec![0; N],
            owner: vec![0; N],
            composed_yaw: f64::NAN,
            version: 0,
            dirty: true,
            cloud_trimmed: false,
            cloud_ns: 0,
            ground_tint: OnceLock::new(),
            occlusion: OrnOcclusion::default(),
            scratch: RenderScratch::default(),
            frame_out: frame::Frame::default(),
            frame_scratch: frame::FrameScratch::default(),
        };
        core.auto_decorate_n(ornaments as usize);
        core
    }
}

// ================================================================================================ public API

/// Ornament types the editor offers (`ORNAMENT_TYPES`): `bauble` first, then the glyph templates.
pub const ORNAMENT_TYPES: &[OrnType] = &OrnType::ALL;

/// Ornament colour names (`Object.keys(ORN_COLORS)`), in palette order.
pub const ORN_COLOR_NAMES: &[&str] = &[
    "red", "gold", "blue", "silver", "purple", "teal", "copper", "pink", "white", "brown", "green", "ice",
];

/// `create({seed, ornaments})`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineOptions {
    pub seed: u32,
    /// How many ornaments to auto-decorate the tree with (0 = an undecorated tree).
    pub ornaments: usize,
}

impl Default for EngineOptions {
    fn default() -> Self {
        EngineOptions {
            seed: 2026,
            ornaments: 64,
        }
    }
}

/// `stats()`: sizes of what the last compose drew. `version` counts composes (it changes whenever the static grid
/// does, so a renderer can cache on it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stats {
    pub samples: usize,
    pub bulbs: usize,
    pub tinsel: usize,
    pub glints: usize,
    pub ornaments: usize,
    pub version: u32,
}

/// One row of [`Engine::coverage`]: an ornament, how many cells it owns in the composed view, and its visibility.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coverage {
    pub id: u32,
    pub kind: OrnType,
    pub cells: usize,
    pub vis: f64,
}

/// The tree engine. Every output is a pure function of the seed, the settings, the placed ornaments / strands
/// and the absolute frame number.
pub struct Engine {
    core: Core,
}

impl Engine {
    pub fn new(opts: EngineOptions) -> Engine {
        let n = u32::try_from(opts.ornaments).unwrap_or(u32::MAX);
        Engine {
            core: Core::with_ornaments(opts.seed, n),
        }
    }

    // ---- settings

    pub fn state(&self) -> &State {
        &self.core.state
    }

    /// `set(patch)`: validated like the JS (bad colours are ignored, `tinselWidth` is clamped, ...).
    pub fn set(&mut self, patch: StatePatch) {
        self.core.set(patch);
    }

    // ---- output

    /// `frame(fi, ui)`: the animated picture of absolute frame `fi` (any `i64`); `ui` adds the editor overlays to
    /// the returned frame only. The frame borrows buffers the next call reuses.
    pub fn frame(&mut self, fi: i64, ui: Option<&Ui>) -> &Frame {
        self.core.frame(fi, ui)
    }

    /// `frame(fi, ui)` together with the static grid it was animated from, for a renderer that needs both: `frame`
    /// borrows the engine mutably, so the static grid cannot be asked for afterwards. The frame is composed first
    /// (with `spin` the view is composed at `yaw_at(fi)`), so the returned static grid is the one `frame.touched`
    /// is relative to.
    pub fn frame_with_static(&mut self, fi: i64, ui: Option<&Ui>) -> (&Frame, GridRef<'_>) {
        self.core.frame(fi, ui);
        (&self.core.frame_out, self.core.static_grid())
    }

    /// The composed static grid (`T.static`) of the current view, composing first when settings changed.
    pub fn static_grid(&mut self) -> GridRef<'_> {
        self.ensure_view();
        self.core.static_grid()
    }

    /// `yawAt(fi)`.
    pub fn yaw_at(&self, fi: i64) -> f64 {
        self.core.yaw_at(fi)
    }

    /// `stats()` (of the last compose).
    pub fn stats(&self) -> Stats {
        let c = &self.core;
        Stats {
            samples: if c.cloud_trimmed { c.cloud_ns } else { c.cloud.ns },
            bulbs: c.bulbs.len(),
            tinsel: c.tinsel_cells.len(),
            glints: c.glint_cells.len(),
            ornaments: c.ornaments.len(),
            version: c.version,
        }
    }

    /// Drop the tree's point cloud and shadow map (about 12 MB) until the view next has to be composed (a new yaw, spin, a setting)
    /// or an ornament or strand is placed: then it is rebuilt from the seed, identically, which takes a while (about
    /// a tenth of a second). For a widget whose view stays put: animating frames do not need the cloud. The current
    /// view is composed first, so the next frames do not rebuild it.
    pub fn trim_memory(&mut self) {
        self.ensure_view();
        self.core.trim_memory();
    }

    /// `coverage(yaw)`: compose for `yaw` (default the state's) and report every ornament's owned cells and
    /// visibility (`ownerCells`, `ornVis`). Used by the pop-in sweep test.
    pub fn coverage(&mut self, yaw: Option<f64>) -> Vec<Coverage> {
        self.core.ensure(yaw.unwrap_or(self.core.state.yaw));
        let mut cells: HashMap<i32, usize> = HashMap::new();
        for &o in &self.core.owner {
            if o > 0 {
                *cells.entry(o).or_default() += 1;
            }
        }
        self.core
            .ornaments
            .iter()
            .map(|it| Coverage {
                id: it.id,
                kind: it.kind,
                cells: cells.get(&(it.id as i32)).copied().unwrap_or(0),
                vis: self.core.orn_vis.get(&it.id).copied().unwrap_or(0.0),
            })
            .collect()
    }

    /// `skySchedule(f0, f1)`: the automatic sky events that start in `[f0, f1)`.
    pub fn sky_schedule(&self, f0: i64, f1: i64) -> Vec<sky::SkyEventInfo> {
        self.core.sky_schedule(f0, f1)
    }

    /// Compose the current view if nothing has been composed yet or a setting changed since (what the editor
    /// queries need; `frame` does it itself).
    fn ensure_view(&mut self) {
        if self.core.composed_yaw.is_nan() {
            self.core.ensure(self.core.state.yaw);
        } else if self.core.dirty {
            self.core.ensure(self.core.composed_yaw);
        }
    }

    // ---- ornaments

    pub fn ornaments(&self) -> &[Ornament] {
        &self.core.ornaments
    }

    /// `addOrnament(spec, col, row)`: the id of the new ornament, or `None` when there is no foliage to hang it on.
    pub fn add_ornament(&mut self, spec: &OrnamentSpec, col: f64, row: f64) -> Option<u32> {
        self.core.add_ornament(spec, col, row).map(|o| o.id)
    }

    /// `setOrnament(it, patch)`; false when no ornament has this id.
    pub fn set_ornament(&mut self, id: u32, patch: OrnamentPatch) -> bool {
        self.core.set_ornament(id, patch)
    }

    pub fn remove_ornament(&mut self, id: u32) {
        self.core.remove_ornament(id);
    }

    /// `restoreOrnament(it)`: undo of a removal; the ornament keeps its id.
    pub fn restore_ornament(&mut self, it: Ornament) {
        self.core.restore_ornament(it);
    }

    pub fn clear_ornaments(&mut self) {
        self.core.clear_ornaments();
    }

    /// `autoDecorate(count)`: replace the ornaments with `count` placed all around the tree (0 = 64).
    pub fn auto_decorate(&mut self, count: usize) {
        self.core.auto_decorate(u32::try_from(count).unwrap_or(u32::MAX));
    }

    /// `pick(col, row)`: the ornament drawn at that cell of the last composed view (call after `frame`).
    pub fn pick(&self, col: f64, row: f64) -> Option<u32> {
        self.core.pick(col, row).map(|o| o.id)
    }

    /// `isTree(col, row)`: the cell of the last composed view shows foliage (or the star topper).
    pub fn is_tree(&self, col: f64, row: f64) -> bool {
        self.core.is_tree(col, row)
    }

    /// `snapPreview(spec, col, row)`: outline of where `add_ornament` would hang the ornament.
    pub fn snap_preview(&mut self, spec: &OrnamentSpec, col: f64, row: f64) -> Option<Vec<Sprite>> {
        self.core.snap_preview(spec, col, row)
    }

    /// `previewOrnament(spec)`: the sprite for the palette / drag ghost.
    pub fn preview_ornament(&self, spec: &OrnamentSpec) -> Vec<PreviewCell> {
        ornaments::preview_ornament(spec)
    }

    // ---- painted strands

    pub fn strands(&self) -> &[Strand] {
        &self.core.strands
    }

    /// `beginStrand(kind, color, width)`: the new strand's id. `width` `None` / 0 means the state's tinsel width.
    pub fn begin_strand(&mut self, kind: StrandKind, color: &str, width: Option<u8>) -> u32 {
        self.core.begin_strand(kind, color, width)
    }

    /// `extendStrand(st, col, row)`: false when there is no foliage near, the point is too close to the last one
    /// or the id is unknown.
    pub fn extend_strand(&mut self, id: u32, col: f64, row: f64) -> bool {
        self.core.extend_strand(id, col, row)
    }

    /// `endStrand(st)`: a strand with fewer than two points is dropped.
    pub fn end_strand(&mut self, id: u32) {
        self.core.end_strand(id);
    }

    pub fn undo_strand(&mut self) {
        self.core.undo_strand();
    }

    pub fn clear_strands(&mut self) {
        self.core.clear_strands();
    }

    /// `brushProfile(kind, color, width)`: the brush cursor (`width` 0 = the state's tinsel width).
    pub fn brush_profile(&self, kind: StrandKind, color: &str, width: u8) -> BrushProfile {
        self.core.brush_profile(kind, color, width)
    }

    /// `tinselRGB(color)`: a tinsel preset / `custom` / hex as 0..1 channels.
    pub fn tinsel_rgb(&self, color: &str) -> [f64; 3] {
        strings::tinsel_rgb(color, &self.core.state)
    }

    // ---- save file

    /// Everything the user changed, ready for `serde_json`. A strand still being painted with fewer than two
    /// points is left out (`end_strand` would drop it anyway).
    pub fn save(&self) -> SaveFile {
        SaveFile {
            version: save::SAVE_VERSION,
            state: self.core.state.clone(),
            ornaments: self.core.ornaments.clone(),
            strands: self.core.strands.iter().filter(|s| s.pts.len() >= 2).cloned().collect(),
            next_id: self.core.next_id,
            strand_seq: self.core.strand_seq,
        }
    }
}
