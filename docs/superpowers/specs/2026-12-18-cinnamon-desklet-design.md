# Christmas tree desklet for Linux Cinnamon: design

Date: 2026-12-18. Status: draft for approval. Builder check done.

## Intent

Turn the XL glyph tree (`xl/`, the web prototype) into a small desktop widget that lives on the
user's Cinnamon desktop. It should be cute, always animating, and decoratable, and use very little
CPU and memory. Cinnamon on Linux comes first. Ports to other desktops and operating systems come
later, so the core must not be tied to Cinnamon.

The web prototype stays as it is. It is the visual reference and the behavioural oracle for the port.

## What the user decided

- **Desklet mode (always on).** The XL tree sits on the desktop and animates all the time at normal
  speed: snow, lights, glints and random sky events. There is no slow idle mode. The user can rotate
  the tree right on the desktop by dragging it.
- **Decorator.** Double-clicking the tree opens the decorating interface.
- **Features.** Keep every feature of the prototype except the manual "Shooting star now",
  "Star shower now" and "Aurora now" buttons. In particular: tidy ↔ wild, pre-strung lights,
  pre-hung tinsel and "Decorate for me".
- **Size.** The XL tree at full detail, about 800 × 830 px on the user's 1920 × 1080 screen.
  A size setting comes later.
- **Technology.** A separate native program written in **Rust with GTK3** (approach C, below).
- **Version control.** Work happens in a git repository at the project root, created on 2026-12-18.

## Goals

1. Show the same tree the prototype shows, frame for frame, as a desktop widget.
2. Run all day without the user noticing it in CPU, memory or battery.
3. Keep the engine portable: a pure Rust library with no GTK or Cinnamon in it.

## Non-goals (v1)

- GIF export. *My call:* the engine stays deterministic, so it can be added later.
- A size setting (the user deferred it).
- Wayland, other desktops, Windows and macOS. Cinnamon here runs on X11.
- Touch input.
- The "Christmas-card app / MAP seminar" direction in `README.md`. The user's goal is now the
  widget. *My call:* the README gets updated to say so.

## Anti-goals (a failure even if it works)

- It makes the desktop stutter, or shows up as a noticeable CPU or memory user.
- It looks different from the prototype: a squashed tree, wrong colours, characters noticeably
  softer or harsher than the browser version.
- Decorations are lost on logout or reboot.
- It takes over the taskbar, alt-tab or Show Desktop like a normal app window.

## Approaches considered

| | Approach | Trade-off | Verdict |
|---|---|---|---|
| A | A true Cinnamon desklet in JavaScript (CJS + St/Clutter), with the engine running inside the Cinnamon process | Almost no porting. But every frame is computed and drawn on the desktop shell's main thread: drawing 16,000 glyph cells at 20 fps risks desktop-wide stutter, a bug can freeze or crash Cinnamon, St has no colour picker and only basic sliders, and the result is Cinnamon-only | Rejected |
| B | A separate cjs + GTK program reusing `tree_xl.js` unchanged | Fastest to build and isolated from the shell. But the JS runtime costs an estimated 60–100 MB resident, and the spin costs ~12 ms per frame | Rejected |
| C | A separate Rust + GTK3 program, with the engine ported to Rust and checked against the JS engine | Most upfront work, and Rust isn't installed yet. Estimated 15–30 MB resident, a much cheaper spin, GTK3 libraries already shared with Cinnamon, and a native path to other platforms later | **Chosen by the user** |

## The current prototype (what gets ported)

- `xl/tree_xl.js` (1,932 lines):
  - `create()` is the engine. Its output is a pure function of (settings, decorations, frame
    index), built on a seeded RNG and an integer `hash`.
  - Grid is 160 × 100 cells. Cell aspect `ASP = 5/3`. Base loop is 240 frames (12 s at 20 fps).
    Sky events run on absolute frame time.
  - `frame(i, ui)` returns `ch`/`fg`/`bg` cell arrays, a `touched` list of animated cells, `glows`
    (additive radial blooms) and `sprites` (off-grid glyphs, some with `shape`).
  - `createRenderer()` paints a cached static layer and repaints only the touched cells, then the
    glows and sprites.
- `xl/page.html` (479 lines) is the UI: about 300 lines of pointer handling for ornament drag with
  ghost and snap outline, selection, strand painting while the tree turns, the brush cursor and drag
  rotation, plus the control panel.
- `xl/build.js` holds the determinism tests (call-order independence, loop closure, state round
  trips, strand, brush and colour rules, the ornament pop-in sweep, sky statistics). They are the
  spec for the Rust engine's behaviour.
