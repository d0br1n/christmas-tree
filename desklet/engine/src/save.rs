//! The save file: everything the user changed (settings, placed ornaments, painted strands) and the counters that
//! keep ids unique.
//!
//! Writing is plain serde ([`SaveFile`]). Reading is lenient: [`Engine::load_json`] / [`Engine::load_value`] parse
//! into `serde_json::Value` and validate item by item, so one damaged ornament, strand or setting never costs the
//! rest of the file. Whatever is dropped or fixed is reported in the returned warnings (human-readable strings).
//! A save never triggers `autoDecorate`: an empty ornament list is an undecorated tree.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::cloud::NT;
use crate::jsmath::{clamp, js_round};
use crate::ornaments::{OrnType, Ornament};
use crate::state::{State, StatePatch};
use crate::strands::{Strand, StrandKind};
use crate::strings::tinsel_spec;
use crate::{Engine, EngineOptions};

/// The current save format.
pub const SAVE_VERSION: u32 = 1;

/// The persisted engine data. Every field has a default, so a partial file (or `{}`) deserializes; use
/// [`Engine::load_json`] to read a file that may be damaged.
///
/// The app adds its own keys next to these (window position; `spin` already lives in `state.spin`); unknown keys
/// are ignored.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveFile {
    pub version: u32,
    pub state: State,
    pub ornaments: Vec<Ornament>,
    pub strands: Vec<Strand>,
    /// The id the next ornament gets.
    pub next_id: u32,
    /// The id the next strand gets.
    pub strand_seq: u32,
}

impl Default for SaveFile {
    fn default() -> Self {
        SaveFile {
            version: SAVE_VERSION,
            state: State::default(),
            ornaments: Vec::new(),
            strands: Vec::new(),
            next_id: 1,
            strand_seq: 1,
        }
    }
}

/// The `State` keys a save may carry (the camelCase serde names).
const STATE_KEYS: [&str; 18] = [
    "yaw",
    "spin",
    "snow",
    "lights",
    "lightMode",
    "lightColors",
    "brightness",
    "messy",
    "tinsel",
    "icicles",
    "strung",
    "tinselWidth",
    "tinselColor",
    "prehungColor",
    "skyEvents",
    "skyRate",
    "skyLoop",
    "skyLoopFrom",
];

/// Sanity bounds for saved geometry: a damaged file must not be able to make the renderer loop or allocate
/// without limit. Real trees live within a few dozen units.
const MAX_COORD: f64 = 1000.0;
const MAX_RADIUS: f64 = 1000.0;
const MAX_STRAND_POINTS: usize = 20_000;
const BAUBLE_R: (f64, f64) = (0.5, 8.0);

/// Why a save could not be read at all. Anything else wrong with a save is repaired item by item and reported as
/// a warning instead (see [`Engine::load_json`]).
#[derive(Debug)]
pub enum LoadError {
    /// The text is not valid JSON.
    Json(serde_json::Error),
    /// Valid JSON, but the root is not an object (`[1, 2]`, `null`, `5`, `"x"`): not a save file.
    NotAnObject,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Json(e) => write!(f, "save file is not valid JSON: {e}"),
            LoadError::NotAnObject => write!(f, "save file is not a JSON object"),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LoadError::Json(e) => Some(e),
            LoadError::NotAnObject => None,
        }
    }
}

impl From<serde_json::Error> for LoadError {
    fn from(e: serde_json::Error) -> Self {
        LoadError::Json(e)
    }
}

impl Engine {
    /// Rebuild an engine from a typed save. The values still go through the validation of
    /// [`Engine::load_value`] (a hand-built `SaveFile` can hold anything).
    pub fn load(save: SaveFile) -> (Engine, Vec<String>) {
        // a `SaveFile` always serializes to an object, so the error arm is unreachable
        let v = serde_json::to_value(&save).unwrap_or(Value::Null);
        Engine::load_value(v).unwrap_or_else(|e| {
            (
                Engine::new(EngineOptions {
                    ornaments: 0,
                    ..EngineOptions::default()
                }),
                vec![e.to_string()],
            )
        })
    }

