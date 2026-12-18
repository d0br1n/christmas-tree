// Build: inline tree_xl.js into page.html -> index.html, write tree_xl_plain.txt, run determinism checks.
// usage: node build.js
'use strict';
const fs = require('fs');
const path = require('path');
const dir = __dirname;
const src = fs.readFileSync(path.join(dir, 'tree_xl.js'), 'utf8');
const TreeXL = require('./tree_xl.js');

let t0 = Date.now();
const T = TreeXL.create({ period: 12, fps: 20 });
const buildMs = Date.now() - t0;
const HERO = Math.round(T.frames * 0.31);

function snap(fr) { return Buffer.concat([Buffer.from(fr.ch.buffer.slice(0)), Buffer.from(fr.fg.buffer.slice(0)), Buffer.from(fr.bg.buffer.slice(0)), Buffer.from(JSON.stringify([fr.glows, fr.sprites]))]); }
function fail(m) { console.error('FAIL: ' + m); process.exit(1); }
// 1. call-order independence + loop closure
const a1 = snap(T.frame(17)); T.frame(203); T.frame(5);
if (!snap(T.frame(17)).equals(a1)) fail('frame(17) depends on call order');
// the base animation loops every `frames`; sky events run on absolute time, so check closure with them off
T.set({ skyEvents: false }); if (!snap(T.frame(17 + T.frames)).equals(snap(T.frame(17)))) fail('frame(i) != frame(i + frames) with sky events off'); T.set({ skyEvents: true });
// 2. fresh engine, same output
const T2 = TreeXL.create({ period: 12, fps: 20 });
if (!snap(T2.frame(17)).equals(a1)) fail('build not reproducible');
// 3. state round trip: rotate + settings away and back gives identical frames
t0 = Date.now(); T.set({ yaw: 1.1 }); T.frame(3); const yawMs = Date.now() - t0;
t0 = Date.now(); T.set({ messy: 0.9 }); T.frame(3); const messyMs = Date.now() - t0;
T.set({ yaw: 0, messy: 0.3 });
if (!snap(T.frame(17)).equals(a1)) fail('state round trip changed the frame');
// 4. spin mode loops exactly
T.set({ spin: true, skyLoop: T.frames }); const s1 = snap(T.frame(9)); T.frame(100); if (!snap(T.frame(9 + T.frames)).equals(s1)) fail('spin loop'); T.set({ spin: false, skyLoop: 0 });
// 5. painted strands + ui highlight: deterministic, ui never leaks into plain frames
{
  const st = T.beginStrand('tinsel', 'gold'); const sl = T.beginStrand('lights');
  for (let k = 0; k < 24; k++) { T.set({ yaw: k * 0.12 }); T.frame(0); T.extendStrand(st, 80, 40 + k * 0.6); T.extendStrand(sl, 70, 56 + k * 0.3); }
  T.endStrand(st); T.endStrand(sl); T.set({ yaw: 0 });
  if (st.pts.length < 5 || sl.pts.length < 5) fail('strand painting added too few points ' + st.pts.length + ' ' + sl.pts.length);
  const p1 = snap(T.frame(33)); const id = T.ornaments[3].id;
  T.frame(33, { selected: id, hover: T.ornaments[4].id });
  if (!snap(T.frame(33)).equals(p1)) fail('ui highlight leaked into frame()');
  const snapS = T.snapPreview({ type: 'bauble', r: 2 }, 80, 50); if (!snapS) fail('no snap preview on the tree front');
  console.log('strands', st.pts.length, sl.pts.length, 'stats', T.stats().bulbs, T.stats().tinsel);
  T.clearStrands(); T.frame(0);
  if (!snap(T.frame(17)).equals(a1)) fail('clearing strands did not restore the frame');
}
// 6. tinsel width: default (1) is the original look; same settings -> identical frames, also on a fresh engine
{
  if (T.state.tinselWidth !== 1) fail('tinselWidth default should be 1');
  if (!snap(T.frame(17)).equals(a1)) fail('frame changed at default tinsel width');
  T.set({ tinselWidth: 4 }); const w4 = snap(T.frame(17)); const nt4 = T.stats().tinsel;
  if (w4.equals(a1)) fail('tinsel width 4 did not change the frame');
  T.frame(100); if (!snap(T.frame(17)).equals(w4)) fail('width 4 frame not deterministic');
  const T3 = TreeXL.create({ period: 12, fps: 20 }); T3.set({ tinselWidth: 4 }); if (!snap(T3.frame(17)).equals(w4)) fail('width 4 not reproducible on a fresh engine');
  T.set({ tinselWidth: 5, yaw: 1.3, messy: 0.8 }); const w5 = snap(T.frame(40)); T.frame(3); if (!snap(T.frame(40)).equals(w5)) fail('width 5 + rotation + messy not deterministic');
  T.set({ tinselWidth: 1, yaw: 0, messy: 0.3 }); if (!snap(T.frame(17)).equals(a1)) fail('width round trip changed the frame');
  const st = T.beginStrand('tinsel', 'gold', 3); if (st.width !== 3) fail('strand width not stored'); T.undoStrand();
  console.log('tinsel cells: width1', T.stats().tinsel, 'width4', nt4);
}
// 7. brush cursor: profile size per tinsel width, live colour/width, cell-aligned, never in plain frames
{
  const ROWS_W = [0, 2, 4, 5, 6, 7], TW = "~'," + "|!|;" + "|:!'" + ":'.," + "*'+`" + ".'`";
  for (let w = 1; w <= 5; w++) {
    const pr = T.brushProfile('tinsel', 'gold', w);
    if (pr.rows !== ROWS_W[w] || pr.cols !== 7) fail(`brush width ${w}: ${pr.rows}x${pr.cols}, expected ${ROWS_W[w]}x7`);
    const ys = pr.cells.map(c => c.dy), xs = pr.cells.map(c => c.dx);
    if (Math.max(...ys) - Math.min(...ys) + 1 !== pr.rows || Math.max(...xs) - Math.min(...xs) + 1 !== pr.cols) fail('brush cells do not span the reported size, width ' + w);
    if (pr.cells.some(c => !TW.includes(c.ch))) fail('brush uses a glyph tinsel never paints, width ' + w);
    if (pr.cells.filter(c => c.dy === 0).length !== 7) fail('brush core row incomplete, width ' + w);
  }
  if (T.brushProfile('tinsel', 'red', 3).cells[0].color === T.brushProfile('tinsel', 'silver', 3).cells[0].color) fail('brush colour does not follow tinsel colour');
  const lp = T.brushProfile('lights'); if (lp.rows !== 1 || !lp.glow || !lp.cells.some(c => c.ch === '●')) fail('light-string brush');
  const p0 = snap(T.frame(21)), f = T.frame(21, { brush: { col: 80.6, row: 50.2, kind: 'tinsel', color: 'red', width: 5 } });
  const pr = T.brushProfile('tinsel', 'red', 5);
  for (const c of pr.cells) { const i = (50 + c.dy) * T.cols + 80 + c.dx; if (String.fromCharCode(f.ch[i]) !== c.ch || (f.fg[i] & 0xffffff) !== c.color) fail('brush not drawn cell-aligned at the pointer'); }
  if (snap(f).equals(p0)) fail('brush changed nothing');
  if (!snap(T.frame(21)).equals(p0)) fail('brush cursor leaked into frame()');
  T.frame(21, { brush: { col: 60, row: 70, kind: 'lights' } }); if (!snap(T.frame(21)).equals(p0)) fail('light brush leaked into frame()');
  if (!snap(T.frame(17)).equals(a1)) fail('brush test changed the frame');
}
// 8. custom tinsel colours: any hex, validated, stored per strand, deterministic; extreme picks stay visible
{
  if (T.state.tinselColor !== '#4fc3ff' || T.state.prehungColor !== 'classic') fail('tinsel colour defaults');
  if (!snap(T.frame(17)).equals(a1)) fail('default frame changed');
  T.set({ tinselColor: 'banana' }); T.set({ tinselColor: '#12345' }); T.set({ prehungColor: 42 });
  if (T.state.tinselColor !== '#4fc3ff' || T.state.prehungColor !== 'classic') fail('bad colour values were not ignored');
  T.set({ tinselColor: '#A0F' }); if (T.state.tinselColor !== '#aa00ff') fail('short hex not normalised: ' + T.state.tinselColor);
  const vis = (c) => Math.max(...c) > 0.3 && 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2] >= 0.3 && c.every(x => x >= 0 && x <= 1);
  for (const h of ['#000000', '#ffffff', '#001100', '#ff00ff', '#4fc3ff']) {
    if (!vis(T.tinselRGB(h))) fail('tinsel colour not visible: ' + h + ' -> ' + T.tinselRGB(h));
    for (const w of [1, 5]) for (const c of T.brushProfile('tinsel', h, w).cells) {
      const v = [(c.color >> 16 & 255) / 255, (c.color >> 8 & 255) / 255, (c.color & 255) / 255];
      if (c.dy === 0 && 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2] < 0.22) fail('brush core too dark for ' + h);
      if (v.some(x => isNaN(x))) fail('bad brush colour for ' + h);
    }
  }
  // brush follows the custom colour live
  T.set({ tinselColor: '#ff8800' }); const bA = T.brushProfile('tinsel', 'custom', 3).cells[0].color;
  T.set({ tinselColor: '#00ff88' }); const bB = T.brushProfile('tinsel', 'custom', 3).cells[0].color;
  if (bA === bB) fail('brush did not follow the custom colour');
  // a custom strand stores its colour, renders it, and keeps it when the picker changes
  const st = T.beginStrand('tinsel', 'custom', 2); if (st.color !== '#00ff88') fail('strand did not store custom colour: ' + st.color);
  for (let k = 0; k < 24; k++) { T.set({ yaw: k * 0.1 }); T.frame(0); T.extendStrand(st, 80, 42 + k * 0.7); } T.endStrand(st); T.set({ yaw: 0 });
  const f1 = snap(T.frame(9)); const fr = T.frame(9);
  const want = T.tinselRGB('#00ff88'); let hits = 0;
  for (let i = 0; i < fr.fg.length; i++) { const c = fr.fg[i] & 0xffffff, r = (c >> 16) / 255, g = (c >> 8 & 255) / 255, b = (c & 255) / 255; if (g > 0.55 && r < 0.35 && b > 0.25 && b < 0.75) hits++; }
  if (hits < 15) fail('custom strand colour not rendered (' + hits + ' cells)');
  T.set({ tinselColor: '#ff0000' }); if (!snap(T.frame(9)).equals(f1)) fail('changing the picker recoloured an existing strand');
  T.frame(100); if (!snap(T.frame(9)).equals(f1)) fail('custom strand frame not deterministic');
  // pre-hung colour
  T.clearStrands(); T.set({ prehungColor: '#000000' }); const ph = snap(T.frame(17)); if (ph.equals(a1)) fail('pre-hung colour had no effect');
  T.frame(3); if (!snap(T.frame(17)).equals(ph)) fail('pre-hung colour not deterministic');
  const T4 = TreeXL.create({ period: 12, fps: 20 }); T4.set({ prehungColor: '#000000' }); if (!snap(T4.frame(17)).equals(ph)) fail('pre-hung colour not reproducible on a fresh engine');
  T.set({ prehungColor: 'classic', tinselColor: '#4fc3ff' }); T.clearStrands(); if (!snap(T.frame(17)).equals(a1)) fail('colour round trip changed the default frame');
  console.log('custom tinsel: strand cells', hits);
}
// 9. no ornament pop-in/out while turning: full-turn sweep at 0.01 rad, per-ornament visible cells and visibility factor.
//    Before the continuous-visibility change the default tree had a max jump of 47 cells and 298 jumps between 0 and >= 6 cells.
{
  const MAX_CELLS = 12, MAX_VIS = 0.2;
  for (const messy of [0.3, 0.8]) {
    const U = TreeXL.create({ period: 12, fps: 20 }); U.set({ messy });
    const prev = new Map(); let mc = 0, mv = 0, pops = 0, where = '';
    for (let k = 0; k <= 629; k++) for (const [id, , c, v] of U.coverage(k * 0.01)) {
      const p = prev.get(id);
      if (p) {
        const d = Math.abs(c - p[0]); if (d > mc) { mc = d; where = `#${id} ${p[0]}->${c} at yaw ${(k * 0.01).toFixed(2)}`; }
        mv = Math.max(mv, Math.abs(v - p[1])); if ((c === 0 || p[0] === 0) && d >= 6) pops++;
      }
      prev.set(id, [c, v]);
    }
    if (mc > MAX_CELLS || pops > 0 || mv > MAX_VIS) fail(`ornament pop while turning (messy ${messy}): max jump ${mc} cells (${where}), ${pops} pops, max visibility step ${mv.toFixed(3)}`);
    console.log(`turn sweep messy ${messy}: max cell jump ${mc} (${where}), max visibility step ${mv.toFixed(3)}, pops ${pops}`);
  }
  if (!snap(T.frame(17)).equals(a1)) fail('sweep test changed the frame');
}
// 10. sky events: shooting stars, star showers, aurora. Pure function of (settings, absolute frame, seed).
let skyMs = 0;
{
  const cp = (fr) => ({ ch: fr.ch.slice(), fg: fr.fg.slice(), bg: fr.bg.slice() });   // frame() reuses its buffers
  const evCells = (U, f, o) => { const a = cp(U.frame(f, o)), was = U.state.skyEvents, tr = U.state.skyTriggers; U.set({ skyEvents: false, skyTriggers: [] }); const n = diff(a, U.frame(f, o && { loop: o.loop, loopFrom: o.loopFrom })); U.set({ skyEvents: was, skyTriggers: tr }); return n; };
  const diff = (a, b) => { let n = 0; for (let i = 0; i < a.ch.length; i++) if (a.ch[i] !== b.ch[i] || a.fg[i] !== b.fg[i] || a.bg[i] !== b.bg[i]) n++; return n; };
  // a) schedule statistics over 2 virtual hours per rate (average gaps in seconds)
  const HOURS2 = T.fps * 3600 * 6;      // 6 virtual hours: enough showers/auroras for stable averages
  const want = { rare: { meteor: [28, 40], shower: [220, 420], aurora: [420, 850] },
                 sometimes: { meteor: [22, 32], shower: [100, 200], aurora: [150, 300] },
                 often: { meteor: [18, 26], shower: [45, 90], aurora: [75, 150] } };
  const gaps = {};
  const stats = [];
  for (const rate of ['rare', 'sometimes', 'often']) {
    T.set({ skyRate: rate }); const ev = T.skySchedule(0, HOURS2); const row = [rate];
    for (const type of ['meteor', 'shower', 'aurora']) {
      const st = ev.filter(e => e.type === type).map(e => e.start); if (st.length < 3) fail(`sky ${rate}: only ${st.length} ${type} events in 6 h`);
      const gap = (st[st.length - 1] - st[0]) / (st.length - 1) / T.fps, [lo, hi] = want[rate][type]; (gaps[type] = gaps[type] || []).push(gap);
      if (gap < lo || gap > hi) fail(`sky ${rate}: ${type} average gap ${gap.toFixed(1)} s outside ${lo}..${hi} s`);
      let close = 0; for (let k = 1; k < st.length; k++) if (st[k] - st[k - 1] < 3 * T.fps) close++;
      row.push(`${type} ${st.length}x avg ${gap.toFixed(0)} s` + (type === 'meteor' ? ` (${close} within 3 s)` : ''));
      if (type === 'shower') { const n = ev.filter(e => e.type === type).map(e => e.meteors); if (Math.min(...n) < 24) fail('shower with too few meteors'); }
    }
    for (let k = 1; k < ev.length; k++) if (ev[k].start < ev[k - 1].start) fail('schedule not sorted');
    if (JSON.stringify(T.skySchedule(50000, 90000)) !== JSON.stringify(ev.filter(e => e.start >= 50000 && e.start < 90000))) fail('schedule window not consistent');
    stats.push(row.join(', '));
  }
  for (const type in gaps) if (!(gaps[type][0] > gaps[type][1] * 1.15 && gaps[type][1] > gaps[type][2] * 1.15)) fail(`sky rates not distinct for ${type}: ${gaps[type].map(g => g.toFixed(0))}`);
  T.set({ skyRate: 'rare' });
  console.log('sky schedule over 6 h: ' + stats.join(' | '));
  // b) determinism: chosen absolute frames with auto events; same on a fresh engine and regardless of call order
  const ev = T.skySchedule(0, 200000);
  const aur = ev.find(e => e.type === 'aurora'), sho = ev.find(e => e.type === 'shower'), met = ev.find(e => e.type === 'meteor' && e.start > 400);
  const picks = [aur.start + 400, aur.start + 40, sho.start + 90, met.start + 8, 123457];
  const ref = picks.map(f => snap(T.frame(f)));
  picks.forEach((f, k) => { if (k < 4 && evCells(T, f) < 3) fail(`sky event missing at frame ${f}`); });
  const T3 = TreeXL.create({ period: 12, fps: 20 });
  for (const k of [3, 1, 4, 0, 2]) { T3.frame(picks[k] + 7); if (!snap(T3.frame(picks[k])).equals(ref[k])) fail(`sky frame ${picks[k]} differs on a fresh engine / call order`); }
  for (const k of [2, 0, 4]) if (!snap(T.frame(picks[k])).equals(ref[k])) fail(`sky frame ${picks[k]} depends on call order`);
  // events touch only sky cells (plus the faint aurora tint on hill/ground glyphs) and frame cost stays low
  { const st = T.static, f = cp(T.frame(picks[0])), b = cp(T.frame(picks[0] % T.frames)); T.set({ skyEvents: false }); const off = cp(T.frame(picks[0])); T.set({ skyEvents: true });
    if (diff(off, b) !== 0) fail('frame with sky events off depends on the absolute index');
    let bad = 0; for (let i = 0; i < f.ch.length; i++) if ((f.ch[i] !== off.ch[i] || f.bg[i] !== off.bg[i]) && st.layer[i] !== 0 && !(st.layer[i] === 2 || st.layer[i] === 3)) bad++;
    if (bad) fail(`aurora drew ${bad} cells outside sky/hills/ground`); }
  t0 = Date.now(); for (let i = 0; i < 100; i++) T.frame(aur.start + 300 + i); skyMs = (Date.now() - t0) / 100;
  { // old triggers cost nothing once over
    const fs = Array.from({ length: 60 }, (_, k) => 90000 + k); T.set({ skyTriggers: [] }); fs.forEach(f => T.frame(f));
    let t = Date.now(); for (let r = 0; r < 3; r++) fs.forEach(f => T.frame(f)); const none = (Date.now() - t) / 180;
    T.set({ skyTriggers: Array.from({ length: 40 }, (_, k) => ({ type: 'shower', start: 1000 + k * 50, seed: k })) });
    t = Date.now(); for (let r = 0; r < 3; r++) fs.forEach(f => T.frame(f)); const old = (Date.now() - t) / 180; T.set({ skyTriggers: [] });
    if (old > none * 1.5 + 0.3) fail(`40 expired shower triggers slow frames: ${old.toFixed(2)} vs ${none.toFixed(2)} ms`);
    console.log(`40 expired shower triggers: ${old.toFixed(2)} ms/frame vs ${none.toFixed(2)} without`);
  }
  { // star shower shape: same side for all meteors, varied angles, start points spread (no radiant / single origin)
    const MIN_SPREAD_DEG = 35, MIN_SD_X = 30, MIN_SD_Y = 7, sides = { left: 0, right: 0 };
    const mean = (a) => a.reduce((p, q) => p + q, 0) / a.length, sd = (a) => { const m = mean(a); return Math.sqrt(mean(a.map(v => (v - m) ** 2))); };
    let worstSpread = 1e9, worstX = 1e9, worstY = 1e9;
    for (let seed = 1; seed <= 60; seed++) {
      const e = T.skyEventInfo('shower', 3000, seed); sides[e.side]++;
      if (e.meteors.length < 70 || e.meteors.length > 90) fail('shower meteor count outside 70..90');
      const sgn = e.side === 'right' ? 1 : -1;
      if (e.meteors.some(m => Math.sign(m.dx) !== sgn || m.dy <= 0)) fail(`shower ${seed}: a meteor goes the other way or upward`);
      const ang = e.meteors.map(m => Math.atan2(m.dy * T.aspect, Math.abs(m.dx)) * 180 / Math.PI);
      if (Math.min(...ang) < 9 || Math.max(...ang) > 66) fail(`shower ${seed}: angle outside 10..65 deg`);
      worstSpread = Math.min(worstSpread, Math.max(...ang) - Math.min(...ang));
      worstX = Math.min(worstX, sd(e.meteors.map(m => m.x0))); worstY = Math.min(worstY, sd(e.meteors.map(m => m.y0)));
      // no shared start point: no start cell holds more than 3 meteors
      const cells = new Map(); for (const m of e.meteors) { const k = Math.floor(m.x0) + ',' + Math.floor(m.y0); cells.set(k, (cells.get(k) || 0) + 1); }
      if (Math.max(...cells.values()) > 3) fail(`shower ${seed}: meteors share a start point`);
    }
    if (worstSpread < MIN_SPREAD_DEG || worstX < MIN_SD_X || worstY < MIN_SD_Y) fail(`shower spread too small: angles ${worstSpread.toFixed(0)} deg, start sd x ${worstX.toFixed(1)} y ${worstY.toFixed(1)}`);
    if (sides.left < 15 || sides.right < 15) fail(`showers not on both sides: ${JSON.stringify(sides)}`);
    if (JSON.stringify(T.skyEventInfo('shower', 3000, 7)) !== JSON.stringify(TreeXL.create({ period: 12, fps: 20 }).skyEventInfo('shower', 3000, 7))) fail('shower parameters not reproducible');
    console.log(`showers (60 seeds): left ${sides.left} / right ${sides.right}, min angle spread ${worstSpread.toFixed(0)} deg, min start sd x ${worstX.toFixed(1)} y ${worstY.toFixed(1)}`);
  }
  // c) manual triggers are recorded and replay identically (fresh engine via set({skyTriggers}))
  T.set({ skyEvents: false });
  const t1 = T.triggerShootingStar(5000), t2 = T.triggerShower(5200, 99), t3 = T.triggerAurora(5100);
  if (!t1 || t2.seed !== 99 || T.state.skyTriggers.length !== 3) fail('triggers not recorded');
  const tf = [5010, 5290, 5100 + 300];
  const tref = tf.map(f => snap(T.frame(f)));
  tf.forEach((f, k) => { if (evCells(T, f) < 3) fail(`trigger ${k} not visible at ${f}`); });
  const T4 = TreeXL.create({ period: 12, fps: 20 }); T4.set({ skyEvents: false, skyTriggers: JSON.parse(JSON.stringify(T.state.skyTriggers)) });
  tf.forEach((f, k) => { if (!snap(T4.frame(f)).equals(tref[k])) fail(`trigger ${k} does not replay identically`); });
  T.set({ skyTriggers: [] });
  if (!snap(T.frame(5290)).equals(snap(T.frame(5290 % T.frames)))) fail('clearing triggers left something behind');
  T.set({ skyEvents: true });
  // d) loop-safe clip: skyLoop = frames; frame(i) == frame(i + L); events fade out at the clip ends; first/last frames consistent
  const L = T.frames;
  for (const from of [aur.start + 200, sho.start + 60, met.start - 20]) {
    T.set({ skyLoop: L, skyLoopFrom: from });
    const f0 = T.frame(from), fL = T.frame(from + L), fm = T.frame(from + 3 * L + 17), fm2 = T.frame(from + 17);
    if (!snap(f0).equals(snap(fL)) || !snap(fm).equals(snap(fm2))) fail(`loop clip from ${from} does not repeat`);
    // both ends of the clip: (almost) no event cells, so the loop seam is clean
    const e0 = evCells(T, from), eL = evCells(T, from + L - 1);
    if (e0 > 0 || eL > 30) fail(`loop clip from ${from}: event cells at the seam ${e0} / ${eL}`);
    // the same via frame(i, {loop, loopFrom}) with the state off
    T.set({ skyLoop: 0, skyLoopFrom: 0 });
    if (!snap(T.frame(from + 5, { loop: L, loopFrom: from })).equals(snap((T.set({ skyLoop: L, skyLoopFrom: from }), T.frame(from + 5))))) fail('frame(i, {loop}) differs from state loop');
    T.set({ skyLoop: 0, skyLoopFrom: 0 });
  }
  { // an aurora clip still shows the aurora in the middle of the loop
    T.set({ skyLoop: L, skyLoopFrom: aur.start + 200 }); const n = evCells(T, aur.start + 200 + L / 2); T.set({ skyLoop: 0, skyLoopFrom: 0 });
    if (n < 300) fail('aurora missing in the middle of a loop clip (' + n + ' cells)'); }
  // e) ui.noEvents (reduced motion) hides events; validation
  if (evCells(T, picks[0], { noEvents: true }) !== 0 || evCells(T, picks[0]) < 300) fail('noEvents still draws events');
  T.set({ skyRate: 'bogus', skyLoop: -5, skyTriggers: [{ type: 'nope', start: 1 }, { type: 'aurora', start: 'x' }] });
  if (T.state.skyRate !== 'rare' || T.state.skyLoop !== 0 || T.state.skyTriggers.length !== 0) fail('sky settings validation');
  if (!snap(T.frame(17)).equals(a1)) fail('sky tests changed the frame');
}
// timing
t0 = Date.now(); for (let i = 0; i < T.frames; i++) T.frame(i); const perFrame = (Date.now() - t0) / T.frames;
t0 = Date.now(); for (let k = 0; k < 10; k++) T.set({ yaw: k * 0.07 }), T.frame(0); const perYaw = (Date.now() - t0) / 10; T.set({ yaw: 0 });