- **Measured in Node:**
  - building the tree: ~550 ms
  - a frame with the tree still: ~0.7 ms
  - a frame while spinning: ~12 ms (re-projecting ~170k samples)

## Architecture

One process, written in Rust, in a Cargo workspace at `desklet/`:

- **`engine`** (library, no GUI dependencies). A port of `create()` plus its state API: `set`,
  `frame`, ornaments, strands, `autoDecorate`, `pick`, `snapPreview`, `brushProfile`,
  `previewOrnament`, sky events and `stats`. It also reads and writes the save file (serde).
- **`render`** (library). Turns a frame into pixels in an ARGB buffer:
  - Rasterise each glyph once into an alpha-mask atlas keyed by (char, bold, scale), then tint the
    masks per cell.
  - Keep a cached static layer, and repaint only the touched cells plus the glow and sprite regions
    each frame.
  - Implement additive glows and sprites in software.
  - Report which areas of the screen changed, so only those get sent to the window.
- **`app`** (binary, `gtk-rs` for GTK3). The desklet window, the decorator window, input handling,
  timers, persistence and autostart.

**One engine instance, one timer.** The animation uses a 20 fps timer on GTK's main loop. Frame
index = elapsed time × 20, counting up forever, so sky events never repeat. That matches the
prototype's `loop()`.

**Threading is the builder's call.** It can stay single-threaded if the budgets hold. Moving
`compose` (the spin and settings rebuilds) to a worker thread is acceptable.

### Desklet window

- **Size.** Undecorated, 800 × 833 px: cell 5 × 8⅓ px, which keeps `ASP = 5/3` so the tree isn't
  squashed. The builder picks how to handle the fractional row height, for example rows alternating
  8 and 9 px, or rendering at 6 × 10 and scaling down if that looks better. The user approved
  roughly 800 × 800, and the tree must stay undistorted.
- **Desktop behaviour it must have:**
  - sits below normal windows and above the desktop icons
  - stays visible on all workspaces
  - does not appear in the taskbar or alt-tab
  - survives Show Desktop (Super+D)
  - still receives clicks, drags and double-clicks
  - keeps working after a Cinnamon restart (`cinnamon --replace`)
- **Shape.** The scene is the prototype's night sky in a rectangle with rounded corners. *My call:*
  no transparency in v1. The scene has a full sky background, as in the prototype.
- **Input:**
  - Drag rotates the tree. Horizontal motion maps to yaw, with the same feel as the prototype's
    drag rotation.
  - Double-click opens the decorator.
  - Right-click opens a small menu: *Decorate…*, *Spin slowly* (toggle), *Move*, *Quit*. *My call:*
    because a drag rotates, moving the widget needs its own mode. After *Move*, the next drag moves
    the window. The position is saved.
- **No UI overlays.** The desklet never shows selection rings, brush cursors or snap outlines. It
  draws plain frames only.
- **Dragging while spinning.** *My call:* a drag turns off *Spin slowly*, as the prototype's
  `stopSpin` does.
- **Two monitors.** This laptop has two 1920 × 1080 outputs. *My call:* on first run the desklet
  appears on the primary monitor. A saved position that falls off-screen, for example after a
  monitor is unplugged, is pulled back onto a visible monitor.
- **Frame clock.** *My call:* the frame index starts from the wall clock (time since a fixed epoch,
  × 20), not from 0. The random sky events then don't replay the same sequence after every login.

### Decorator window

- **Layout.** A normal GTK3 window (title bar, taskbar entry) holding its own view of the same tree
  plus the control panel. Ornaments are dragged from the panel onto the tree inside the same window,
  exactly as in the prototype, so no cross-window drag-and-drop is needed. *My call:* the cute look
  is a dark night-blue panel styled with GTK CSS, with rounded chips and the prototype's colours.
- **The desklet while it's open.** *My call:* the desklet holds its last frame and doesn't animate,
  so frames aren't rendered twice. On close, the desklet resumes animating, showing every change.
- **Controls.** Every prototype control except the three sky "now" buttons:

