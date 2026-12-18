#!/usr/bin/env node
// Generates tools/golden_scenarios.json (the scenario list replayed by dump_golden.js and, later, by the Rust tests).
// Scenarios that need "frames inside a meteor / shower / aurora" find them from the JS engine's own skySchedule()
// and write the absolute frame indices into the JSON, so the JSON alone is self-describing. Deterministic: rerunning
// rewrites the same file. usage: node tools/make_golden_scenarios.js
'use strict';
const fs = require('fs');
const path = require('path');
const TreeXL = require('../xl/tree_xl.js');

const cp = (what, args) => ({ checkpoint: Object.assign({ what }, args || {}) });
const set = (patch) => ({ set: patch });
const r6 = (x) => Math.round(x * 1e6) / 1e6;          // decimals in the file are the truth for both engines
const range = (n) => Array.from({ length: n }, (_, i) => i);
const DEFAULT_LIGHTS = { lights: true, lightMode: 'mixed', lightColors: 'multi', brightness: 1, snow: 0.6 };

const scenarios = [];
const add = (name, opts, steps) => scenarios.push({ name, opts, steps });

// ---------------------------------------------------------------- helpers
add('helpers', {}, [cp('helpers', { seed: 20261218 })]);

// ---------------------------------------------------------------- cloud + background (messy 0.3 / 0 / 0.9)
add('cloud_m30', {}, [cp('cloud', { prefix: 40000 }), cp('background')]);
add('cloud_m0', {}, [set({ messy: 0 }), cp('cloud', { prefix: 4000 }), cp('background')]);
add('cloud_m90', {}, [set({ messy: 0.9 }), cp('cloud', { prefix: 4000 }), cp('background')]);

// ---------------------------------------------------------------- bare tree (no ornaments, no strings)
add('bare', {}, [
  { clearOrnaments: true }, set({ tinsel: false, strung: false, icicles: false }),
  cp('static', { yaw: 0 }), cp('static', { yaw: 1.1 }), cp('static', { yaw: 3.0 }),
]);

// ---------------------------------------------------------------- strings: strung / tinsel / icicles, width, pre-hung colour
{
  const steps = [set({ messy: 0.8, strung: true, tinsel: true, icicles: true })];
  for (const w of [1, 2, 3, 4, 5]) for (const ph of ['classic', 'gold', '#000000']) {
    steps.push(set({ tinselWidth: w, prehungColor: ph }), cp('static', { yaw: 0 }));
  }
  steps.push(set({ tinselWidth: 3, prehungColor: 'classic', strung: false }), cp('static', { yaw: 0.7 }));
  steps.push(set({ strung: true, tinsel: false }), cp('static', { yaw: 0.7 }));
  steps.push(set({ tinsel: true, icicles: false }), cp('static', { yaw: 0.7 }));
  add('strings', {}, steps);
  // the same steps without the 64 auto-placed ornaments: what the Rust Core can match before ornaments exist (Task 7)
  add('strings_bare', {}, [{ clearOrnaments: true }, ...steps]);
}

// ---------------------------------------------------------------- default tree
add('default', {}, [
  set({ skyEvents: false }), cp('static', { yaw: 0 }),
  ...[0, 17, 74, 203].map((i) => cp('frame', { index: i })),
]);

// ---------------------------------------------------------------- other seed / ornament count / custom ornaments
add('seed7', { seed: 7, ornaments: 20 }, [
  set({ skyEvents: false }), cp('static', { yaw: 0 }), cp('static', { yaw: 2.4 }),
  cp('frame', { index: 0 }), cp('frame', { index: 99 }),
]);
{
  const types = ['bauble', 'bell', 'star', 'flake', 'ginger', 'cane', 'heart', 'drum', 'pine'];
  const pts = [[80, 28], [66, 38], [94, 38], [58, 50], [102, 50], [80, 46], [70, 60], [90, 60], [48, 66]];
  const steps = [set({ skyEvents: false }), { clearOrnaments: true }, cp('static', { yaw: 0 })];
  types.forEach((t, k) => steps.push({ addOrnament: [{ type: t, color: k % 2 ? 'gold' : 'red', r: t === 'bauble' ? 3 : undefined }, pts[k][0], pts[k][1]] }));
  steps.push({ addOrnament: [{ type: 'bauble', r: 1, color: 'ice', band: true }, 75, 54] });
  steps.push({ addOrnament: [{ type: 'bauble', r: 2, color: 'purple', stripes: true }, 85, 54] });
  steps.push({ addOrnament: [{ type: 'bauble', r: 4, color: 'teal', dots: true }, 80, 70] });
  steps.push({ addOrnament: [{ type: 'bauble', r: 2 }, 5, 5] });        // off the tree: no anchor, no ornament
  steps.push(cp('static', { yaw: 0 }), cp('frame', { index: 17 }), cp('static', { yaw: 4.0 }));
  for (const [c, r] of pts) steps.push(cp('pick', { col: c, row: r }));
  steps.push({ autoDecorate: 12 }, cp('static', { yaw: 0 }));
  add('custom_orn', {}, steps);
}

