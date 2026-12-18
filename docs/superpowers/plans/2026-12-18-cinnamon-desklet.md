# Christmas Tree Desklet (Rust + GTK3) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship the XL glyph tree as an always-animating Cinnamon desktop widget, with a double-click
decorator window, written in Rust + GTK3 and as light on CPU and memory as possible.

**Architecture:** One Rust process in a Cargo workspace with three crates:
- `engine`: a pure port of `xl/tree_xl.js`'s `create()`, checked against golden output dumped from
  the JS engine.
- `render`: a software renderer that turns a frame into an ARGB buffer, using a pre-shrunk "soft"
  glyph atlas, dirty cells and damage rectangles.
- `app`: GTK3. It holds the desklet window, the decorator window, the input handling, persistence
  and autostart.

**Tech Stack:**
- Rust (stable, via rustup), `gtk` 0.18 (gtk-rs for GTK3), `libm`, `ab_glyph`, `serde` +
  `serde_json`
- `flate2` + `base64` (tests only)
- Node (only for `tools/dump_golden.js`), Python 3 `gi` (only for the throwaway spike in Task 0)

**Spec:** `docs/superpowers/specs/2026-12-18-cinnamon-desklet-design.md`. Read it before any task.
The JS reference is `xl/tree_xl.js` (engine and renderer) and `xl/page.html` (UI behaviour).

## Global Constraints

**Engine and fidelity**
- Grid is `COLS = 160`, `ROWS = 100`, `ASP = 5/3`, seed `2026`, `fps 20`, `period 12`, so
  `NFRAMES = 240`.
- The default engine auto-decorates with 64 ornaments, as JS `create()` does (`tree_xl.js:1776`).
- Engine output must match the JS engine. Integer and RNG logic must match exactly. Float output is
  bit-exact where possible; otherwise the spec's budget applies:
  - ≤ 0.2 % of cells differ per frame (32 of 16,000)
  - no ornament, bulb or strand cell missing or added
  - colour differences ≤ 2/255 per channel
  - a diff image is written for every failing frame
- The `engine` crate has no GUI dependencies and no I/O except serde types.

**Widget**
- Size 800 × 833 px. Cell 5 × 8⅓ px. The tree must never be squashed.
- Look: **soft** — glyphs are rasterised at the prototype's 12 × 20 px cell, with font size
  `0.96 × 20` px, centred at `x + CW/2`, `y + CH*0.54` (canvas `textBaseline = 'middle'`), then
  area-downscaled.
- Fonts: JetBrains Mono Regular/Bold (OFL) embedded, with DejaVu Sans Mono embedded as the fallback
  for glyphs JetBrains Mono lacks.
- Animation: 20 fps timer. Frame index = `floor(unix_time_ms / 50)`, counting up forever.
- Desklet input:
  - drag rotates the tree: `yaw = yaw0 + dx / widget_width_px * 2.2π` (from `page.html:412`)
  - a drag turns *Spin slowly* off (`stopSpin`: `yaw = yawAt(fi) mod 2π`, `spin = false`)
  - double-click opens the decorator
  - right-click opens a menu: *Decorate…*, *Spin slowly* (check item), *Move*, *Quit*
  - the desklet never draws UI overlays, and a drag on the desklet never moves ornaments
- Decorator: every prototype control except the three sky "now" buttons and the frame counter.
  Play/Pause lives in the decorator and is not saved. While the decorator is open, the desklet
  holds its last frame.

**Persistence and startup**
- Save file: `~/.config/xmas-tree/tree.json`, with a `version` field.
  - Written ≤ 1 s after a change (debounced) and on quit.
  - An unreadable file is renamed to `tree.json.bad` and the app starts with the default tree.
  - *Spin slowly* and the desklet position are saved. Spin defaults to off.
- App ID `io.github.xmastree.Desklet`. Binary `xmas-tree`. One instance: a second launch makes the
  first open the decorator.
- Autostart file: `~/.config/autostart/xmas-tree.desktop`. Install the binary to `~/.local/bin`;
  no root needed.