const plain = T.toText(T.frame(HERO));
fs.writeFileSync(path.join(dir, 'tree_xl_plain.txt'), plain + '\n');

const glyphs = new Set();
for (let i = 0; i < T.frames; i += 3) { const fr = T.frame(i); for (const c of fr.ch) glyphs.add(c); }
for (const ty of T.types) for (const c of T.previewOrnament({ type: ty })) glyphs.add(c.ch.charCodeAt(0));
for (let w = 1; w <= 5; w++) for (const c of T.brushProfile('tinsel', 'gold', w).cells) glyphs.add(c.ch.charCodeAt(0));
for (const c of '|!:;\'`.,-~/\\*@✦+') glyphs.add(c.charCodeAt(0));   // sky events
const glyphStr = [...glyphs].filter(c => c > 32).map(c => String.fromCharCode(c)).join('');

const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const SEARCH = 'A large interactive Christmas tree drawn from coloured text characters on a night-sky canvas, shaded in 3D with warm lamplight and cool moonlight. ' +
  'Drag to spin the tree, drag baubles, bells, candy canes and other glyph ornaments onto its branches, and tune snowfall, light patterns and how tidy or wild the tree looks. ' +
  'Twinkling lights, tinsel, a faceted gold star, gifts and falling snow are animated.';
