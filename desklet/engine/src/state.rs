//! Engine state (`tree_xl.js:154-159`) and its patch type (`set`, `:1668-1686`).
//!
//! `State` and `StatePatch` serialize with the JS key names (camelCase) and string enum values, so a scenario's
//! `{"set": {...}}` deserializes straight into a `StatePatch`. Keys the Rust engine does not know (the JS
//! `skyTriggers`, which is not ported) are ignored.

use serde::{Deserialize, Serialize};

use crate::Core;
use crate::cloud::build_cloud;
use crate::color::norm_hex;
use crate::jsmath::{clamp, js_max, js_round};
use crate::strings::{build_strings, tinsel_preset};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LightMode {
    Mixed,
    Chase,
    Twinkle,
    Pulse,
    Warm,
    Steady,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LightColors {
    Multi,
    Warm,
    Ice,
    Gold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkyRate {
    Rare,
    Sometimes,
    Often,
}

/// The engine's settings (the JS `state` object, minus `skyTriggers`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub yaw: f64,
    pub spin: bool,
    pub snow: f64,
    pub lights: bool,
    pub light_mode: LightMode,
    pub light_colors: LightColors,
    pub brightness: f64,
    pub messy: f64,
    pub tinsel: bool,
    pub icicles: bool,
    pub strung: bool,
    pub tinsel_width: u8,
    pub tinsel_color: String,
    pub prehung_color: String,
    pub sky_events: bool,
    pub sky_rate: SkyRate,
    pub sky_loop: i64,
    pub sky_loop_from: i64,
}

impl Default for State {
    fn default() -> Self {
        State {
            yaw: 0.0,
            spin: false,
            snow: 0.6,
            lights: true,
            light_mode: LightMode::Mixed,
            light_colors: LightColors::Multi,
            brightness: 1.0,
            messy: 0.3,
            tinsel: true,
            icicles: true,
            strung: true,
            tinsel_width: 1,
            tinsel_color: "#4fc3ff".to_string(),
            prehung_color: "classic".to_string(),
            sky_events: true,
            sky_rate: SkyRate::Rare,
            sky_loop: 0,
            sky_loop_from: 0,
        }
    }
}

/// `skyRate` of a patch: a known name, or `None` for anything else (an unknown name, a non-string), so that one bad
/// value does not drop the other keys of the patch.
fn lenient_sky_rate<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<SkyRate>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Rate(SkyRate),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Option::<Raw>::deserialize(d)? {
        Some(Raw::Rate(r)) => Some(r),
        _ => None,
    })
}

/// A partial update: every `Some` field is applied by `Core::set`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StatePatch {
    pub yaw: Option<f64>,
    pub spin: Option<bool>,
    pub snow: Option<f64>,
    pub lights: Option<bool>,
    pub light_mode: Option<LightMode>,
    pub light_colors: Option<LightColors>,
    pub brightness: Option<f64>,
    pub messy: Option<f64>,
    pub tinsel: Option<bool>,
    pub icicles: Option<bool>,
    pub strung: Option<bool>,
    /// Any JSON number: `set` rounds and clamps it to 1..=5 (`0`, `NaN`-like and negative values give 1).
    pub tinsel_width: Option<f64>,
    pub tinsel_color: Option<String>,
    pub prehung_color: Option<String>,
    pub sky_events: Option<bool>,
    /// An unknown rate name deserializes to `None` (JS: `if (!SKY_RATES[v]) continue`), the rest of the patch stands.
    #[serde(deserialize_with = "lenient_sky_rate")]
    pub sky_rate: Option<SkyRate>,
    /// Rounded by `set`, at least 0.
    pub sky_loop: Option<f64>,
    /// Rounded by `set`, at least -1e12.
    pub sky_loop_from: Option<f64>,
}

/// Assign `new` to `*slot` when it differs; true if it changed (`if (state[k] === v) continue; state[k] = v`).
fn assign<T: PartialEq>(slot: &mut T, new: Option<T>) -> bool {
    match new {
        Some(v) if *slot != v => {
            *slot = v;
            true
        }
        _ => false,
    }
}

/// `Math.round(+v) || 0`, then `Math.max(floor, ..)`: the `skyLoop` / `skyLoopFrom` rule (the lower bounds are
/// exactly representable, so the result is an exact integer in `i64`).
fn sky_loop_value(v: f64, floor: f64) -> i64 {
    js_max(floor, js_round(v)) as i64
}