    /// Rebuild an engine from save-file text.
    ///
    /// - `Err(LoadError)`: the file is **unreadable**, i.e. not JSON at all ([`LoadError::Json`]) or JSON whose
    ///   root is not an object ([`LoadError::NotAnObject`]: `[1, 2]`, `null`, `5`, `"x"`). The app should rename
    ///   such a file (`tree.json.bad`) and start the default tree.
    /// - `Ok((engine, warnings))`: the root is an object, so the file is **readable**. Everything valid is kept
    ///   and every damaged piece (a bad setting, ornament, strand or point, a newer version, a section of the
    ///   wrong type, ...) is repaired or dropped with one warning each. `{}` is a valid empty save (an
    ///   undecorated default tree, no warnings).
    pub fn load_json(text: &str) -> Result<(Engine, Vec<String>), LoadError> {
        Engine::load_value(serde_json::from_str(text)?)
    }

    /// Rebuild an engine from parsed JSON, keeping everything that is valid; `Err(LoadError::NotAnObject)` for a
    /// non-object root, as for [`Engine::load_json`]. Settings are applied through the
    /// same validation as [`Engine::set`] (missing ones keep their defaults); ornaments and strands are checked
    /// one by one. The engine is built at the default settings first (the background comes from the default cloud,
    /// as in the original) and the saved `messy` goes through `set` before the ornaments are installed, so the cloud
    /// and strings rebuild exactly as when the user moves the slider and the saved ornaments keep their positions.
    pub fn load_value(save: Value) -> Result<(Engine, Vec<String>), LoadError> {
        let mut w = Vec::new();
        let Some(root) = save.as_object() else {
            return Err(LoadError::NotAnObject);
        };
        let mut e = Engine::new(EngineOptions {
            ornaments: 0,
            ..EngineOptions::default()
        });
        match root.get("version") {
            None => {}
            Some(v) if v.as_u64() == Some(SAVE_VERSION as u64) => {}
            Some(v) if v.as_u64().is_some_and(|n| n > SAVE_VERSION as u64) => w.push(format!(
                "save file version {v} is newer than {SAVE_VERSION}; loading what is understood"
            )),
            Some(v) => w.push(format!(
                "save file version {v} is not understood; loading it as version {SAVE_VERSION}"
            )),
        }
        let messy = load_state(&mut e, root.get("state"), &mut w);
        // messy first: it rebuilds the cloud / strings (and would re-seat any ornament already placed). The saved
        // ornaments then go in verbatim, with the `local` they were saved with: a hand-placed one sits on its cloud
        // sample, which `reanchor` would move by float noise.
        if let Some(v) = messy {
            e.core.set(StatePatch {
                messy: Some(v),
                ..Default::default()
            });
        }
        let max_id = load_ornaments(&mut e, root.get("ornaments"), &mut w);
        let max_strand = load_strands(&mut e, root.get("strands"), &mut w);
        e.core.next_id = counter(root, &["next_id", "nextId"], max_id);
        e.core.strand_seq = counter(root, &["strand_seq", "strandSeq"], max_strand);
        e.core.dirty = true;
        Ok((e, w))
    }
}

/// `max(saved counter, max id + 1)`, never below 1.
fn counter(root: &Map<String, Value>, keys: &[&str], max_id: u32) -> u32 {
    let saved = keys
        .iter()
        .find_map(|k| root.get(*k))
        .and_then(Value::as_u64)
        .map_or(1, |n| n.min(u32::MAX as u64) as u32);
    saved.max(max_id.saturating_add(1)).max(1)
}