// ---------------------------------------------------------------- decorated, many yaws; snap / pick / preview
{
  const yaws = [0, 0.8, 1.6, 2.4, 3.1, 3.9, 4.7, 5.5];
  const eng = TreeXL.create({ period: 12, fps: 20 }); eng.set({ yaw: 0 }); eng.frame(0);
  // 6 pick points per view: 4 cells that hit an ornament (spread over the tree) + 2 that miss
  const pickPtsFor = (yaw) => {
    eng.set({ yaw }); eng.frame(0);
    const hits = []; const seen = new Set();
    for (let y = 12; y < 80; y += 2) for (let x = 40; x < 120; x += 2) { const o = eng.pick(x + 0.5, y + 0.5); if (o && !seen.has(o.id)) { seen.add(o.id); hits.push([x + 0.5, y + 0.5]); } }
    const sel = [0, Math.floor(hits.length / 3), Math.floor(2 * hits.length / 3), hits.length - 1].map((k) => hits[k]);
    return [...sel, [80.4, 8.2], [10.5, 10.5]];
  };
  const pickPts = pickPtsFor(0), pickPts24 = pickPtsFor(2.4);
  const snapPts = [[80, 34], [64, 46], [96, 52], [72, 64], [88, 70], [20, 20]];     // last one is off the tree
  const steps = [set({ skyEvents: false })];
  for (const y of yaws) steps.push(set({ yaw: y }), cp('static'));
  steps.push(set({ yaw: 0 }), cp('static'));
  for (const [c, r] of pickPts) steps.push(cp('pick', { col: c, row: r }));
  for (const spec of [{ type: 'bauble', r: 2 }, { type: 'bauble', r: 1 }, { type: 'bell' }, { type: 'star' }])
    for (const [c, r] of snapPts) steps.push(cp('snap', { spec, col: c, row: r }));
  steps.push(set({ yaw: 2.4 }), cp('static'));
  for (const [c, r] of pickPts24) steps.push(cp('pick', { col: c, row: r }));
  for (const [c, r] of snapPts) steps.push(cp('snap', { spec: { type: 'ginger' }, col: c, row: r }));
  for (const t of eng.types) steps.push(cp('preview', { spec: { type: t } }), cp('preview', { spec: { type: t, color: 'blue' } }));
  for (const col of eng.colors) steps.push(cp('preview', { spec: { type: 'bauble', color: col, r: 2 } }));
  for (const r of [1, 2, 3, 4, 5]) steps.push(cp('preview', { spec: { type: 'bauble', r, color: 'gold', band: true, stripes: r % 2 === 0, dots: r % 3 === 0 } }));
  steps.push(cp('preview', { spec: { type: 'nonsense' } }), cp('preview', { spec: {} }));
  add('decorated_yaws', {}, steps);
}