impl Core {
    /// `set(patch)` with the JS validation: `tinselWidth` is rounded and clamped to 1..=5 (`|| 1`), a bad
    /// `tinselColor` / `prehungColor` (not a preset name or a `#rgb` / `#rrggbb` hex) is ignored and a valid hex is
    /// normalised, `skyLoop` / `skyLoopFrom` are rounded and bounded below. (Unknown enum names never get here:
    /// they fail to deserialize.) Changed fields are stored; `yaw`, `tinsel`, `icicles`, `strung`, `tinselWidth` and
    /// `prehungColor` mark the composed grids dirty, and a changed `messy` rebuilds the cloud (not the background)
    /// and re-anchors the ornaments.
    pub fn set(&mut self, p: StatePatch) {
        let tinsel_width = p.tinsel_width.map(|v| {
            let r = js_round(v);
            clamp(if r == 0.0 || r.is_nan() { 1.0 } else { r }, 1.0, 5.0) as u8
        });
        let tinsel_color = p.tinsel_color.as_deref().and_then(norm_hex);
        // 'classic', a preset, or a hex (normalised). Not `TINSEL_COLS[v]` on a plain object: names like
        // `constructor` are not presets.
        let prehung_color = p.prehung_color.as_deref().and_then(|v| {
            if v == "classic" || tinsel_preset(v).is_some() {
                Some(v.to_string())
            } else {
                norm_hex(v)
            }
        });
        let sky_loop = p.sky_loop.map(|v| sky_loop_value(v, 0.0));
        let sky_loop_from = p.sky_loop_from.map(|v| sky_loop_value(v, -1e12));
        let s = &mut self.state;
        let mut dirty = false;
        let mut rebuild = false;
        // The `state[k] === patch[k]` test is NaN-sensitive in JS (NaN !== NaN, so it re-assigns): `!=` on f64 matches.
        dirty |= assign(&mut s.yaw, p.yaw);
        assign(&mut s.spin, p.spin);
        assign(&mut s.snow, p.snow);
        assign(&mut s.lights, p.lights);
        assign(&mut s.light_mode, p.light_mode);
        assign(&mut s.light_colors, p.light_colors);
        assign(&mut s.brightness, p.brightness);
        rebuild |= assign(&mut s.messy, p.messy);
        dirty |= assign(&mut s.tinsel, p.tinsel);
        dirty |= assign(&mut s.icicles, p.icicles);
        dirty |= assign(&mut s.strung, p.strung);
        dirty |= assign(&mut s.tinsel_width, tinsel_width);
        assign(&mut s.tinsel_color, tinsel_color);
        dirty |= assign(&mut s.prehung_color, prehung_color);
        assign(&mut s.sky_events, p.sky_events);
        assign(&mut s.sky_rate, p.sky_rate);
        assign(&mut s.sky_loop, sky_loop);
        assign(&mut s.sky_loop_from, sky_loop_from);
        if dirty {
            self.dirty = true;
        }
        if rebuild {
            let (tiers, cloud) = build_cloud(self.seed, self.state.messy);
            // buildCloud() ends with buildStrings(), which reads the new messy and tiers
            (self.strings, self.icicle_defs) = build_strings(self.seed, self.state.messy, &tiers);
            self.tiers = tiers;
            self.cloud = cloud;
            self.cloud_trimmed = false;
            self.reanchor();
            self.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_deserializes_js_keys_and_ignores_unknown_ones() {
        let p: StatePatch = serde_json::from_str(
            r##"{"messy": 0.8, "tinselWidth": 3, "lightMode": "chase", "skyRate": "often", "skyLoop": 240,
                "prehungColor": "#000000", "skyTriggers": [{"type": "aurora", "start": 5000, "seed": 3}]}"##,
        )
        .unwrap();
        assert_eq!(p.messy, Some(0.8));
        assert_eq!(p.tinsel_width, Some(3.0));
        assert_eq!(p.light_mode, Some(LightMode::Chase));
        assert_eq!(p.sky_rate, Some(SkyRate::Often));
        assert_eq!(p.sky_loop, Some(240.0));
        assert_eq!(p.prehung_color.as_deref(), Some("#000000"));
        assert_eq!(p.yaw, None);
    }

    #[test]
    fn set_marks_dirty_only_for_compose_inputs_and_rebuilds_the_cloud_on_messy() {
        let mut core = Core::new(2026);
        core.ensure(0.0);
        assert!(!core.dirty);
        // not a compose input; an unchanged value is a no-op as well
        core.set(StatePatch {
            snow: Some(1.0),
            spin: Some(true),
            yaw: Some(0.0),
            ..Default::default()
        });
        assert!(!core.dirty);
        core.set(StatePatch {
            yaw: Some(0.5),
            ..Default::default()
        });
        assert!(core.dirty);
        core.ensure(0.5);
        assert!(!core.dirty);
        let ns = core.cloud.ns;
        core.set(StatePatch {
            messy: Some(0.9),
            ..Default::default()
        });
        assert!(core.dirty);
        assert_ne!(core.cloud.ns, ns, "messy 0.9 rebuilds a different cloud");
        assert_eq!(core.state.messy, 0.9);
    }
}
