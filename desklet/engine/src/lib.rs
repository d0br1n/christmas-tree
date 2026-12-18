//! Rust port of the deterministic glyph Christmas tree engine (`xl/tree_xl.js`).
//!
//! The crate is GUI-free: pure computation plus serde types. JS semantics (`|0`, `>>>`, `Math.round`,
//! `Math.max` NaN propagation, `Math.hypot`, ...) live in [`jsmath`] so the rest of the port can call them
//! instead of re-deriving them.

mod arm_pow;
mod arm_pow_data;
pub mod background;
pub mod cloud;
pub mod color;
pub mod consts;
mod fdlibm_trig;
pub mod jsmath;
