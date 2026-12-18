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
pub mod jsmath;
pub mod state;
pub mod strings;

use ambient::{Flake, SkyStar};
use background::{Background, ShadowMap, build_background};
use cloud::{Cloud, Tier, build_cloud};
use compose::{OrnOcclusion, RenderScratch, StarCell, build_star_template};
use consts::N;
use jsmath::Rng;
use state::State;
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
    pub(crate) occlusion: OrnOcclusion,
    pub(crate) scratch: RenderScratch,
}

impl Core {
    /// `create({seed})` without decorations: the sky stars and snow flakes draw from the shared `rng(seed)`
    /// stream first, then the background (hill pines) continues it. Ornaments arrive with Task 7, so the
    /// Core starts without them (strings and icicles are built here, as `buildCloud` does).
    pub fn new(seed: u32) -> Core {
        let mut rng = Rng::new(seed as f64);
        let sky_stars = ambient::gen_sky_stars(&mut rng);
        let snow = ambient::gen_snow(&mut rng);
        let state = State::default();
        let (tiers, cloud) = build_cloud(seed, state.messy);
        let (bg, sm) = build_background(&cloud, &mut rng);
        let (strings, icicle_defs) = build_strings(seed, state.messy, &tiers);
        Core {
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
            occlusion: OrnOcclusion,
            scratch: RenderScratch::default(),
        }
    }
}