// ---------------------------------------------------------------- painted strands (build.js sections 5 and 8) + brush profiles
{
  const pathA = range(24).map((k) => [80, r6(40 + k * 0.6), r6(k * 0.12)]);       // section 5 tinsel
  const pathB = range(24).map((k) => [70, r6(56 + k * 0.3), r6(k * 0.12)]);       // section 5 lights
  const pathC = range(24).map((k) => [80, r6(42 + k * 0.7), r6(k * 0.1)]);        // section 8 custom colour, width 2
  const pathD = range(24).map((k) => [r6(96 - k * 0.4), r6(30 + k * 1.1), r6(0.5 + k * 0.15)]);
  const steps = [set({ skyEvents: false }),
    { paint: { kind: 'tinsel', color: 'gold', path: pathA } },
    { paint: { kind: 'lights', path: pathB } }, set({ yaw: 0 }),
    cp('static'), cp('frame', { index: 9 }), cp('frame', { index: 33 }),
    set({ tinselColor: '#00ff88' }),
    { paint: { kind: 'tinsel', color: 'custom', width: 2, path: pathC } }, set({ yaw: 0 }),
    cp('static'), cp('frame', { index: 9 }), cp('frame', { index: 33 }),
    set({ tinselColor: '#ff0000' }), cp('frame', { index: 9 }),
    { paint: { kind: 'tinsel', color: '#ff8800', width: 5, path: pathD } }, set({ yaw: 0 }),
    cp('static'), cp('frame', { index: 9 }),
    { undoStrand: true }, cp('static'), cp('frame', { index: 9 }),
    { clearStrands: true }, cp('frame', { index: 33 }),
    { paint: { kind: 'tinsel', color: 'silver', path: [[80, 50, 0], [80, 50, 0]] } }, set({ yaw: 0 }),       // too short / duplicate points: strand dropped
    cp('frame', { index: 9 }),
    { paint: { kind: 'tinsel', color: 'red', width: 3, path: pathA } }, { paint: { kind: 'lights', path: pathB } }, set({ yaw: 0 }),
    cp('frame', { index: 9 }),
  ];
  steps.push(set({ tinselColor: '#00ff88' }), cp('brush', { kind: 'lights' }), cp('brush', { kind: 'lights', color: 'red', width: 3 }));
  for (const color of ['gold', 'silver', 'red', 'green', 'custom', '#ff8800', '#000000', '#ffffff', '#0a0', 'banana', null])
    for (const width of [1, 2, 3, 4, 5]) steps.push(cp('brush', { kind: 'tinsel', color, width }));
  steps.push(cp('brush', { kind: 'tinsel', color: 'gold' }), cp('brush', { kind: 'tinsel', color: 'gold', width: 9 }), cp('brush', { kind: 'tinsel', color: 'gold', width: 0 }));
  add('strands', {}, steps);
}

// ---------------------------------------------------------------- spin
add('spin', {}, [
  set({ spin: true, skyLoop: 240 }),
  ...[0, 9, 120, 249].map((i) => cp('frame', { index: i })),
]);

// ---------------------------------------------------------------- ui overlays
add('ui', {}, [
  cp('static'),
  cp('frame', { index: 33, ui: { selected: 4, hover: 5 } }),
  cp('frame', { index: 33, ui: { selected: 4, hover: 4 } }),
  cp('frame', { index: 33, ui: { hover: 9 } }),
  cp('frame', { index: 33, ui: { selected: 999 } }),
  cp('frame', { index: 21, ui: { brush: { col: 80.6, row: 50.2, kind: 'tinsel', color: 'red', width: 5 } } }),
  cp('frame', { index: 21, ui: { brush: { col: 60, row: 70, kind: 'lights' } } }),
  cp('frame', { index: 21, ui: { brush: { col: 3.2, row: 98.7, kind: 'tinsel', color: 'gold', width: 3 } } }),
  cp('frame', { index: 21, ui: { selected: 7, brush: { col: 100.1, row: 40.9, kind: 'tinsel', color: '#ff8800', width: 1 } } }),
  cp('frame', { index: 33 }),
]);

// ---------------------------------------------------------------- light patterns / colours / brightness / snow
{
  const steps = [set({ skyEvents: false })];
  const cfg = [];
  for (const m of ['mixed', 'chase', 'twinkle', 'pulse', 'warm', 'steady']) cfg.push({ lightMode: m });
  for (const c of ['multi', 'warm', 'ice', 'gold']) cfg.push({ lightColors: c });
  for (const b of [0.2, 1.6]) cfg.push({ brightness: b });
  for (const s of [0, 1]) cfg.push({ snow: s });
  cfg.push({ lights: false });
  for (const c of cfg) {
    steps.push(set(Object.assign({}, DEFAULT_LIGHTS, c)));
    for (const i of [0, 17, 74]) steps.push(cp('frame', { index: i }));
  }
  add('lightsnow', {}, steps);
}