/// `snake_case` -> `camelCase`, so a hand-edited or older file may spell `tinsel_width`.
fn camel(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut up = false;
    for c in key.chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// JSON equality where all numbers compare as doubles (`240` == `240.0`).
fn same_json(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

/// Apply the saved settings through `set`. Returns the saved `messy` (clamped to 0..=1) for the caller to apply
/// last.
fn load_state(e: &mut Engine, state: Option<&Value>, w: &mut Vec<String>) -> Option<f64> {
    let obj = match state {
        None | Some(Value::Null) => return None,
        Some(Value::Object(o)) => o,
        Some(_) => {
            w.push("state is not an object; using the default settings".to_string());
            return None;
        }
    };
    let mut messy = None;
    for (k, val) in obj {
        let key = camel(k);
        if !STATE_KEYS.contains(&key.as_str()) {
            continue;
        }
        if key == "messy" {
            match val.as_f64() {
                Some(m) => {
                    let c = clamp(m, 0.0, 1.0);
                    if c != m {
                        w.push(format!("state.{k}: {m} out of range, clamped to {c}"));
                    }
                    messy = Some(c);
                }
                None => w.push(format!("state.{k}: {val} is not a number, using the default")),
            }
            continue;
        }
        let patch: StatePatch = match serde_json::from_value(json!({ key.as_str(): val })) {
            Ok(p) => p,
            Err(_) => {
                w.push(format!("state.{k}: {val} is not valid, using the default"));
                continue;
            }
        };
        e.core.set(patch);
        let stored = serde_json::to_value(&e.core.state)
            .ok()
            .and_then(|s| s.get(&key).cloned());
        if let Some(stored) = stored
            && !same_json(&stored, val)
        {
            w.push(format!("state.{k}: {val} adjusted to {stored}"));
        }
    }
    messy
}

/// A finite number within `+-limit`.
fn bounded(v: &Value, limit: f64) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite() && x.abs() <= limit)
}

fn triple(v: Option<&Value>, limit: f64) -> Option<[f64; 3]> {
    let a = v?.as_array()?;
    if a.len() != 3 {
        return None;
    }
    Some([bounded(&a[0], limit)?, bounded(&a[1], limit)?, bounded(&a[2], limit)?])
}

fn id_of(obj: &Map<String, Value>) -> Option<u32> {
    obj.get("id")
        .and_then(Value::as_u64)
        .filter(|&n| (1..u32::MAX as u64).contains(&n))
        .map(|n| n as u32)
}

/// Install the valid ornaments; returns the highest id kept (0 when none).
fn load_ornaments(e: &mut Engine, list: Option<&Value>, w: &mut Vec<String>) -> u32 {
    let items = match list {
        None | Some(Value::Null) => return 0,
        Some(Value::Array(a)) => a,
        Some(_) => {
            w.push("ornaments is not a list; no ornaments loaded".to_string());
            return 0;
        }
    };
    let mut max_id = 0;
    for (n, item) in items.iter().enumerate() {
        let label = match item.get("id").and_then(Value::as_u64) {
            Some(id) => format!("ornament #{id}"),
            None => format!("ornament [{n}]"),
        };
        match parse_ornament(item, &label, w) {
            Ok(o) if e.core.ornaments.iter().any(|x| x.id == o.id) => {
                w.push(format!("{label}: duplicate id, dropped"));
            }
            Ok(o) => {
                max_id = max_id.max(o.id);
                e.core.ornaments.push(o);
            }
            Err(why) => w.push(format!("{label}: {why}, dropped")),
        }
    }
    max_id
}

fn parse_ornament(item: &Value, label: &str, w: &mut Vec<String>) -> Result<Ornament, String> {
    let obj = item.as_object().ok_or("not an object")?;
    let id = id_of(obj).ok_or("missing or invalid id")?;
    let kind = match obj.get("type") {
        Some(Value::String(s)) => OrnType::ALL
            .into_iter()
            .find(|t| t.name() == s)
            .ok_or_else(|| format!("unknown type {s:?}"))?,
        Some(_) => return Err("type is not a string".to_string()),
        None => return Err("missing type".to_string()),
    };
    let local = triple(obj.get("local"), MAX_COORD).ok_or("invalid local position")?;
    let bauble = kind == OrnType::Bauble;
    let default_color = kind.template().map_or("red", |t| t.a);
    let color = match obj.get("color") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => {
            w.push(format!("{label}: missing colour, using {default_color}"));
            default_color.to_string()
        }
    };
    let r = if bauble {
        match obj.get("r").and_then(Value::as_f64).filter(|r| r.is_finite()) {
            Some(r) if (BAUBLE_R.0..=BAUBLE_R.1).contains(&r) => r,
            other => {
                let fixed = clamp(other.unwrap_or(2.0), BAUBLE_R.0, BAUBLE_R.1);
                w.push(format!("{label}: radius {other:?} out of range, using {fixed}"));
                fixed
            }
        }
    } else {
        0.0
    };
    let default_rad = if bauble { r + 1.4 } else { 3.2 };
    let rad = match obj.get("rad").and_then(Value::as_f64) {
        Some(v) if v.is_finite() && v > 0.0 && v <= MAX_RADIUS => v,
        _ => {
            w.push(format!("{label}: invalid footprint radius, using {default_rad}"));
            default_rad
        }
    };
    let tier = match obj.get("tier") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_u64().filter(|&k| k < NT as u64) {
            Some(k) => Some(k as u8),
            None => {
                w.push(format!("{label}: tier {v} does not exist, ornament left unanchored"));
                None
            }
        },
    };
    let num = |k: &str| bounded(obj.get(k).unwrap_or(&Value::Null), 1e4).unwrap_or(0.0);
    let flag = |k: &str| obj.get(k).and_then(Value::as_bool).unwrap_or(false);
    Ok(Ornament {
        id,
        kind,
        color,
        r,
        local,
        tier,
        phi: num("phi"),
        s: clamp(num("s"), 0.0, 1.0),
        rad,
        band: flag("band"),
        stripes: flag("stripes"),
        dots: flag("dots"),
    })
}