if (SEARCH.length > 600) fail('search meta too long ' + SEARCH.length);
const ALT = 'An animated text-art Christmas tree in a snowy night scene with a moon, twinkling lights, baubles, tinsel, a golden star and wrapped presents.';

let html = fs.readFileSync(path.join(dir, 'page.html'), 'utf8');
html = html.replace('__SEARCH__', esc(SEARCH)).replace('__ALT__', esc(ALT))
  .replace('__RATIO__', (T.cols * 12 / (T.rows * 20)).toFixed(4))
  .replace(/__COLS__/g, T.cols).replace(/__ROWS__/g, T.rows)
  .replace('__PLAIN__', esc(plain))
  .replace('__GLYPHS__', glyphStr.replace(/\\/g, '\\\\').replace(/'/g, "\\'"));
if (/<\/script/i.test(src)) fail('source contains </script');
html = html.replace('/*TREE_XL_JS*/', () => src);
fs.writeFileSync(path.join(dir, 'index.html'), html);
console.log(`ok: create ${buildMs} ms, new yaw ${yawMs} ms (avg ${perYaw.toFixed(1)} ms), messy rebuild ${messyMs} ms, frame ${perFrame.toFixed(2)} ms (aurora ${skyMs.toFixed(2)} ms), html ${html.length} bytes, glyphs ${glyphStr.length}`, T.stats());
