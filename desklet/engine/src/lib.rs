//! Rust port of the deterministic glyph Christmas tree engine (`xl/tree_xl.js`).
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
pub mod sky;
pub mod state;
pub mod strands;
pub mod strings;

use ambient::{Flake, SkyStar};
use background::{Background, ShadowMap, build_background};
use cloud::{Cloud, Tier, build_cloud};
use compose::{RenderScratch, StarCell, build_star_template};
use std::collections::HashMap;
use std::sync::OnceLock;

use consts::N;
use jsmath::Rng;
use ornaments::{OrnOcclusion, Ornament, Sprite};
use state::State;
use strands::Strand;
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
    /// `groundTint`: the sparse set of snow / hill glyph cells the aurora tints (built on first use).
    pub(crate) ground_tint: OnceLock<Vec<u32>>,
    pub(crate) occlusion: OrnOcclusion,
    pub(crate) scratch: RenderScratch,
    /// The animated frame handed out by `frame()` and its reusable working buffers (the JS `ach`/`afg`/`abg`, ...).
    pub(crate) frame_out: frame::Frame,
    pub(crate) frame_scratch: frame::FrameScratch,
}

impl Core {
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