/// Install the valid strands; returns the highest id kept (0 when none).
fn load_strands(e: &mut Engine, list: Option<&Value>, w: &mut Vec<String>) -> u32 {
    let items = match list {
        None | Some(Value::Null) => return 0,
        Some(Value::Array(a)) => a,
        Some(_) => {
            w.push("strands is not a list; no strands loaded".to_string());
            return 0;
        }
    };
    let mut max_id = 0;
    for (n, item) in items.iter().enumerate() {
        let label = match item.get("id").and_then(Value::as_u64) {
            Some(id) => format!("strand #{id}"),
            None => format!("strand [{n}]"),
        };
        match parse_strand(e, item, &label, w) {
            Ok(s) if e.core.strands.iter().any(|x| x.id == s.id) => {
                w.push(format!("{label}: duplicate id, dropped"));
            }
            Ok(s) => {
                max_id = max_id.max(s.id);
                e.core.strands.push(s);
            }
            Err(why) => w.push(format!("{label}: {why}, dropped")),
        }
    }
    max_id
}

fn parse_strand(e: &Engine, item: &Value, label: &str, w: &mut Vec<String>) -> Result<Strand, String> {
    let obj = item.as_object().ok_or("not an object")?;
    let id = id_of(obj).ok_or("missing or invalid id")?;
    let kind = match obj.get("kind").and_then(Value::as_str) {
        Some("tinsel") => StrandKind::Tinsel,
        Some("lights") => StrandKind::Lights,
        Some(other) => return Err(format!("unknown kind {other:?}")),
        None => return Err("missing kind".to_string()),
    };
    let raw_color = obj.get("color").and_then(Value::as_str).filter(|c| !c.is_empty());
    let color = match kind {
        StrandKind::Lights => raw_color.unwrap_or("gold").to_string(),
        StrandKind::Tinsel => tinsel_spec(raw_color.unwrap_or("gold"), &e.core.state),
    };
    // `clamp(round(width || default) || 1, 1, 5)` like beginStrand
    let width = match obj.get("width").and_then(Value::as_f64) {
        None => e.core.state.tinsel_width,
        Some(v) => {
            let r = js_round(v);
            let fixed = clamp(if r == 0.0 || r.is_nan() { 1.0 } else { r }, 1.0, 5.0) as u8;
            if fixed as f64 != v {
                w.push(format!("{label}: width {v} out of range, clamped to {fixed}"));
            }
            fixed
        }
    };
    let raw = obj.get("pts").and_then(Value::as_array).ok_or("missing point list")?;
    let mut pts = Vec::new();
    let mut skipped = 0;
    for p in raw.iter().take(MAX_STRAND_POINTS) {
        // `[phi, y, r]`: r is a radius, never negative
        match triple(Some(p), MAX_COORD).filter(|t| t[2] >= 0.0 && t[2] <= MAX_RADIUS) {
            Some(t) => pts.push(t),
            None => skipped += 1,
        }
    }
    if raw.len() > MAX_STRAND_POINTS {
        w.push(format!(
            "{label}: more than {MAX_STRAND_POINTS} points, the rest ignored"
        ));
    }
    if skipped > 0 {
        w.push(format!("{label}: {skipped} invalid point(s) skipped"));
    }
    if pts.len() < 2 {
        return Err(format!("only {} usable point(s)", pts.len()));
    }
    Ok(Strand {
        id,
        kind,
        color,
        width,
        pts,
        geom: None,
    })
}
