//! Draws the engine's character grid into pixels for the desklet widget.
//!
//! * [`atlas`]: the soft glyph atlas (browser-like, area-downscaled glyph coverage masks).

pub mod atlas;

pub use atlas::{Atlas, FontUsed, Mask};