| Prototype control | v1 |
|---|---|
| Ornament palette (bauble, bell, star, flake, ginger, cane, heart, drum, pine), drag onto the tree | Keep |
| Bauble size slider | Keep |
| Select ornament → Colour, Remove, Done | Keep |
| Decorate for me / Take all down | Keep |
| Tinsel brushes gold / silver / red / custom, Custom colour picker, Tinsel width 1–5 | Keep |
| Light string brush, Turn speed (while painting), Undo strand, Remove painted | Keep |
| Turn slider, Spin slowly | Keep (drag also rotates) |
| Snowfall | Keep |
| Lights on, Pre-strung lights, Pattern, Colours, Brightness | Keep |
| Tidy ↔ wild, Pre-hung colour, Pre-hung tinsel, Icicles | Keep |
| Auto sky events toggle, How often | Keep. *My call:* the user said "except the triggers", read as "random sky events stay, only the manual buttons go" |
| Shooting star now / Star shower now / Aurora now | **Drop** |
| Play / Pause | Keep in the decorator. *My call:* pausing is a feature and saves CPU. The default is playing, and pause is not saved, so the desklet always starts animated |
| Frame counter | Drop (debug display) |

- **Interaction behaviours to port** from `page.html`:
  - ghost and snap outline while dragging an ornament
  - hover and selection highlight
  - strand painting while the tree turns under the cursor at *Turn speed*
  - brush cursor matching the width and colour
  - drag to rotate

### Persistence

- **What and where.** All settings, ornaments and painted strands are saved to
  `~/.config/<app-id>/tree.json` (XDG). The app ID is the builder's choice.
- **When.** Written on each change, debounced to about 1 s, and on quit.
- **Positions.** Ornament anchors and strand points are stored in tree-local space, which is how the
  engine already holds them.
- **Window.** The desklet position is saved too.
- **Spin.** The *Spin slowly* on/off state is saved, whether it was set from the right-click menu or
  from the decorator, and restored at login (the user asked for this). The default before anything
  is saved is off.
- **Format.** The file has a `version` field. If a file can't be read, it is renamed to
  `tree.json.bad` and the app starts with the default tree.

### Autostart and install

- **Autostart.** `~/.config/autostart/<app-id>.desktop` starts it at login. Only one instance runs:
  a second launch tells the first to open the decorator, and then exits.
- **Install.** An install script copies the binary to `~/.local/bin` and writes the autostart entry.
  No root is needed after the build dependencies are in place.

### Font

- **The problem.** The prototype was approved with **JetBrains Mono** (a web font), and `ASP = 5/3`
  assumes its 0.6 em advance. It is not installed on this machine; DejaVu Sans Mono is.
- **The decision.** Bundle JetBrains Mono Regular and Bold (SIL OFL 1.1, so redistribution is fine)
  inside the binary, and rasterise from it.
- **Missing glyphs.** For characters JetBrains Mono lacks, fall back to DejaVu Sans Mono, which
  covers all the engine's non-ASCII glyphs: `● ✦ ∞ ¦ · — °`. The builder should check each glyph
  the engine can emit against the bundled font.

## Look: soft, like the browser (decided by the user)

**The comparison.** The prototype draws the tree on a 1920 × 2000 canvas (12 × 20 px cells), and
the browser shrinks it to about 800 px wide. That shrink is what gives the tree its smooth, slightly
glowy look. On 2026-12-18 the user compared it side by side with a native ~8 px render (the
throwaway page `scratch/compare.html`, not committed). They found the two nearly identical and the
native one slightly worse, so **the soft look is the target**.

**Reference image.** A browser render of `xl/index.html` with the tree canvas 800 px wide. That is
how the page `scratch/compare.html` produced its left side.

**How the builder gets there:**
- *My call:* rasterise each glyph at the prototype's size (12 × 20 cell, font 0.96 × cell height,
  JetBrains Mono, centred the way the canvas renderer centres it), then area-downscale it into a
  pre-shrunk atlas at the widget's cell size.
- Do the same for sprites at their scales.
- Draw glows as smooth radial gradients directly at widget resolution.
- This reproduces the look without holding full-size 1920 × 2000 layers in memory, which would break
  the RSS budget.
- Handling fractional cell positions (for example a few sub-pixel variants per glyph) is the
  builder's call.

**Sign-off.** The step 2 look review compares the Rust desklet against this reference, side by
side, and the user signs it off.

## Port correctness: how "same tree" is checked

**Golden fixtures.** A Node script (`tools/dump_golden.js`) runs the JS engine and writes binary
fixtures for a fixed set of scenarios:
- the default tree at several frames
- a spin loop
- `messy` 0 / 0.3 / 0.9
- each setting changed
- auto-decorated
- painted strands
- each sky event type
- `brushProfile` and `previewOrnament` outputs

Each fixture holds `ch`, `fg`, `bg`, `touched`, glows and sprites. Fixtures are committed. Rust tests
compare against them.