**Budgets (measure, don't promise)**
- Tree still: ≤ 3 % of one core. Spin on: ≤ 10 %. CPU counts the desklet **plus the extra load
  on `cinnamon` and `Xorg`** against a baseline with the desklet off.
- Desklet RSS ≤ 40 MB. Login to first frame ≤ 1 s.

**Out of scope for v1:** GIF export, a size setting, Wayland, other desktops and OSes, and touch
input.

## Review Focus

1. **Save file from an older or partial version** (missing fields, an unknown ornament type, a
   strand with fewer than 2 points). Expect: load what is valid, use defaults for the rest, drop
   invalid items. Never crash or reset everything. *Test in Task 11.*
2. **Monitor unplugged / resolution changed** with a saved position off-screen. Expect: the desklet
   comes back fully on a visible monitor. *Test in Task 16.*
3. **Cinnamon restart or a compositor change** (`cinnamon --replace`) while the widget is running.
   Expect: the widget stays on the desktop layer with the same hints and keeps animating. *Checked in
   Task 15.*
4. **A very long session** (frame index in the billions, days of uptime). Expect: no drift or
   overflow, and sky events still scheduled. JS uses doubles, so `fa` must be `i64`, not `i32`.
   *Test in Task 10.*
5. **Rapid double-clicks, or a double-click while the decorator is already open.** Expect: exactly
   one decorator window, which is raised. *Test in Task 16.*

---

## File Structure

```
tools/
  golden_scenarios.json      # shared scenario list: ops + checkpoints (JS and Rust both replay it)
  dump_golden.js             # runs xl/tree_xl.js over the scenarios -> desklet/engine/tests/golden/*.json.gz
  compare/index.html         # look review page: browser render vs Rust PNGs side by side
scratch/spike_window.py      # Task 0 only, gitignored
desklet/
  Cargo.toml                 # workspace: engine, render, app
  engine/src/
    lib.rs                   # Engine struct + public API (Task 11), re-exports
    jsmath.rs                # JS-semantics helpers, hash, rng, libm wrappers, v8 hypot (Task 2)
    color.rs                 # pack/unpack/hex/tone/lum/normHex/tinselBase/palette (Task 2)
    consts.rs                # constants, palettes, ORN_COLORS, TEMPLATES (Task 2)
    cloud.rs                 # tiers + tree cloud (Task 3)
    background.rs            # shadow map, ground, basket, gifts, shadeBackground (Task 4)
    compose.rs               # renderTree, star topper, compose/ensure (Task 5)
    strings.rs               # pre-strung tinsel + lights, icicles (Task 6)
    ornaments.rs             # ornament cells, drawOrnaments, occlusion, autoDecorate, anchors (Task 7)
    strands.rs               # user strands + brushProfile (Task 8)
    frame.rs                 # frame(): overlays, touched list, glows, sprites (Task 9)
    sky.rs                   # sky events (Task 10)
    state.rs                 # State, StatePatch, set() (Task 5), JS validation (Task 10)
    save.rs                  # SaveFile serde (Task 11)
  engine/tests/
    golden.rs                # fixture loader + scenario replay + comparison/budget + diff PNGs
    golden/                  # *.json.gz fixtures (committed)
    behaviour.rs             # build.js behaviour tests re-expressed (Task 11)
  render/src/
    lib.rs                   # Renderer (Task 13)
    atlas.rs                 # soft glyph atlas (Task 12)
    fonts/                   # JetBrainsMono-Regular.ttf, -Bold.ttf, DejaVuSansMono.ttf, -Bold.ttf, OFL.txt, LICENSE-DejaVu.txt
  render/examples/render_png.rs   # writes PNGs of scenario frames (Task 13/14)
  app/src/
    main.rs                  # GtkApplication, single instance, timer (Task 15)
    desklet.rs               # desklet window, hints, drawing, input, menu, move (Tasks 15-16)
    decorator.rs             # decorator window + controls (Task 17)
    tree_view.rs             # decorator tree canvas: ornament drag, strands, brush, selection (Task 18)
    persist.rs               # load/save, debounce, position clamp (Task 16)
    style.css                # decorator styling (Task 17)
  install.sh                 # build + install + autostart (Task 19)
```

---

### Task 0: Window-behaviour spike (throwaway, no Rust needed)

**Files:**
- Create: `scratch/spike_window.py` (gitignored)
- Create: `docs/superpowers/specs/2026-12-18-window-spike-results.md`

**Interfaces:**
- Produces: the chosen GTK3 hint recipe that Task 15 copies, recorded in the results file.

- [ ] **Step 1:** Write `scratch/spike_window.py MODE`.
  - It opens an undecorated 800 × 833 GTK3 window filled with `#0a1230`, with a white label.
  - It prints `press`, `drag`, `double` and `right` events to stdout.
  - `MODE` selects one hint set:
    - `desktop`: `set_type_hint(Gdk.WindowTypeHint.DESKTOP)`
    - `below`: NORMAL hint plus `set_keep_below(True)`, `set_skip_taskbar_hint(True)`,
      `set_skip_pager_hint(True)`, `stick()`, `set_decorated(False)`
    - `dock`: `DOCK` plus `set_keep_below(True)`
- [ ] **Step 2:** For each mode, run it and record pass or fail for each property:
  - **(a) Below other windows.** Open a terminal over it and check the order in
    `xprop -root _NET_CLIENT_LIST_STACKING`.
  - **(b) Survives Show Desktop.** Run `wmctrl -k on`, then check the window is still mapped
    (`xprop -id <id> _NET_WM_STATE` has no `_NET_WM_STATE_HIDDEN`), then run `wmctrl -k off`.
  - **(c) Not in the taskbar or alt-tab.** Check `_NET_WM_STATE` contains `SKIP_TASKBAR` and
    `SKIP_PAGER`. Confirm visually, or ask the user.
  - **(d) On all workspaces.** Check `wmctrl -l` shows desktop `-1`.
  - **(e) Receives press, drag, double-click and right-click.** Use the desktop click tools if
    available; otherwise ask the user to click, and read stdout.
  - **(f) Survives a Cinnamon restart.** Run `cinnamon --replace &` from a terminal the user
    approves, then re-check (a) through (e).
- [ ] **Step 3:** Write the results table into the results file. Pick the mode that passes the most,
  preferring `desktop`.
  - If none passes everything, use `below` and write down which properties fail.
  - **If (b) fails for the chosen mode, stop and tell the user before Task 15. The spec requires
    this.**
- [ ] **Step 4: Commit** the results doc: `docs: window-behaviour spike results`.

> **Prerequisite before Task 1:** the user installs Rust (`curl https://sh.rustup.rs -sSf | sh`) and
> `sudo apt install libgtk-3-dev`. Verify with `cargo --version` and
> `pkg-config --modversion gtk+-3.0` (expect `3.24.x`).

---

### Task 1: Golden fixtures from the JS engine

**Files:**
- Modify: `xl/tree_xl.js`: add a read-only `debug` getter to the object returned by `create()`
  (around line 1778).
- Create: `tools/golden_scenarios.json`, `tools/dump_golden.js`
- Create: `desklet/engine/tests/golden/*.json.gz` (generated)

**Interfaces:**
- Produces, consumed by every engine task:
  - **Scenario format.** `{ "name": str, "opts": {seed?, ornaments?}, "steps": [ op ] }`. Each `op`
    is one of:
    - `{"set": {...state patch}}`
    - `{"autoDecorate": n}`
    - `{"clearOrnaments": true}`
    - `{"addOrnament": [spec, col, row]}`
    - `{"paint": {"kind", "color", "width", "path": [[col, row, yaw], ...]}}`, which runs
      begin → for each point `set({yaw})`, `frame(0)`, `extendStrand` → end
    - `{"undoStrand": true}`
    - `{"checkpoint": {"what": "cloud" | "background" | "static" | "frame" | "brush" | "preview" | "snap" | "pick" | "schedule" | "helpers", ...args}}`
  - **Fixture file.** `golden/<scenario>.json.gz` holds `{ "checkpoints": [ {what, args, data} ] }`.
    Typed arrays are base64 of their little-endian bytes, with keys `ch` (u16), `fg` (u32),
    `bg` (i32), `layer` (u8), `touched` (i32), and cloud arrays as f32. `glows` and `sprites` are
    plain JSON.

- [ ] **Step 1:** Add `get debug()` to the returned API. It exposes:
  - `NS`
  - the cloud arrays (`CXs, CYs, CZs, CNX, CNY, CNZ, CS, CH, CTONE, CW, CPHI, CSX, CSY, CSZ, CK, CM`,
    each `.subarray(0, NS)`)
  - `tiers`
  - `smap`
  - the background grids (`bch, bfg, bbg, blayer, bzb, bLIT`)
  - `fns`: the closure-private helpers the `helpers` scenario needs (`hash`, `rng`, `pack`,
    `unpack`, `tone`, `lum`, `palette`, `tinselBase`, `normHex`, `tinselRGB`)

  It must not change any behaviour. *Call made during planning:* this is the only edit to the
  prototype, and it is inert.
- [ ] **Step 2:** Run `cd xl && node build.js`. Expected: it ends without `FAIL:`. The debug getter
  is inert.
- [ ] **Step 3:** Write `golden_scenarios.json` with at least these scenarios:
  - `helpers`: test vectors for `hash`, `rng`, `pack`, `Math.round` ties, `|0` / `>>>` edge
    values, `sin`/`cos`/`exp`/`pow`/`atan2`/`hypot`/`acos` on 1,000 seeded inputs, `normHex`,
    `tinselRGB`
  - `cloud_m30`, `cloud_m0`, `cloud_m90` (messy 0.3 / 0 / 0.9): cloud + background
  - `bare`: `clearOrnaments`, set `{tinsel: false, strung: false, icicles: false}`; static at
    yaw 0, 1.1 and 3.0
  - `strings`: static for strung/tinsel/icicles on, `tinselWidth` 1–5, `prehungColor`
    `classic`/`gold`/`#000000`, messy 0.8
  - `default`: static + frames 0, 17, 74, 203 with `skyEvents: false`
  - `decorated_yaws`: static at 8 yaws; `snap` and `pick` at 6 points; `preview` for every type
  - `strands`: the `build.js` section 5 and section 8 paint paths; static + frames 9 and 33;
    `brush` for every kind, colour and width
  - `spin`: `spin: true, skyLoop: 240`, frames 0, 9, 120, 249
  - `sky`: `skyEvents: true` for each `skyRate`; `schedule` over `[0, 200000)`; frames sampled
    inside a meteor, a shower and an aurora, found from the schedule
  - `ui`: `frame(33, {selected, hover})` and `frame(21, {brush})`
  - `lightsnow`: frames 0, 17 and 74 for each `lightMode` (6), each `lightColors` (4),
    `brightness` 0.2 and 1.6, `snow` 0 and 1, and `lights: false`
  - `bigclock`: production frame indices. The widget uses `unix_ms / 50 ≈ 3.6e10`, where `|0`
    wraps.
    - `schedule` over `[3.6e10, 3.6e10 + 200000)`
    - frames at `3.6e10 + k`, sampled inside a meteor, a shower and an aurora from that schedule
    - frames at `3.6e10 + 17` with sky off

    Checked during planning: the JS engine gives 334 events in that window, with no NaN.
- [ ] **Step 4:** Write `dump_golden.js`. It replays each scenario on
  `require('../xl/tree_xl.js').create(opts)` and writes the fixtures.
- [ ] **Step 5:** Run `node tools/dump_golden.js`. Expected: one `.json.gz` per scenario, total
  size under 15 MB. Running it twice produces byte-identical files. Write `node --version` into
  `golden/NODE_VERSION`.
- [ ] **Step 6: Commit** `xl/tree_xl.js`, `tools/` and the fixtures:
  `test: golden fixtures dumped from the JS engine`.

### Task 2: Workspace, JS-semantics helpers, constants, colours

**Files:**
- Create: `desklet/Cargo.toml`, `desklet/engine/Cargo.toml`
- Create: `engine/src/{lib.rs, jsmath.rs, color.rs, consts.rs}`
- Create: `engine/tests/golden.rs` (fixture loader + `helpers` test)

**Interfaces:**
- Produces in `jsmath`:
  - `to_int32(f64) -> i32` and `to_uint32(f64) -> u32`: ECMAScript ToInt32/ToUint32, wrapping
    mod 2³². Never use `as` alone, because it saturates.
  - `js_round(f64) -> f64`: halves go to +∞.
  - `js_max`, `js_min` (f64, f64) -> f64: propagate NaN.
  - `imul(i32, i32) -> i32`
  - `hash(a: i32, b: i32, c: i32, d: i32) -> f64` (port of `tree_xl.js:49`)
  - `struct Rng(i32)` with `fn next(&mut self) -> f64` (port of `:57`)
  - `sin, cos, exp, pow, atan2, acos, sqrt` from `libm`
  - `hypot(&[f64]) -> f64`, a port of V8's `Math.hypot`: scale by the max absolute value, then
    Kahan-compensated sum of squares
  - `clamp`, `smooth`, `mix`, `mix3`, `norm3`
- Produces in `color`:
  - `pack([f64; 3]) -> u32`, `unpack(u32) -> [f64; 3]`, `hex(&str) -> [f64; 3]`
  - `tone`, `tone1`, `lum`
  - `norm_hex(&str) -> Option<String>`
  - `tinsel_base(&str) -> [f64; 3]`
  - `palette(&[(f64, [f64; 3])], f64) -> [f64; 3]`
- Produces in `consts`: every top-level constant in `tree_xl.js:28-142` (`COLS`, `ROWS`, `N`, `ASP`,
  `CX`, `TILT`, `CA`, `SA`, `YG`, `APEX`, `LKEY`, `LRIM`, `KEY`, `RIM`, `VIEW`, `FOL_PAL`,
  `SNOW_PAL`, `ORN_COLORS`, `TEMPLATES`, `ORNAMENT_TYPES`).
  - Keep insertion order: `ORN_COLORS` and `TEMPLATES` are ordered slices, not hash maps.
- Produces in `tests/golden.rs`:
  - `load(name) -> Fixture`
  - `assert_grid(name, label, got: GridRef, want, budget: Budget)`. It writes
    `target/golden-diff/<name>-<label>.png` on failure.
  - `Budget::EXACT` and `Budget::SPEC` (the spec's 0.2 % / 2-per-channel / no-missing-decoration
    rule)

- [ ] **Step 1:** Write `golden::helpers_match_js`. For every vector in `helpers.json.gz`, assert
  `got.to_bits() == want.to_bits()` for floats and `==` for integers.
- [ ] **Step 2:** `cd desklet && cargo test -p engine helpers_match_js`. Expected: FAIL, because
  the functions are not defined yet.
- [ ] **Step 3:** Implement `jsmath`, `color` and `consts` as specified above.
- [ ] **Step 4:** Run the test again. Expected: PASS.
  - If a `libm` function is not bit-exact on some vectors, port that function from V8's
    `src/base/ieee754.cc` (fdlibm) into `jsmath.rs` until it is. Only if that is impossible,
    record the function and its maximum ulp error in `jsmath.rs`; Tasks 3–10 then use
    `Budget::SPEC` for affected output.
  - Do not loosen integer checks.
- [ ] **Step 5: Commit** `feat(engine): JS-semantics math, colours, constants`.

### Task 3: Tiers and tree cloud

**Files:**
- Create: `engine/src/cloud.rs`. It ports `tree_xl.js:161-260`: `buildTiers`, `tierP`, `alloc`,
  `pushSample`, `buildCloud`.

**Interfaces:**
- Consumes: `jsmath`, `consts`.
- Produces:
  - `struct Tier { k, y_a, drop, y_r, rr, n_b, off }`
  - `struct Cloud { ns: usize, x, y, z, nx, ny, nz, s, h, tone, w, phi, sx, sy, sz: Vec<f32>, k, m: Vec<u8> }`
  - `fn build_tiers(seed: u32, messy: f64) -> (Vec<Tier>, Vec<BranchVar>)`
  - `fn tier_p(t: &Tier, phi: f64, s: f64, out: &mut [f64; 8])`
  - `fn build_cloud(seed: u32, messy: f64) -> (Vec<Tier>, Cloud)`
  - Values are stored as f32 at exactly the points JS writes to `Float32Array`. The intermediate
    math is f64.

- [ ] **Step 1:** Write the test `cloud_matches_js` for `cloud_m0`, `cloud_m30` and `cloud_m90`.
  - `ns` must be equal.
  - Every array must be equal bitwise.
  - Tier fields must be equal bitwise.
- [ ] **Step 2:** Run it. Expected: FAIL.
- [ ] **Step 3:** Implement the port.
- [ ] **Step 4:** Run it. Expected: PASS.
- [ ] **Step 5: Commit** `feat(engine): tiers and tree cloud`.

### Task 4: Background

**Files:**
- Create: `engine/src/background.rs`. It ports `tree_xl.js:261-530`: shadow map (`shadowAt`,
  `splatTreeShadow`), `bput`, `bsplat`, `GIFTS`, `groundH`, `buildGround`, `buildBasket`,
  `buildGifts`, `blurField`, `shadeBackground`.

**Interfaces:**
- Consumes: `Cloud`, `Tier`.
- Produces:
  - `struct Background { ch: Vec<u16>, fg: Vec<u32>, bg: Vec<i32>, layer: Vec<u8>, zb: Vec<f32>, lit: Vec<f32> }`
  - `struct ShadowMap { data: Vec<f32> }` (640 × 640)
  - `fn build_background(cloud: &Cloud, tiers: &[Tier]) -> (Background, ShadowMap)`. It calls
    `splatTreeShadow(0)` first, as `create()` does at `:1772`.
  - **The background is built once, at construction, from the default (messy 0.3) cloud.**
    `create()` (`:1771-1776`) never rebuilds it; a later `messy` change rebuilds only the cloud,
    and `compose` re-splats the shadow map per yaw (`:573`). So the Rust engine also builds it at
    defaults, and a loaded save applies its `messy` afterwards through `set()`.
  - `pub fn blur_field(src: &[f32], mask: &[f32], rx: i32, ry: i32) -> Vec<f32>`. Task 5 reuses it.

- [ ] **Step 1:** Write the test `background_matches_js` for `cloud_m30` and `cloud_m90`, comparing
  every grid with `Budget::EXACT`, and `smap` bitwise. For `cloud_m90` the engine is created at
  defaults and then `set({messy: 0.9})`, as the scenario does, so its background equals the
  default one.
- [ ] **Step 2:** Run it. Expected: FAIL.
- [ ] **Step 3:** Implement the port.
- [ ] **Step 4:** Run it. Expected: PASS, or within `Budget::SPEC` for `fg` with the reason noted
  in the test.
- [ ] **Step 5: Commit** `feat(engine): background, ground, basket, gifts`.

### Task 5: Tree compose (no decorations)

**Files:**
- Create: `engine/src/compose.rs`. It ports:
  - `tree_xl.js:531-675`: the static and work grids, `put`, `RAMP`, `renderTree`. The ornament
    occlusion hooks are called but are empty until Task 7.
  - `:1080-1123`: `STAR` and `starTpl`.
  - `:1124-1146`: `compose`, `ensure`. Strings, user strands, ornaments and icicles are empty
    stubs for now.
- Modify: `engine/src/lib.rs`: add a crate-internal `struct Core` holding the state, cloud,
  background and grids.
- Create: `engine/src/state.rs`, with the `State`, enums and `StatePatch` exactly as Task 10's
  Interfaces block defines them, plus `Core::set(&mut self, p: StatePatch)` with the JS dirty and
  rebuild semantics (`tree_xl.js:1668-1686`) but **no validation yet**. Task 10 adds validation.
  - `State` and `StatePatch` use `#[serde(rename_all = "camelCase")]`, so a scenario's
    `{"set": {...}}` JSON deserializes straight into `StatePatch`. The golden replay harness in
    `tests/golden.rs` uses this from now on.

**Interfaces:**
- Produces:
  - `Core::compose(&mut self, yaw: f64)` and `Core::ensure(&mut self, yaw: f64)`
  - fields `sch: Vec<u16>, sfg: Vec<u32>, sbg: Vec<i32>, layer: Vec<u8>, sidx: Vec<i32>, zb: Vec<f32>, version: u32, composed_yaw: f64, dirty: bool`
  - `Core::static_grid(&self) -> GridRef<'_>`

- [ ] **Step 1:** Write the test `static_bare_matches_js` for scenario `bare` at the three yaws,
  under `Budget::SPEC`.
- [ ] **Step 2:** Run it. Expected: FAIL.
- [ ] **Step 3:** Implement the port.
- [ ] **Step 4:** Run it. Expected: PASS.
- [ ] **Step 5: Commit** `feat(engine): tree compose and star topper`.

### Task 6: Pre-strung tinsel, lights and icicles

**Files:**
- Create: `engine/src/strings.rs`. It ports:
  - `tree_xl.js:676-812`: `envelope`, `curveFn`, `buildStrings`, `dput`, `ropeGlyph`,
    `traceCurve`, the bulb and tinsel constants, `tinselAlong`, `lightsAlong`, `drawStrings`,
    `TINSEL_COLS`, `tinselSpec`, `tinselRGB`
  - `:1062-1079`: `drawIcicles`
- Modify: `compose.rs`: call the real `draw_strings` and `draw_icicles`.

**Interfaces:**
- Produces:
  - `pub fn tinsel_rgb(color: &str, state: &State) -> [f64; 3]`
  - `Core.bulbs: Vec<Bulb>`, `Core.tinsel_cells: Vec<TinselCell>`, `Core.glint_cells: Vec<Glint>`.
    `frame.rs` uses these in Task 9.

- [ ] **Step 1:** Write the test `static_strings_matches_js` for every checkpoint in `strings`.
- [ ] **Step 2:** Run it. Expected: FAIL.
- [ ] **Step 3:** Implement the port.
- [ ] **Step 4:** Run the test plus `static_bare_matches_js`. Expected: both PASS.
- [ ] **Step 5: Commit** `feat(engine): pre-strung tinsel, lights, icicles`.

### Task 7: Ornaments

**Files:**
- Create: `engine/src/ornaments.rs`. It ports:
  - `tree_xl.js:546-570`: `ornFootprint`, `prepOrnOcclusion`, the OFP lists
  - `:889-1061`: `contactShadow`, `shadeScale`, `baubleCells`, `oput`, `drawBauble`,
    `templateCells`, `drawTemplate`, `hangDrop`, `ornamentScreen`, `drawOrnaments`
  - `:1148-1183`: `autoDecorate`
  - `:1687-1724` and `:1751-1777`: `reanchor`, `findAnchor`, `addOrnament`, `snapPreview`,
    `pick`, `isTree`, `removeOrnament`, `clearOrnaments`, `previewOrnament`
- Modify: `compose.rs`: hook up the occlusion and `draw_ornaments`.

**Interfaces:**
- Produces, with ids assigned the same way as JS `nextId`:
  - The `kind` field of `Ornament` and `OrnamentSpec` is serialized as `"type"`
    (`#[serde(rename = "type")]`), and `OrnType` variants as the JS strings (`bauble`, `bell`, …),
    so scenario JSON and the save file use the JS names.
  - `#[derive(Serialize, Deserialize, Clone)] struct Ornament { id: u32, kind: OrnType, color: String, r: f64, local: [f64; 3], tier: Option<u8>, phi: f64, s: f64, rad: f64, band: bool, stripes: bool, dots: bool }`
  - `enum OrnType { Bauble, Bell, Star, Flake, Ginger, Cane, Heart, Drum, Pine }`, in this order
  - `struct OrnamentSpec { kind: OrnType, color: Option<String>, r: Option<f64>, band: bool, stripes: bool, dots: bool }`
  - `struct PreviewCell { dx: i32, dy: i32, ch: char, color: u32, bg: i32 }`
  - `enum Sprite { Glyph { x: f64, y: f64, ch: char, color: u32, bg: Option<i32>, alpha: f64, size: f64 }, Ring { x, y, rx, ry }, Rect { x, y, w, h }, Dot { x, y, r } }`
    - shape sprites also carry `alpha: Option<f64>`, `color: Option<u32>`, `width: Option<f64>` and
      `dash: Vec<f64>`

- [ ] **Step 1:** Write the tests for `decorated_yaws`:
  - `static_decorated_matches_js`: static at 8 yaws, `Budget::SPEC`
  - `snap_preview_matches_js`: sprites, with floats within 1e-9
  - `pick_matches_js`: ids equal
  - `preview_matches_js`: cells equal
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement the port.
- [ ] **Step 4:** Run all the engine tests. Expected: PASS.
- [ ] **Step 5: Commit** `feat(engine): ornaments, anchors, auto-decorate`.

### Task 8: User strands and brush profile

**Files:**
- Create: `engine/src/strands.rs`. It ports `tree_xl.js:813-888` (`strandGeom`, `strandFn`,
  `BRUSH_HALF`, `brushProfile`, `drawUserStrands`) and `:1725-1749` (`beginStrand`,
  `extendStrand`, `endStrand`, `undoStrand`, `clearStrands`).

**Interfaces:**
- Produces:
  - `#[derive(Serialize, Deserialize, Clone)] struct Strand { id: u32, kind: StrandKind, color: String, width: u8, pts: Vec<[f64; 3]> }`. The geometry cache is `#[serde(skip)]`.
  - `enum StrandKind { Tinsel, Lights }`
  - `struct BrushProfile { rows: i32, cols: i32, glow: bool, cells: Vec<BrushCell { dx, dy, ch, color }> }`
  - Core methods:
    - `begin_strand(kind, color: &str, width: Option<u8>) -> u32`
    - `extend_strand(id: u32, col: f64, row: f64) -> bool`
    - `end_strand(id)`, `undo_strand()`, `clear_strands()`
    - `brush_profile(kind, color: &str, width: u8) -> BrushProfile`

- [ ] **Step 1:** Write the tests:
  - `strands_static_matches_js` (scenario `strands`)
  - `brush_profile_matches_js`
  - `strand_with_one_point_is_dropped`: `endStrand` on a strand with fewer than 2 points removes it
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement the port.
- [ ] **Step 4:** Run them. Expected: PASS.
- [ ] **Step 5: Commit** `feat(engine): painted strands and brush profile`.

### Task 9: Animated frame (everything except sky events)

**Files:**
- Create: `engine/src/frame.rs`. It ports `tree_xl.js:1184-1206` (`SNOW`, `addSnow`, `RAYS`) and
  `:1469-1660` (`frame` and its helpers: `touch`, `setCell`, `addLight`, `wave`, `isSkyish`,
  `bulbIntensity`, `bulbColor`, `yawAt`, ground glints, near flakes, additive light, brush cursor,
  `drawList`). Leave the sky-event call as a no-op hook.

**Interfaces:**
- Produces:
  - `struct Frame { ch: Vec<u16>, fg: Vec<u32>, bg: Vec<i32>, touched: Vec<i32>, glows: Vec<Glow>, sprites: Vec<Sprite>, index: i64, version: u32, yaw: f64 }`
  - `struct Glow { x: f64, y: f64, r: f64, rgb: [u8; 3], a: f64 }`
  - `struct Ui { selected: u32, hover: u32, brush: Option<BrushAt { col, row, kind, color: String, width: u8 }>, no_events: bool }`
  - `Core::frame(&mut self, fi: i64, ui: Option<&Ui>) -> &Frame`
  - `Core::yaw_at(&self, fi: i64) -> f64`
  - The `fg` bit `0x1000000` means bold, as in JS.

- [ ] **Step 1:** Write the tests:
  - `frames_match_js`: `default`, `spin`, `ui` and `lightsnow` frames, and the sky-off
    `bigclock` frames, all with `skyEvents: false`
  - `ui_never_leaks`: `frame(33)` is identical before and after `frame(33, Some(&ui))`
  - `loop_closes`: `frame(i) == frame(i + 240)` with sky events off
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement the port.
- [ ] **Step 4:** Run them. Expected: PASS.
- [ ] **Step 5: Commit** `feat(engine): animated frame overlays`.

### Task 10: Sky events and state

**Files:**
- Create: `engine/src/sky.rs`. It ports `tree_xl.js:1207-1468`: rates, meteor, shower and aurora
  construction, `autoEvents`, `skySchedule`, the drawing functions and `tintGround`. **Leave out
  `trigger`.** The manual triggers are dropped, and `skyTriggers` is not ported.
- Create: `engine/src/state.rs`. It ports `state` (`:154-159`) and `set()` (`:1668-1686`), minus
  `skyTriggers`.

**Interfaces:**
- Produces:
  - `#[derive(Serialize, Deserialize, Clone, PartialEq)] struct State { yaw: f64, spin: bool, snow: f64, lights: bool, light_mode: LightMode, light_colors: LightColors, brightness: f64, messy: f64, tinsel: bool, icicles: bool, strung: bool, tinsel_width: u8, tinsel_color: String, prehung_color: String, sky_events: bool, sky_rate: SkyRate, sky_loop: i64, sky_loop_from: i64 }`
    - `LightMode { Mixed, Chase, Twinkle, Pulse, Warm, Steady }`
    - `LightColors { Multi, Warm, Ice, Gold }`
    - `SkyRate { Rare, Sometimes, Often }`
    - serde names match the JS strings
  - `#[derive(Default)] struct StatePatch`: an `Option<_>` for each field
  - `State`, the enums, `StatePatch` and the unvalidated `Core::set` already exist from Task 5.
    This task adds the JS validation to `Core::set`:
    - `tinsel_width` is clamped to 1..=5
    - a bad hex colour is ignored
    - `messy` triggers a cloud rebuild and reanchor
  - `Core::sky_schedule(f0: i64, f1: i64) -> Vec<SkyEventInfo { kind, start: i64, dur: i64 }>`
  - Absolute frames are `i64` throughout.

- [ ] **Step 1:** Write the tests:
  - `sky_frames_match_js`: `sky` and `bigclock` frames
  - `sky_schedule_matches_js`: `sky` and `bigclock` schedules
  - `set_validates_like_js`: inputs `tinselColor: "banana"`, `"#12345"`, `"#A0F"` give
    `#4fc3ff`, `#4fc3ff`, `#aa00ff`; `tinselWidth` 0 and 9 give 1 and 5
  - **Review Focus 4:** `huge_frame_index_is_fine`. `frame(3_000_000_000)` and
    `frame(3_000_000_000 + 240)` don't panic, and the base layer (sky off) is equal to `frame(0)`'s
    base.
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement the port.
- [ ] **Step 4:** Run all engine tests. Expected: PASS.
- [ ] **Step 5: Commit** `feat(engine): sky events and validated state`.

### Task 11: Public engine API, save file, behaviour tests

**Files:**
- Modify: `engine/src/lib.rs`: the public `Engine`.
- Create: `engine/src/save.rs`, `engine/tests/behaviour.rs`

**Interfaces:**
- Produces, used by `render` and `app`:
  - `Engine::new(EngineOptions { seed: u32 = 2026, ornaments: usize = 64 }) -> Engine`
  - `state(&self) -> &State`, `set(&mut self, StatePatch)`
  - `frame(&mut self, fi: i64, ui: Option<&Ui>) -> &Frame`, `static_grid(&mut self) -> GridRef<'_>`,
    `yaw_at(&self, fi: i64) -> f64`
  - ornaments: `ornaments() -> &[Ornament]`, `add_ornament(&OrnamentSpec, col: f64, row: f64) -> Option<u32>`,
    `set_ornament(id, OrnamentPatch)`, `remove_ornament(id)`, `restore_ornament(Ornament)`,
    `clear_ornaments()`, `auto_decorate(count: usize)`, `pick(col: f64, row: f64) -> Option<u32>`,
    `is_tree(col, row) -> bool`, `snap_preview(&OrnamentSpec, col, row) -> Option<Vec<Sprite>>`,
    `preview_ornament(&OrnamentSpec) -> Vec<PreviewCell>`
  - strands: `strands() -> &[Strand]` plus the Task 8 methods; `brush_profile`, `tinsel_rgb`
  - `stats() -> Stats { samples, bulbs, tinsel, glints, ornaments, version }`
  - `ORNAMENT_TYPES: &[OrnType]`, `ORN_COLOR_NAMES: &[&str]`
  - `save(&self) -> SaveFile`
  - `Engine::load(SaveFile) -> (Engine, Vec<String> /* warnings */)`
  - `#[derive(Serialize, Deserialize)] struct SaveFile { version: u32 /* =1 */, state: State, ornaments: Vec<Ornament>, strands: Vec<Strand>, next_id: u32, strand_seq: u32 }`
    - every field is `#[serde(default)]`
    - the app adds `spin`, `x`, `y`: these already live in `state.spin`, and the window position
      goes in the app layer (Task 16)

- [ ] **Step 1:** Write `behaviour.rs`, re-expressing `xl/build.js` sections 1–9:
  - call-order independence
  - a fresh engine gives the same output
  - state round trip
  - spin loop
  - strand and UI leak
  - tinsel width
  - brush
  - custom colours
  - ornament pop-in sweep: max cells 12, max visibility jump 0.2, at messy 0.3 and 0.8

  Then add:
  - `save_load_round_trip`: auto-decorate, paint the `strands` path, set 5 settings including
    `messy: 0.8` → `save` → JSON → `load` → `frame(17)` is identical
  - **Review Focus 1:** `load_tolerates_bad_input`. The input JSON has a missing `state.snow`,
    an ornament with `"type": "unicorn"`, a strand with 1 point and `tinsel_width: 42`.
    - The result has `snow == 0.6` (the default), the unicorn dropped, the 1-point strand dropped
      and `tinsel_width == 5`.
    - Warnings mention all three.
    - The other ornaments are kept.
- [ ] **Step 2:** Run `cargo test -p engine`. Expected: the new tests FAIL.
- [ ] **Step 3:** Implement the public API and `save.rs`. Deserialize leniently: parse into
  `serde_json::Value`, then validate item by item.
- [ ] **Step 4:** Run `cargo test -p engine --release`. Expected: all tests PASS.
- [ ] **Step 5: Commit** `feat(engine): public API, save file, behaviour tests`.

### Task 12: Soft glyph atlas

**Files:**
- Create: `desklet/render/Cargo.toml`, `render/src/atlas.rs`
- Create: `render/fonts/*`. Download JetBrains Mono 2.304 TTFs and their OFL from
  github.com/JetBrains/JetBrainsMono releases. Copy DejaVu Sans Mono from
  `/usr/share/fonts/truetype/dejavu/` with its licence.

**Interfaces:**
- Produces:
  - `struct Atlas`
  - `Atlas::new(cell_w: f64 /*5.0*/, cell_h: f64 /*25/3*/) -> Atlas`
  - `Atlas::get(ch: char, bold: bool, scale: f64, phase: u8) -> &Mask`
  - `struct Mask { w: u32, h: u32, ox: i32, oy: i32, a: Vec<u8> }`: coverage relative to the
    cell's top-left pixel
  - **Phase.** The row's vertical sub-pixel phase. Row `r` starts at `y = r * 25/3`, so there are
    3 phases: `r % 3`.
  - **Method.**
    1. Rasterise the glyph with `ab_glyph` at `px = 0.96 × 20 × scale`, centred at `(6, 20 × 0.54)`
       of a 12 × 20 cell, in a hi-res box 3 cells wide × 2 cells tall, so overflow isn't clipped.
    2. Box-filter downscale by `5/12` horizontally and `(25/3)/20` vertically, at the phase offset.
  - **Fallback.** A glyph missing from JetBrains Mono comes from DejaVu, and the atlas reports
    which font was used.
  - Masks are built lazily and cached.

- [ ] **Step 1:** Write the tests:
  - `every_engine_glyph_has_coverage`: for every char the engine can emit (collect them from all
    golden fixtures' `ch`, plus sprite chars), the regular and bold masks have nonzero coverage,
    except `' '`
  - `fallback_glyphs_use_dejavu_only_when_missing`: `●`, `✦` and `¦` report their font, and
    `'A'` reports JetBrains Mono
  - `downscale_preserves_ink`: for `'#'`, the sum of mask coverage ≈ the hi-res coverage ×
    (5/12) × (25/3/20), within 2 %
- [ ] **Step 2:** Run `cargo test -p render`. Expected: FAIL.
- [ ] **Step 3:** Implement the atlas.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5: Commit** `feat(render): soft glyph atlas with embedded fonts`.

### Task 13: Frame renderer with dirty cells and damage

**Files:**
- Create: `render/src/lib.rs`. It ports the logic of `createRenderer` (`tree_xl.js:1798-1954`)
  into a software ARGB buffer:
  - the sky gradient and the moon and tree radial glows (`paintSky`)
  - `base` (sky + cell fills) and `stat` (base + glyphs) layers, with `syncStatic` repainting only
    the static cells that changed
  - for each frame: restore the touched cells from `stat`/`base`, then fills, regular glyphs, bold
    glyphs, additive glows (radial gradient, `lighter`) and sprites (`drawShape` with the
    `shadowBlur 4` approximated by a 2-pass box blur of the shape's alpha)
- Create: `render/examples/render_png.rs`

**Interfaces:**
- Consumes: `engine::{Engine, Frame, Sprite, Glow, GridRef}`, `Atlas`.
- Produces:
  - `struct Renderer`
  - `Renderer::new(width: u32 /*800*/, height: u32 /*833*/) -> Renderer`
  - `Renderer::draw(&mut self, eng: &mut Engine, fi: i64, ui: Option<&Ui>, extra: &[Sprite]) -> Damage`
  - `Renderer::pixels(&self) -> &[u32]` (premultiplied ARGB32, stride = width, as Cairo
    `ImageSurface` FORMAT_ARGB32 expects)
  - `struct Damage { rects: Vec<Rect { x: i32, y: i32, w: i32, h: i32 }> }`. The rects are merged
    per row-run and are never one big bounding box, unless more than 60 % of the window changed.
  - **Layers.** At most 3 full-size buffers (`base`, `stat`, `out`), all at widget size. **No
    1920 × 2000 buffers.**
  - Example: `cargo run -p render --release --example render_png -- <scenario> <frame> <out.png>`
    replays a golden scenario on the Rust engine and writes a PNG.

- [ ] **Step 1:** Write the tests:
  - `incremental_equals_full_repaint`: draw frames 0..60 incrementally; for each frame compare
    `pixels()` against a fresh renderer drawing just that frame (after the same static state);
    they must be identical
  - `damage_covers_every_changed_pixel`: between consecutive frames, every pixel that differs lies
    inside some damage rect
  - `damage_is_small_when_still`: at default settings with the tree still, the mean damaged area
    over 240 frames is < 35 % of the window. If it isn't, report the measured value in the test
    message; it is a budget input for Task 19.
  - `same_input_same_pixels`: two renderers on two engines give identical pixels
  - `two_renderers_one_engine`: renderer A draws frames 0..20. Renderer B then draws other frames
    with a `Ui` brush, adds an ornament and changes `snow`. A then draws frame 21, and its pixels
    equal a fresh renderer's frame 21. This is the desklet resuming after the decorator.
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement the renderer.
- [ ] **Step 4:** Run them. Expected: PASS. Then `render_png default 74 /tmp/x.png` writes a PNG.
- [ ] **Step 5: Commit** `feat(render): software renderer with dirty cells and damage`.

### Task 14: Early look check with the user (stills)

**Files:**
- Create: `tools/compare/index.html`. Base it on `scratch/compare.html`, minus the crisp column.
  - **Left:** the browser render of the JS engine at 800 px, made the way the soft side of
    `scratch/compare.html` does it.
  - **Right:** `<img>` PNGs from `render_png` for the same scenario and frames.
  - **Bottom:** both at 3× zoom, with frame buttons for 0 / 17 / 74 / 203 and a decorated and an
    undecorated scenario.
- Create: `tools/compare/make.sh`. It runs `render_png` for those frames into
  `tools/compare/out/` (gitignored).

- [ ] **Step 1:** Run `tools/compare/make.sh`. Serve the repo root with `python3 -m http.server`
  on 127.0.0.1 and open `tools/compare/index.html` in Firefox.
- [ ] **Step 2:** Ask the user to compare and sign off the look.
  - Fix any differences they point out in `atlas.rs` / `lib.rs`, rerun, and show it again.
  - This is an early check on stills. The binding sign-off is on the live widget, at the end of
    Task 15.
- [ ] **Step 3:** Stop the server you started (by its PID).
- [ ] **Step 4: Commit** `chore: look review tool (early still check)`.

### Task 15: Desklet window, animated

**Files:**
- Create: `desklet/app/Cargo.toml` (`gtk = "0.18"`, `glib`, `cairo-rs`, `engine`, `render`,
  `serde_json`, `dirs`)
- Create: `app/src/main.rs`, `app/src/desklet.rs`

**Interfaces:**
- Consumes: the hint recipe from `docs/superpowers/specs/2026-12-18-window-spike-results.md`,
  `Engine`, `Renderer`.
- Produces:
  - `struct App { engine: Rc<RefCell<Engine>>, renderer: Rc<RefCell<Renderer>>, desklet: DeskletWindow, decorator: RefCell<Option<DecoratorWindow>> }`
  - `DeskletWindow::new(app: &gtk::Application, shared: &App) -> DeskletWindow`
  - `DeskletWindow::tick(&self, fi: i64)`: draw, then `queue_draw_area` for each damage rect
  - `DeskletWindow::set_frozen(&self, frozen: bool)`
  - `fn frame_index_now() -> i64 { unix_ms / 50 }`
  - **Timer:** a one-shot `glib::timeout_add_local_once` re-armed each tick to the next 50 ms
    wall-clock boundary (+1 ms), never a fixed 50 ms repeating timer, which aliases against the
    clock and skips or repeats frames. Each tick calls `tick(frame_index_now())`. It skips the
    draw if the index hasn't changed or the desklet is frozen.
  - The `draw` handler paints `Renderer::pixels()` through a Cairo `ImageSurface::create_for_data`
    (no copy per frame if possible).
  - **Rounded corners (spec: "night sky in a rectangle with rounded corners", no transparency).**
    Call `window.shape_combine_region(Some(&region))` with a rounded-rectangle `cairo::Region`
    (radius 10 px, built from per-row spans) once, after realise.

- [ ] **Step 1:** Write the unit tests:
  - `frame_index_is_wall_clock`: two calls 120 ms apart differ by 2 or 3
  - `next_tick_delay_hits_boundary`: for `now_ms` = 1000, 1049 and 1050, the delay is 51, 2 and
    51 ms
- [ ] **Step 2:** Run `cargo test -p app`. Expected: FAIL.
- [ ] **Step 3:** Implement `main.rs`:
  - a `gtk::Application` with id `io.github.xmastree.Desklet`
  - `activate` builds the desklet
  - `command-line` / a second `activate` opens the decorator (a stub in this task)

  Then implement `desklet.rs` with the spike's hints at 800 × 833.
- [ ] **Step 4:** Run `cargo build --release -p app && ./target/release/xmas-tree`.
  - Expected: the tree animates on the desktop.
  - Re-run the Task 0 checks (a)–(f) against this window, including `cinnamon --replace` (Review
    Focus 3), and paste the results into the commit message.
- [ ] **Step 5: Look sign-off (gate, spec step 2).** Open the prototype in Firefox at 800 px next
  to the live widget and ask the user to compare them in motion: snow, twinkle, glows, star,
  spin. Fix what they point out.
  - **Do not start Task 16 until the user says the look is right.**
  - Record their sign-off in the commit message.
- [ ] **Step 6: Commit** `feat(app): animated desklet window; look signed off by user`.

### Task 16: Desklet input, menu, move, persistence, single instance

**Files:**
- Modify: `app/src/desklet.rs`
- Create: `app/src/persist.rs`

**Interfaces:**
- Produces:
  - `persist::config_path() -> PathBuf` (`~/.config/xmas-tree/tree.json`)
  - `persist::load() -> (Engine, AppPrefs, Vec<String>)`. A parse failure renames the file to
    `tree.json.bad`.
  - `persist::Saver::touch()`: debounced 1 s; also called on quit
  - `struct AppPrefs { x: Option<i32>, y: Option<i32> }`, stored in the same file as
    `{ "app": {x, y}, ...SaveFile }`
  - `fn clamp_to_monitors(x, y, w, h, monitors: &[Rect]) -> (i32, i32)`. If less than the whole
    widget is visible on some monitor, it moves the widget fully onto the nearest monitor. With no
    saved position, it places the widget on the primary monitor, right side, vertically centred.
  - Desklet input:
    - button-1 press + motion: rotate with the drag formula from the constraints; stop the spin
      first if it is on
    - `2BUTTON_PRESS`: `App::open_decorator()`
    - button-3: a `gtk::Menu` with *Decorate…*, a *Spin slowly* `CheckMenuItem`, *Move* and *Quit*
    - *Move*: the next button-1 drag calls `begin_move_drag`
  - Every state change calls `Saver::touch()`.

- [ ] **Step 1:** Write the unit tests in `persist.rs`:
  - `clamp_keeps_visible_position`
  - **Review Focus 2:** `clamp_pulls_back_offscreen_position`. Saved (3900, 200) with only
    monitor (0, 0, 1920, 1080) gives x + 800 ≤ 1920 and y + 833 ≤ 1080.
  - `clamp_two_monitors_keeps_second`: (2000, 100) with monitors [(0, 0, 1920, 1080),
    (1920, 0, 1920, 1080)] stays the same
  - `corrupt_file_is_renamed`: write `{not json`, call `load()`; `tree.json.bad` exists and the
    engine has 64 ornaments. Use a temp `XDG_CONFIG_HOME`.
  - `spin_persists`: set spin, save, load → `state.spin == true`
- [ ] **Step 2:** Write the unit test for **Review Focus 5**, `open_decorator_is_idempotent`.
  `App::open_decorator()` called 3 times leaves exactly one decorator window. Run it under
  `gtk::test_init` / `xvfb-run` if needed.
- [ ] **Step 3:** Run `cargo test -p app`. Expected: FAIL.
- [ ] **Step 4:** Implement the input handling, the menu, move mode, persistence and the saver.
- [ ] **Step 5:** Run the tests. Expected: PASS.
- [ ] **Step 6:** Manual check on the desktop:
  - Drag rotates.
  - Double-click opens the stub decorator, once.
  - Right-click shows the menu.
  - *Move* then drag moves the widget, and it is still there after a restart.
  - With spin on, restarting the app comes back spinning.
- [ ] **Step 7: Commit** `feat(app): desklet input, menu, move, persistence`.

### Task 17: Decorator window and settings controls

**Files:**
- Create: `app/src/decorator.rs`, `app/src/style.css`
- Modify: `app/src/main.rs`: `open_decorator` builds and raises the real window, and freezes the
  desklet while it is open.

**Interfaces:**
- Produces:
  - `DecoratorWindow::new(app: &App) -> DecoratorWindow`, with `present()` and a `connect_closed`
    callback that unfreezes the desklet and saves.
  - **Layout.** The tree view (Task 18) is on the left at 800 × 833. A scrollable panel about
    300 px wide is on the right, with sections in this order, mirroring `page.html`:
    - **Decorate:** ornament palette, bauble size, selection box (Colour / Remove / Done),
      *Decorate for me*, *Take all down*
    - **Tinsel & lights brushes:** Gold, Silver, Red, Custom; custom colour (`gtk::ColorButton`);
      width 1–5 with the names thin/light/full/thick/fluffy; Light string; Turn speed 0.2–2;
      *Undo strand*; *Remove painted*
    - **Turn:** a slider 0–360°, *Spin slowly*
    - **Sky:** Snowfall 0–100 %, *Auto sky events*, How often (Rare / Sometimes / Often)
    - **Lights:** Lights on, Pre-strung lights, Pattern (Mixed / Chase / Twinkle / Breathe /
      Flicker / Steady), Colours (Multicolour / Warm white / Icy blue / Gold), Brightness 20–160 %
    - **Tree:** Tidy ↔ wild 0–100, applied on release as `page.html:202` does; Pre-hung colour
      (Gold & silver / Gold / Silver / Red / Custom colour); Pre-hung tinsel; Icicles
    - **Header:** Play/Pause
  - Each control's range and default copies `page.html:84-140`.
  - **Style.** `style.css` gives a dark night-blue panel (`#0b0f1c` / `#1a2140`), rounded chips
    and buttons (8 px), and display headings. Load it with `gtk::CssProvider` for this window only.

- [ ] **Step 1:** Write the test `controls_reflect_state`:
  - Create the decorator on an engine with a non-default state: snow 0.2, messy 0.8,
    `light_mode` Chase, `tinsel_width` 4.
  - Each widget shows those values.
  - Toggling *Icicles* changes `engine.state().icicles` and marks the saver dirty.
- [ ] **Step 2:** Run it. Expected: FAIL.
- [ ] **Step 3:** Implement the decorator window.
- [ ] **Step 4:** Run it. Expected: PASS.
  - Manual check: every control changes the tree.
  - Manual check: the desklet holds still while the decorator is open, and shows the changes after
    it closes.
- [ ] **Step 5: Commit** `feat(app): decorator window with all settings`.

### Task 18: Decorator tree interactions

**Files:**
- Create: `app/src/tree_view.rs`. It ports the interaction parts of `page.html` (about
  `:230-470`): palette chips rendered from `preview_ornament`, ornament drag with ghost and
  `snap_preview`, hover and selection, select-from-tree, recolour and remove, strand painting
  while turning at *Turn speed* (`page.html:173-176`), the brush cursor via `Ui.brush`, drag to
  rotate, and `stopSpin`.

**Interfaces:**
- Consumes: the `Engine` API from Task 11, `Renderer` (a second instance sized 800 × 833 for this
  view), and the decorator's palette widgets.
- Produces:
  - `TreeView::new(app: &App, panel: &PanelHandles) -> TreeView`, a `gtk::DrawingArea`
  - `fn cell_at(x: f64, y: f64) -> (f64, f64)`, giving `col = x / 5`, `row = y / (25/3)`

- [ ] **Step 1:** Write the unit tests:
  - `cell_at_maps_corners`: (0, 0) gives (0, 0); (799.9, 833) gives about (159.98, 99.96)
  - `drop_on_tree_adds_one_ornament`: simulate a palette drop at the cell of a known anchor from
    the `decorated_yaws` fixture; the ornament count goes up by 1
  - `paint_then_undo_restores_frame`: frame 17 is identical after painting then *Undo strand*
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement the tree view.
- [ ] **Step 4:** Run them. Expected: PASS.
  - Manual check against the prototype: drag a bauble on with a snap ring; select, recolour and
    remove; paint gold tinsel while it turns; the brush cursor matches the width and colour;
    *Decorate for me*; *Take all down*; then close → the desklet shows the result → restart the app
    → the decorations are still there.
- [ ] **Step 5: Commit** `feat(app): decorator tree interactions`.

### Task 19: Install, autostart, measurement, README

**Files:**
- Create: `desklet/install.sh`
- Modify: `README.md`. Add the widget section: build, install, uninstall, where the save file
  lives, the budgets measured. Note that the card-app/MAP direction is superseded by the widget.
- Modify: `app/src/main.rs` if budgets require it.

**Interfaces:**
- Produces:
  - `install.sh`:
    - `cargo build --release`
    - copies the binary to `~/.local/bin/xmas-tree`
    - writes `~/.config/autostart/xmas-tree.desktop` (`Exec=xmas-tree`,
      `X-GNOME-Autostart-enabled=true`, `NoDisplay=true`)
    - `--uninstall` removes both files and leaves the save file

- [ ] **Step 1:** Write and run `install.sh`. Log out and in, or run `cinnamon-session-quit
  --logout` only if the user agrees. Expected: the widget appears within 1 s of the desktop.
- [ ] **Step 2:** Measure, with the desklet running alone for 120 s each:
  - **Tree still:** `pidstat -u -r -p $(pgrep xmas-tree) 1 120`.
  - **Shell and X load:** `pidstat -u -p $(pgrep -x cinnamon),$(pgrep Xorg) 1 120`, against a
    120 s baseline with the widget quit.
  - **Spin on:** repeat both.
  - **Startup:** time from launch to first draw, with a startup log line under
    `XMAS_TREE_TRACE=1`.

  Record everything in the README.
- [ ] **Step 3:** If a budget is missed, report it to the user with the numbers before tuning.
  Tuning options, from the spec:
  - smaller damage
  - compose off the main thread
  - caching composed spin views per yaw step, with the memory cost measured
- [ ] **Step 4: Commit** `feat: install script, autostart, measured budgets, README`.