// ---------------------------------------------------------------- sky events (frames chosen from the JS schedule)
const diffCells = (a, b) => { let n = 0; for (let i = 0; i < a.ch.length; i++) if (a.ch[i] !== b.ch[i] || a.fg[i] !== b.fg[i] || a.bg[i] !== b.bg[i]) n++; return n; };
const copyFrame = (fr) => ({ ch: fr.ch.slice(), fg: fr.fg.slice(), bg: fr.bg.slice() });
/** For each event type pick up to two frames of the first suitable event at/after `from` that visibly differ from sky-off. */
function pickEventFrames(T, f0, f1, offsets) {
  const ev = T.skySchedule(f0, f1), out = [];
  for (const type of ['meteor', 'shower', 'aurora']) {
    const found = [];
    for (const e of ev.filter((x) => x.type === type && x.start > f0 + 400)) {
      for (const off of offsets[type]) {
        const f = e.start + off;
        T.set({ skyEvents: true }); const a = copyFrame(T.frame(f));
        T.set({ skyEvents: false }); const b = copyFrame(T.frame(f)); T.set({ skyEvents: true });
        if (diffCells(a, b) >= 10) found.push(f);
        if (found.length >= 2) break;
      }
      if (found.length >= 2) break;
    }
    if (found.length < 2) throw new Error('no visible ' + type + ' event found');
    out.push(...found);
  }
  return out;                      // [meteor, meteor, shower, shower, aurora, aurora]
}
const OFFSETS = { meteor: [8, 14, 24, 4, 30], shower: [90, 150, 60, 200], aurora: [40, 400, 200, 700] };
{
  const T = TreeXL.create({ period: 12, fps: 20 });
  const steps = [set({ skyEvents: true })];
  for (const rate of ['rare', 'sometimes', 'often']) {
    T.set({ skyRate: rate });
    steps.push(set({ skyRate: rate }), cp('schedule', { f0: 0, f1: 200000 }));
    for (const f of pickEventFrames(T, 0, 200000, OFFSETS)) steps.push(cp('frame', { index: f }));
  }
  // manually triggered events (skyTriggers) on top of the schedule
  steps.push(set({ skyRate: 'rare', skyTriggers: [{ type: 'aurora', start: 5000, seed: 3 }, { type: 'shower', start: 6000, seed: 9 }, { type: 'meteor', start: 7000, seed: 11 }, { type: 'meteor', start: 7000.4, seed: -5 }] }));
  for (const f of [5040, 5400, 6090, 6200, 7008, 7020, 7500]) steps.push(cp('frame', { index: f }));
  steps.push(set({ skyEvents: false }), cp('frame', { index: 5400 }), cp('frame', { index: 7008 }));
  steps.push(set({ skyEvents: true, skyTriggers: [] }), cp('frame', { index: 5400, ui: { noEvents: true } }), cp('frame', { index: 5400, ui: { loop: 240, loopFrom: 5200 } }));
  add('sky', {}, steps);
}

// ---------------------------------------------------------------- production-sized frame indices (unix_ms / 50 ~ 3.6e10; |0 wraps)
{
  const BIG = 36000000000;
  const T = TreeXL.create({ period: 12, fps: 20 });
  const sched = T.skySchedule(BIG, BIG + 200000);
  if (sched.length < 300) throw new Error('unexpected bigclock schedule size ' + sched.length);
  const picks = pickEventFrames(T, BIG, BIG + 200000, OFFSETS);
  const steps = [set({ skyEvents: true, skyRate: 'rare' }), cp('schedule', { f0: BIG, f1: BIG + 200000 })];
  for (const f of picks) steps.push(cp('frame', { index: f }));
  steps.push(set({ skyEvents: false }), cp('frame', { index: BIG + 17 }), cp('frame', { index: BIG + 18 }));
  steps.push(set({ skyEvents: true, skyRate: 'often' }), cp('schedule', { f0: BIG, f1: BIG + 20000 }), cp('frame', { index: BIG + 17 }));
  add('bigclock', {}, steps);
}

const out = path.join(__dirname, 'golden_scenarios.json');
fs.writeFileSync(out, '{\n  "format": 1,\n  "scenarios": [\n' + scenarios.map((s) => '    ' + JSON.stringify(s)).join(',\n') + '\n  ]\n}\n');
console.log('wrote', out, scenarios.length, 'scenarios', scenarios.reduce((a, s) => a + s.steps.length, 0), 'steps');