**Pass criteria:**
- **Exact for all integer and RNG logic:** `hash`, `rng` (Mulberry32 with `Math.imul` and `>>>`),
  `pack`, `Math.round` tie behaviour (rounds half up, unlike Rust's `round`), `|0` and `>>>`
  truncation, values stored through `Float32Array` (round to f32 at the same points), and stable
  sort order (JS `sort` is stable, and so is Rust's `sort_by`).
- **Target bit-exact for floating-point output.** Use the `libm` crate (an fdlibm lineage, like
  V8's `ieee754`) for `sin`, `cos`, `exp`, `pow`, `atan2` and `acos`, and port V8's `Math.hypot`
  algorithm rather than calling a library `hypot`.
- **If bit-exact proves impractical for some function**, the acceptance budget per fixture frame
  is:
  - at most 0.2 % of cells differing (32 of 16,000)
  - no ornament, bulb or strand cell missing or added
  - colour differences of at most 2/255 per channel
  - a side-by-side diff image written for each failing frame, so a person can look at it
- **Behaviour tests.** The behavioural tests in `xl/build.js` are re-expressed as Rust tests
  against the Rust engine.

## Performance budgets (targets to measure, not promises)

Measured on this laptop with `pidstat` / `ps`, release build. *My call:* the CPU targets count the
desklet process **plus the extra load it puts on the `cinnamon` and `Xorg` processes**, measured
against a baseline with the desklet off. Muffin composites on the shell's main thread, and a
desktop that stutters is an anti-goal. Snow falls across the whole sky, so the changed area can
approach the full window every frame. Tight dirty regions, sent to X as a list of small
rectangles rather than one bounding box, are therefore a requirement, not an optimisation.

*Note, 2026-12-20: the measurement overrode this.* Through MIT-SHM, still tree, on AC (total = widget + extra Xorg
+ extra cinnamon): one bounding box 7.6 %, 14 bands 8.3 %, about 630 tiles 15 %. On this Xorg/Muffin setup the
display cost follows the number of rectangles, not their area, so the widget sends one bounding box. The
rectangle-list modes remain available through `XMAS_DAMAGE=tiles|bands:H:G`.

| Situation | Target |
|---|---|
| Animating, tree still, 20 fps | ≤ 3 % of one core on average |
| *Spin slowly* on | ≤ 10 % of one core |
| Resident memory (RSS, desklet process) | ≤ 40 MB |
| Login to first frame | ≤ 1 s |
| Decorator open | No budget, but it must stay smooth while painting |

*Note, 2026-12-20: the user accepted about 8 % of one core for the still tree at 20 fps* (measured 7.6 to 8 %
on AC), above the 3 % target in the table. They compared 20 with 10 updates per second and chose 20.

If the spin target is missed, the builder may cache composed views per yaw step (the spin loop is
exactly periodic), but must report the memory cost against the RSS target.

## Build prerequisites (the user installs these; nothing is installed before approval)

- Rust toolchain via `rustup` (not installed).
- GTK3, Cairo and Pango development headers: `sudo apt install libgtk-3-dev`. The runtime GTK 3.24
  is present, but the `.pc` files are not.
- Node is already present. It is needed only for `tools/dump_golden.js`.

## Order of work

0. **Window-behaviour spike (throwaway).** Before any port work, prove that a GTK3 window on this
   Cinnamon 6.6 / X11 setup meets the desklet behaviour list above. Candidates, in order:
   1. `GDK_WINDOW_TYPE_HINT_DESKTOP`
   2. a normal undecorated window with keep-below, skip-taskbar, skip-pager and sticky
   3. `DOCK`

   Record which properties each one passes. *Fallback if none passes everything:* option 2, while
   accepting and documenting that Show Desktop hides the widget. If that fallback is needed, it is
   reported to the user before continuing. Python `gi` with GTK 3.24 is available for a quick check
   without Rust.
1. Golden fixture dump, then the engine port with fixture and behaviour tests.
2. Renderer, plus a desklet window that animates the default tree. **Look review:** the user
   compares it side by side with the prototype and signs off the look before the decorator is
   built on top of the renderer.
3. Desklet input (rotate, double-click, menu, move), persistence, autostart and single instance.
4. Decorator window with all the kept controls and interactions.
5. Measure against the budgets, tune, write the install script, update the README.

## Left to the builder

- Crate names, the app ID, internal module layout, and the exact pixel rasterisation approach.
- How to handle fractional row height (see Desklet window), within "undistorted and matching the
  soft reference".
- Single- or multi-threaded compose.
- Decorator layout details within "the prototype's panel, styled cute and dark".
