# Christmas tree (ASCII / glyph art)

Prototype for a Christmas-card app: a tree drawn entirely from text glyphs, decorated by dragging
tinsel, lights and ornaments onto it, to be saved and shared as a GIF. Prototype is a web page;
the final app's platform/language is still open (depends on what the MAP seminar requires).


## Layout
- `xl/`    160x100 animated, interactive tree
  - `tree_xl.js`  engine + generator (pure function of settings + frame index, seeded RNG)
  - `page.html`   page template; `build.js` inlines the engine into `index.html`, runs the tests, writes `tree_xl_plain.txt`
  - `index.html`  the built single-file page (this is what is published)
  - Build: `cd xl && node build.js` (about 35 s, mostly the ornament-sweep and sky-statistics tests)
- `small/` 70x49 first version: `python3 build_html.py` (imports `tree2.py`, writes `tree.html`)

## Decisions to keep
- Everything is a character grid with glyphs on top. Coloured cell fills behind glyphs are wanted (the user
  preferred them). The smooth shaded sphere behind baubles was tried and rejected; do not bring it back.
- Animation is a pure function of the frame index (no call history) so the same frames can be exported to a GIF.
  Base loop 240 frames (12 s at 20 fps). Sky events use the absolute frame; loop-safe clips via
  `tree.frame(i, {loop: 240, loopFrom: A})`.
- UI overlays (selection ring, snap outline, tinsel brush cursor) never appear in plain `frame(i)` / `draw(i)`.

## Features in xl/
Spin the tree, drag ornaments (baubles, bells, candy canes, stars, gingerbread, ...), select / recolour /
remove, paint tinsel and light strings while the tree turns, tinsel width 1-5, any tinsel colour (picker),
tidy-to-wild slider, snow / lights / colour scheme controls, brush cursor matching tinsel width and colour,
smooth ornament fade while spinning, sky events: random shooting stars, rare star shower (same side,
varied angles, scattered starts) and rare aurora, with "now" buttons.

## Tuning
Sky rates and shower density: constants at the top of the sky section in `tree_xl.js`
(`SKY_RATES`, `SHOWER_METEORS`, `SHOWER_FRAMES`, `SHOWER_EVEN`).
Default (Rare) average gaps: shooting star ~32 s, shower ~4.5 min, aurora ~10 min.

## Page API (`window.tree`)
`frame`, `draw`, `toText`, `set`, `state`, `addOrnament`, `play`, `pause`, `seek`, `triggerShootingStar`,
`triggerShower`, `triggerAurora`, `engine` (pick, strands, snapPreview, skySchedule, skyEventInfo, ...).

## Not done / known gaps
- GIF export itself (the API is ready for it).
- Real touch / phone testing, painted strands do not follow the tidy-to-wild slider,
  ornaments do not swing, rotation is about 12-15 fps while dragging in a headless browser.
- Ornaments deep in the foliage now only show as faint glimpses from the side (the price of removing pop-in).
