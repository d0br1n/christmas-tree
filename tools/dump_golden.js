#!/usr/bin/env node
/* dump_golden.js — replay tools/golden_scenarios.json on the JS engine (xl/tree_xl.js) and write the golden
 * fixtures the Rust port is checked against: desklet/engine/tests/golden/<scenario>.json.gz (+ NODE_VERSION).
 *
 * usage:  node tools/dump_golden.js            (from anywhere; paths are relative to this file)
 * output is deterministic: no timestamps, fixed key order, gzip level 9 (Node writes mtime = 0), so two runs
 * give byte-identical files. tools/make_golden_scenarios.js generates the scenario file.
 *
 * ================================================================== SCENARIO FILE  (tools/golden_scenarios.json)
 *   { "format": 1, "scenarios": [ { "name": str, "opts": {seed?, ornaments?}, "steps": [ op ... ] } ] }
 * The engine is created as  create({ period: 12, fps: 20, ...opts })  (default seed 2026, default 64 ornaments:
 * create() auto-decorates). A scenario is replayed from a FRESH engine; ops run strictly in order on the one engine.
 * Decimals in the file are the truth for both engines (JS reads them with JSON.parse: correctly rounded doubles).
 * A Rust loader must parse them correctly rounded too (serde_json feature "float_roundtrip").
 *
 * ops (exactly one key per op object):
 *   {"set": {..}}                T.set(patch)                    (patch values go through the engine's own validation)
 *   {"autoDecorate": n}          T.autoDecorate(n)               (note: JS does `n || 64`, so n = 0 means 64)
 *   {"clearOrnaments": true}     T.clearOrnaments()
 *   {"clearStrands": true}       T.clearStrands()
 *   {"addOrnament": [spec, col, row]}   T.addOrnament(spec, col, row)   (result ignored; null when there is no anchor)
 *   {"paint": {"kind": "tinsel"|"lights", "color"?, "width"?, "path": [[col, row, yaw], ..]}}
 *        st = T.beginStrand(kind, color, width); for each [col,row,yaw]: T.set({yaw}); T.frame(0); T.extendStrand(st,col,row);
 *        T.endStrand(st).   The yaw stays at the last point's yaw afterwards (scenarios follow with {"set":{"yaw":0}}).
 *        color / width may be absent or null (JS then uses its defaults).
 *   {"undoStrand": true}         T.undoStrand()
 *   {"checkpoint": {"what": W, ...args}}   record one output, see below
 *
 * ================================================================== FIXTURE FILE  (golden/<scenario>.json.gz)
 *   gunzip -> JSON  { "checkpoints": [ { "what": W, "args": {..}, "data": {..} } ] }   in the order of the checkpoint ops.
 *   "args" is the checkpoint object without "what" (it is echoed so a fixture is self-describing).
 *
 * Encodings
 *   typed array   base64 of the little-endian bytes. Key names fix the element type:
 *                 ch: u16 | fg: u32 | bg: i32 | layer: u8 | touched: i32 | cloud arrays: f32 (CK, CM: u8) | grids see "background".
 *   f64 hex       (helpers fixtures only) the IEEE-754 binary64 bit pattern as 16 lowercase hex digits (big-endian digit
 *                 order: 1.0 -> "3ff0000000000000"). Every NaN is written canonically as "7ff8000000000000": compare NaN
 *                 results by "both are NaN". -0 keeps its sign bit ("8000000000000000"). Rust: f64::from_bits(u64::from_str_radix(s,16)).
 *   f64 base64    base64 of little-endian f64 bytes (used for the tier table).
 *   plain JSON    numbers/strings/arrays exactly as JSON.stringify gives them (glows, sprites, snap/brush/preview/schedule).
 *                 JS prints the shortest repr that round-trips, so these doubles are exact if parsed correctly rounded.
 *                 (This script throws if any NaN/Infinity would end up in one of them: JSON would turn it into null.)
 *
 * Checkpoints  (W = what; args after the name)
 *   "static"  args {yaw?}          if yaw is given: T.set({yaw}). Then T.frame(0) (forces the compose; result unused) and read
 *                                  T.static -> data {ch, fg, bg, layer}  (160*100 cells each, row-major, index = y*160+x).
 *   "frame"   args {index, ui?}    fr = T.frame(index, ui)  (ui: {selected?, hover?, brush?, noEvents?, loop?, loopFrom?}; ids are ornament ids)
 *                                  -> data {ch, fg, bg, touched, glows, sprites, index, t, version, yaw}
 *                                  ch/fg/bg = full 16000-cell grids, touched = the first fr.touched.length indices (i32, in the engine's
 *                                  order: compare as a set), glows = [[x,y,r,R,G,B,a]..], sprites = [{..}], index/t/yaw as JS numbers
 *                                  (plain JSON). `version` is the engine's compose counter: informational, do NOT compare.
 *                                  Frames are stateless in (state, index) except ornament/strand/compose history, so replay the ops first.
 *   "cloud"   args {prefix}        the tree cloud as it is at this point (no compose is forced) ->
 *                                  data {ns, tiers, crc32, stride, sample, prefix, arrays}
 *                                    ns       number of samples (JS NS)
 *                                    tiers    f64 base64: for every tier 7 values [k, yA, drop, yR, Rr, nB, off]
 *                                    crc32    { name: u32 } IEEE CRC-32 (the one gzip uses) of the little-endian bytes of the first ns elements,
 *                                             for each of the 16 arrays in this order: CXs CYs CZs CNX CNY CNZ CS CH CTONE CW CPHI CSX CSY CSZ (f32) CK CM (u8).
 *                                             THIS is the bitwise check of the whole cloud (a full cloud is ~8 MB per scenario: too big to store 3x).
 *                                    stride   61; sample = { name: base64 } of elements 0, 61, 122, .. (for locating a first mismatch)
 *                                    prefix   min(args.prefix, ns); arrays = { name: base64 } of the first `prefix` elements of each array
 *                                             (cloud_m30 keeps 40000 for debugging, the others 4000).
 *   "background" (no args)         the once-built background grids and the key-light shadow map as they are at this point (no compose forced)
 *                                  -> data {bch: u16, bfg: u32, bbg: i32, blayer: u8, bzb: f32, bLIT: f32, smap: f32 (640*640)}  all base64.
 *                                  Note create() builds this from the default messy=0.3 cloud and never rebuilds it, so a later
 *                                  set({messy}) does not change these; smap is whatever the last splat left (init splat at yaw 0, unless a compose ran).
 *   "brush"   args {kind, color?, width?}   data = T.brushProfile(kind, color, width)   (plain JSON: {kind, cells:[{dx,dy,ch,color,bold}], rows, cols, top, glow?})
 *                                  ('lights' depends on how many strands were begun so far, and 'custom' on state.tinselColor.)
 *   "preview" args {spec}          data = T.previewOrnament(spec)   ([{dx,dy,ch,color,bg}])
 *   "snap"    args {spec, col, row}   data = T.snapPreview(spec, col, row)   (array of shapes, or null)
 *   "pick"    args {col, row}      data {id}  (id of T.pick(col,row), null when nothing is hit). pick reads the ownership of the LAST
 *                                  compose, exactly like the engine: scenarios call static/frame first.
 *   "schedule" args {f0, f1}       data = T.skySchedule(f0, f1)   (array of {type, start, dur?, meteors?}, all integers; f0/f1 may be ~3.6e10)
 *   "helpers" args {seed}          data = pure-function vectors from the engine's private helpers (see helpersData() below). All doubles are
 *                                  f64 hex; ints are plain JSON ints; colours/booleans/strings plain JSON. Sections:
 *     hash      [ {in:[a,b,c,d] f64 hex, out: f64 hex} ]                          hash(a,b,c,d)
 *     rng       [ {seed: f64 hex, out: [f64 hex x100]} ]                          first 100 outputs of rng(seed)
 *     pack      [ {in:[r,g,b] f64 hex, out: int} ]   unpack [ {in: int, out:[r,g,b] f64 hex} ]
 *     round     [ {in: f64 hex, out: f64 hex} ]                                   Math.round
 *     floorceil [ {in, floor, ceil} ]   maxmin [ {a, b, max, min} ]               f64 hex (NaN / -0 cases included)
 *     toint     [ {in: f64 hex, i32: int, u32: int} ]                             v|0, v>>>0
 *     imul      [ {a: i32, b: i32, out: i32} ]   shift [ {a: i32, n: int, shl, shr, ushr} ]   (JS masks the count with & 31)
 *     sin cos exp acos sqrt  [ {in: f64 hex, out: f64 hex} ]
 *     pow atan2              [ {a, b, out} ]       hypot2 [ {a, b, out} ]   hypot3 [ {a, b, c, out} ]
 *     clamp [ {x,a,b,out} ]  smooth [ {a,b,x,out} ]  mix [ {a,b,t,out} ]  mix3 [ {a:[3],b:[3],t,out:[3]} ]  norm3 [ {in:[3], out:[3]} ]
 *     tone1 [ {in,out} ]  tone [ {in:[3], out:[3]} ]  lum [ {in:[3], out} ]
 *     hex       [ {in: "#rrggbb", out:[3]} ]
 *     palette   [ {P: [[pos f64 hex, "#rrggbb"], ..], v: f64 hex, out:[3]} ]      (P entries are converted with hex() before the call)
 *     normHex   [ {in: any JSON value, out: string|null} ]
 *     tinselBase [ {in: "#rrggbb", out:[3]} ]
 *     tinselRGB [ {tinselColor: "#rrggbb" (state.tinselColor), color: any JSON value, out:[3]} ]
 */
'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const zlib = require('zlib');
const TreeXL = require('../xl/tree_xl.js');

if (os.endianness() !== 'LE') throw new Error('little-endian host required');

const ROOT = path.join(__dirname, '..');
const SCEN = path.join(__dirname, 'golden_scenarios.json');
const OUT = path.join(ROOT, 'desklet', 'engine', 'tests', 'golden');

// ------------------------------------------------------------------ encoders
const b64 = (ta) => Buffer.from(ta.buffer, ta.byteOffset, ta.byteLength).toString('base64');
const f64buf = new Float64Array(1), u32buf = new Uint32Array(f64buf.buffer);
const h8 = (x) => x.toString(16).padStart(8, '0');
function fx(x) {                                      // f64 -> 16 hex digits
  if (x !== x) return '7ff8000000000000';
  f64buf[0] = x; return h8(u32buf[1]) + h8(u32buf[0]);
}
const fxs = (a) => Array.from(a, fx);
function checkJSON(v, where) {                         // plain-JSON payloads must not hold NaN/Infinity (they would become null)
  if (typeof v === 'number') { if (!Number.isFinite(v)) throw new Error('non-finite number in ' + where); }
  else if (v && typeof v === 'object') for (const k of Object.keys(v)) checkJSON(v[k], where);
  return v;
}
const plain = (v, where) => JSON.parse(JSON.stringify(checkJSON(v, where)));   // drops undefined keys like the real JSON would

// ------------------------------------------------------------------ checkpoints
const CLOUD_NAMES = ['CXs', 'CYs', 'CZs', 'CNX', 'CNY', 'CNZ', 'CS', 'CH', 'CTONE', 'CW', 'CPHI', 'CSX', 'CSY', 'CSZ', 'CK', 'CM'];
const STRIDE = 61;

function cloudData(T, args) {
  const d = T.debug, data = { ns: d.NS, tiers: null, crc32: {}, stride: STRIDE, sample: {} };
  const tv = new Float64Array(d.tiers.length * 7);
  d.tiers.forEach((t, i) => { tv.set([t.k, t.yA, t.drop, t.yR, t.Rr, t.nB, t.off], i * 7); });
  data.tiers = b64(tv);
  const pre = Math.min(args.prefix | 0, d.NS);
  data.prefix = pre; data.arrays = {};
  for (const name of CLOUD_NAMES) {
    const a = d[name], bytes = Buffer.from(a.buffer, a.byteOffset, a.byteLength);
    data.crc32[name] = zlib.crc32(bytes);
    const sm = new a.constructor(Math.ceil(a.length / STRIDE));
    for (let i = 0, j = 0; i < a.length; i += STRIDE) sm[j++] = a[i];
    data.sample[name] = b64(sm);
    data.arrays[name] = b64(a.subarray(0, pre));
  }
  return data;
}
function backgroundData(T) {
  const d = T.debug, o = {};
  for (const k of ['bch', 'bfg', 'bbg', 'blayer', 'bzb', 'bLIT', 'smap']) o[k] = b64(d[k]);
  return o;
}
function staticData(T) {
  const S = T.static;
  return { ch: b64(S.ch), fg: b64(S.fg), bg: b64(S.bg), layer: b64(S.layer) };
}
function frameData(T, args) {
  const fr = T.frame(args.index, args.ui);
  return {
    ch: b64(fr.ch), fg: b64(fr.fg), bg: b64(fr.bg), touched: b64(fr.touched),
    glows: plain(fr.glows, 'glows'), sprites: plain(fr.sprites, 'sprites'),
    index: fr.index, t: fr.t, version: fr.version, yaw: fr.yaw,
  };
}

// ------------------------------------------------------------------ helpers vectors
function helpersData(T, seed) {
  const F = T.debug.fns, r = F.rng(seed);
  const u = (a, b) => a + (b - a) * r();
  const pick = (list) => list[Math.floor(r() * list.length)];
  const ri = (n) => Math.floor(r() * n);
  const I31 = 2147483648, TAU = 2 * Math.PI;
  const EDGE = [0, -0, 1, -1, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, -0.49999999999999994, 3.6, -3.6,
    2147483647, I31, -I31, -2147483649, 4294967295, 4294967296, 4294967297, -4294967296, 3.6e10, -3.6e10, 3.6e10 + 17, 36000000000.5,
    1e21, -1e21, 1e300, 9007199254740991, 9007199254740992, -9007199254740992, 18014398509481984, 4503599627370495.5, 4503599627370496.5,
    NaN, Infinity, -Infinity, 1e-300, 5e-324, 0.1, 0.7, 255, 256, 255.5, 254.5, -255.5];
  const out = {};

  out.hash = [];
  const hv = () => { const k = r(); return k < 0.35 ? Math.floor(u(-I31, I31)) : k < 0.6 ? ri(200) : k < 0.8 ? u(-1e4, 1e4) : k < 0.9 ? Math.floor(u(-1e12, 1e12)) : pick(EDGE); };
  for (let i = 0; i < 1000; i++) { const v = [hv(), hv(), hv(), hv()]; out.hash.push({ in: fxs(v), out: fx(F.hash(...v)) }); }
  for (let i = 0; i < 40; i++) { const a = 36000000000 + ri(5000), v = [a, ri(50), ri(50), ri(50)]; out.hash.push({ in: fxs(v), out: fx(F.hash(...v)) }); }

  out.rng = [];
  for (const s of [0, 1, -1, 2026, 7, 2026 * 7 + 1, 2026 * 31 + 7, 12345678, I31, -I31, 4294967295, 4294967296 + 5, 3.6e10, -3.6e10, 0.5, 1.9, -1.9, NaN, Infinity, 2 ** 53]) {
    const g = F.rng(s), o = []; for (let i = 0; i < 100; i++) o.push(fx(g())); out.rng.push({ seed: fx(s), out: o });
  }
  for (let k = 0; k < 8; k++) { const s = Math.floor(u(-I31, I31)), g = F.rng(s), o = []; for (let i = 0; i < 100; i++) o.push(fx(g())); out.rng.push({ seed: fx(s), out: o }); }

  out.pack = []; out.unpack = [];
  const cv = () => { const k = r(); return k < 0.7 ? r() : k < 0.85 ? u(-0.5, 1.5) : pick([0, 1, 0.5, 1 / 255, 0.5 / 255, 254.5 / 255, 1.0000001, -0.0000001, NaN, Infinity, -Infinity, 2, -2]); };
  for (let i = 0; i < 600; i++) { const v = [cv(), cv(), cv()]; out.pack.push({ in: fxs(v), out: F.pack(v) }); }
  for (let i = 0; i < 400; i++) { const k = r(), p = k < 0.5 ? ri(0x1000000) : k < 0.8 ? (ri(2 ** 32) | 0) : pick([0, 0xffffff, 0x1000000, -1, 0x7fffffff, -I31, 0x123456, 0x808080]); out.unpack.push({ in: p, out: fxs(F.unpack(p)) }); }

  const unary = (name, fn, gen, n) => { out[name] = []; for (let i = 0; i < n; i++) { const x = gen(); out[name].push({ in: fx(x), out: fx(fn(x)) }); } };
  const edgeAnd = (gen, extra) => () => r() < 0.04 ? pick(extra || EDGE) : gen();

  out.round = [];
  for (const x of [0.5, 1.5, 2.5, -0.5, -1.5, -2.5, 0.49999999999999994, -0.49999999999999994, 0.5000000000000001, 4503599627370495.5, 4503599627370496, -4503599627370495.5, 2 ** 52 + 1, 2 ** 53, 1e21, NaN, Infinity, -Infinity, 0, -0, 255 * 0.5, 127.5, 128.5]) out.round.push({ in: fx(x), out: fx(Math.round(x)) });
  for (let k = -60; k <= 60; k++) { const x = k + 0.5; out.round.push({ in: fx(x), out: fx(Math.round(x)) }); }
  for (let i = 0; i < 600; i++) { const x = u(-1000, 1000); out.round.push({ in: fx(x), out: fx(Math.round(x)) }); }
  for (let i = 0; i < 300; i++) { const x = Math.floor(u(0, 256)) * 255 / 255 + 0.5 * (ri(2)) - 0.5 * ri(2) + 1e-13 * (ri(3) - 1); out.round.push({ in: fx(x), out: fx(Math.round(x)) }); }
  for (let i = 0; i < 200; i++) { const x = r() * 255; out.round.push({ in: fx(x), out: fx(Math.round(x)) }); }

  out.floorceil = EDGE.concat(Array.from({ length: 200 }, () => u(-100, 100))).map((x) => ({ in: fx(x), floor: fx(Math.floor(x)), ceil: fx(Math.ceil(x)) }));
  out.maxmin = [];
  const MM = [0, -0, 1, -1, NaN, Infinity, -Infinity, 0.5, 2];
  for (const a of MM) for (const b of MM) out.maxmin.push({ a: fx(a), b: fx(b), max: fx(Math.max(a, b)), min: fx(Math.min(a, b)) });
  for (let i = 0; i < 200; i++) { const a = u(-50, 50), b = u(-50, 50); out.maxmin.push({ a: fx(a), b: fx(b), max: fx(Math.max(a, b)), min: fx(Math.min(a, b)) }); }

  out.toint = EDGE.concat(Array.from({ length: 400 }, () => u(-1e11, 1e11)), Array.from({ length: 200 }, () => u(-(2 ** 53), 2 ** 53)), Array.from({ length: 200 }, () => u(-5, 5)))
    .map((x) => ({ in: fx(x), i32: x | 0, u32: x >>> 0 }));
  out.imul = []; const I32E = [0, 1, -1, I31 - 1, -I31, 0x9e3779b1 | 0, 0x85ebca6b | 0, 0xc2b2ae35 | 0, 0x27d4eb2f | 0, 0x2c1b3c6d, 0x6D2B79F5, 61, 65535, 65536, -65536];
  for (let i = 0; i < 500; i++) { const a = r() < 0.3 ? pick(I32E) : (ri(2 ** 32) | 0), b = r() < 0.3 ? pick(I32E) : (ri(2 ** 32) | 0); out.imul.push({ a, b, out: Math.imul(a, b) }); }
  out.shift = [];
  for (let i = 0; i < 300; i++) { const a = r() < 0.3 ? pick(I32E) : (ri(2 ** 32) | 0), n = ri(34); out.shift.push({ a, n, shl: a << n, shr: a >> n, ushr: a >>> n }); }

  const trigIn = () => { const k = r(); return k < 0.5 ? u(-8, 8) : k < 0.8 ? u(-1000, 1000) : k < 0.95 ? TAU * (u(0, 1) * ri(40) + r()) : u(-1e7, 1e7); };
  unary('sin', Math.sin, edgeAnd(trigIn, EDGE.concat([Math.PI, Math.PI / 2, TAU, -Math.PI, 3 * Math.PI / 2, 1e6, 1e10, 1e15, 1e22])), 1200);
  unary('cos', Math.cos, edgeAnd(trigIn, EDGE.concat([Math.PI, Math.PI / 2, TAU, -Math.PI, 3 * Math.PI / 2, 1e6, 1e10, 1e15, 1e22])), 1200);
  unary('exp', Math.exp, edgeAnd(() => r() < 0.8 ? u(-40, 5) : u(-745, 710), EDGE.concat([709, 709.78, 710, -745, -746, 1e-10, -1e-10])), 1200);
  unary('acos', Math.acos, edgeAnd(() => u(-1, 1), [0, -0, 1, -1, 1.0000001, -1.0000001, 0.5, -0.5, NaN, 2, 1e-300]), 1200);
  unary('sqrt', Math.sqrt, edgeAnd(() => r() < 0.7 ? u(0, 1000) : u(0, 2), [0, -0, 1, 2, 4, -1, NaN, Infinity, 1e-300, 1e300]), 400);

  out.pow = [];
  const EXPS = [0.5, 1.5, 1.6, 2, 2.2, 2.5, 3, 4, 5, 6, 8, 10, 12, 14, 16, 18, 20, 24, 28, 32, 40, 48, 64, 90, 0.35, 0.75, 1.2, 1.8];
  for (let i = 0; i < 1200; i++) { const k = r(); const a = k < 0.6 ? u(0, 1.5) : k < 0.9 ? u(0, 4) : u(0, 1e3), b = r() < 0.6 ? pick(EXPS) : u(0, 64); out.pow.push({ a: fx(a), b: fx(b), out: fx(Math.pow(a, b)) }); }
  for (const a of [0, -0, 1, -1, -8, 2, 0.5, NaN, Infinity, -Infinity, 10, 1e-300, 1e300]) for (const b of [0, -0, 1, -1, 0.5, 1 / 3, 2, -2, 3, 1074, -1074, 1024, NaN, Infinity, -Infinity, 1.6]) out.pow.push({ a: fx(a), b: fx(b), out: fx(Math.pow(a, b)) });

  out.atan2 = [];
  for (let i = 0; i < 1200; i++) { const k = r(); const a = k < 0.7 ? u(-100, 100) : k < 0.85 ? u(-1, 1) : u(-1e6, 1e6), b = r() < 0.7 ? u(-100, 100) : r() < 0.5 ? u(-1, 1) : u(-1e-9, 1e-9); out.atan2.push({ a: fx(a), b: fx(b), out: fx(Math.atan2(a, b)) }); }
  for (const a of [0, -0, 1, -1, Infinity, -Infinity, NaN]) for (const b of [0, -0, 1, -1, Infinity, -Infinity, NaN]) out.atan2.push({ a: fx(a), b: fx(b), out: fx(Math.atan2(a, b)) });

  const hyIn = () => { const k = r(); return k < 0.7 ? u(-50, 50) : k < 0.8 ? u(-1, 1) : k < 0.88 ? u(-1e-3, 1e-3) : k < 0.94 ? u(-1e150, 1e150) : pick([0, -0, 1e-200, 1e200, 3, 4, 5, 12]); };
  out.hypot2 = []; out.hypot3 = [];
  for (let i = 0; i < 1200; i++) { const a = hyIn(), b = hyIn(); out.hypot2.push({ a: fx(a), b: fx(b), out: fx(Math.hypot(a, b)) }); }
  for (let i = 0; i < 1200; i++) { const a = hyIn(), b = hyIn(), c = hyIn(); out.hypot3.push({ a: fx(a), b: fx(b), c: fx(c), out: fx(Math.hypot(a, b, c)) }); }
  for (const a of [0, NaN, Infinity, -Infinity, 1e-320, 5e-324]) for (const b of [0, 1, NaN, Infinity, 1e-320]) { out.hypot2.push({ a: fx(a), b: fx(b), out: fx(Math.hypot(a, b)) }); out.hypot3.push({ a: fx(a), b: fx(b), c: fx(1), out: fx(Math.hypot(a, b, 1)) }); }

  const small = () => r() < 0.06 ? pick(EDGE) : r() < 0.6 ? u(0, 1) : u(-2, 3);
  out.clamp = []; out.smooth = []; out.mix = []; out.mix3 = []; out.norm3 = [];
  for (let i = 0; i < 500; i++) { const x = small(), a = r() < 0.8 ? 0 : small(), b = r() < 0.8 ? 1 : small(); out.clamp.push({ x: fx(x), a: fx(a), b: fx(b), out: fx(F.clamp(x, a, b)) }); }
  for (let i = 0; i < 500; i++) { const a = r() < 0.5 ? u(0, 1) : small(), b = r() < 0.1 ? a : r() < 0.5 ? u(0, 1) : small(), x = small(); out.smooth.push({ a: fx(a), b: fx(b), x: fx(x), out: fx(F.smooth(a, b, x)) }); }
  for (let i = 0; i < 500; i++) { const a = small(), b = small(), t = small(); out.mix.push({ a: fx(a), b: fx(b), t: fx(t), out: fx(F.mix(a, b, t)) }); }
  for (let i = 0; i < 500; i++) { const a = [small(), small(), small()], b = [small(), small(), small()], t = small(); out.mix3.push({ a: fxs(a), b: fxs(b), t: fx(t), out: fxs(F.mix3(a, b, t)) }); }
  for (let i = 0; i < 500; i++) { const k = r(), v = k < 0.05 ? [0, 0, 0] : k < 0.1 ? [-0, 0, -0] : k < 0.15 ? [1e-300, 0, 0] : [u(-3, 3), u(-3, 3), u(-3, 3)]; out.norm3.push({ in: fxs(v), out: fxs(F.norm3(v)) }); }

  out.tone1 = []; out.tone = []; out.lum = [];
  for (let i = 0; i < 600; i++) { const x = r() < 0.05 ? pick([0.8, 0.8000000000000002, 0.7999999999999999, -0, NaN, Infinity, -Infinity, 1, 2, 1e-17]) : u(-0.5, 3); out.tone1.push({ in: fx(x), out: fx(F.tone1(x)) }); }
  for (let i = 0; i < 400; i++) { const v = [small(), small(), small()]; out.tone.push({ in: fxs(v), out: fxs(F.tone(v)) }); }
  for (let i = 0; i < 400; i++) { const v = [small(), small(), small()]; out.lum.push({ in: fxs(v), out: fx(F.lum(v)) }); }

  out.hex = [];
  const rhex = () => '#' + [0, 0, 0].map(() => ri(256).toString(16).padStart(2, '0')).join('');
  for (const h of ['#000000', '#ffffff', '#d7182a', '#020c09', '#eef5aa', '#4fc3ff', '#ffd45a', '#0a0a0a', '#ff00ff', '#7f7f7f', '#808080']) out.hex.push({ in: h, out: fxs(F.hex(h)) });
  for (let i = 0; i < 200; i++) { const h = rhex(); out.hex.push({ in: h, out: fxs(F.hex(h)) }); }

  out.palette = [];
  const PALS = [
    [[0, '#020c09'], [0.15, '#06281a'], [0.32, '#0d4a29'], [0.5, '#1b7a3a'], [0.68, '#3aa548'], [0.84, '#8acb5c'], [1, '#eef5aa']],
    [[0, '#0b1430'], [0.3, '#1e3266'], [0.55, '#5a73b2'], [0.75, '#b8c6e8'], [1, '#fff3e0']],
  ];
  for (let k = 0; k < 12; k++) { const n = 2 + ri(5); let p = u(-0.2, 0.2); const P = []; for (let j = 0; j < n; j++) { P.push([r6(p), rhex()]); p += u(0.05, 0.5); } PALS.push(P); }
  function r6(x) { return Math.round(x * 1e6) / 1e6; }
  for (const P of PALS) {
    const vs = [-1, -0, 0, 0.5, 1, 2, NaN, Infinity, -Infinity, ...P.map((s) => s[0]), ...P.map((s) => s[0] + 1e-9), ...P.map((s) => s[0] - 1e-9)];
    for (let i = 0; i < 40; i++) vs.push(u(P[0][0] - 0.2, P[P.length - 1][0] + 0.2));
    const eng = P.map((s) => [s[0], F.hex(s[1])]);
    for (const v of vs) out.palette.push({ P: P.map((s) => [fx(s[0]), s[1]]), v: fx(v), out: fxs(F.palette(eng, v)) });
  }

  out.normHex = [];
  const NH = ['#abc', 'ABC', '#AABBCC', ' #abc ', '\n#abc\t', 'abcd', '', '#', '#12345', '#1234567', 'banana', 'ggg', '#ggg', '#ffFF00', 'FFFFFF', '#FFF', '  #A0F', '#a0f  ', '##abc', '# abc', '#abcdef', 'abcdef', '1', 12, 0, null, true, false, [], {}, '#00ff88', '#00FF88', '#0f8', '#é11', '\u00a0#abc', '#abc\u2003', '\ufeff#abc', '#a b', '+abc', '0xabc'];
  for (const v of NH) out.normHex.push({ in: v, out: F.normHex(v) });
  for (let i = 0; i < 100; i++) { const h = rhex(); const v = pick([h, h.toUpperCase(), h.slice(1), ' ' + h, h + ' ', '#' + h.slice(1, 4)]); out.normHex.push({ in: v, out: F.normHex(v) }); }

  out.tinselBase = [];
  for (const h of ['#000000', '#ffffff', '#010000', '#000001', '#0a0a0a', '#001100', '#110011', '#ff0000', '#00ff00', '#0000ff', '#4fc3ff', '#aa00ff', '#00ff88', '#ff8800', '#101010', '#303030', '#5c5c5c', '#ffd45a'])
    out.tinselBase.push({ in: h, out: fxs(F.tinselBase(h)) });
  for (let i = 0; i < 400; i++) { const h = rhex(); out.tinselBase.push({ in: h, out: fxs(F.tinselBase(h)) }); }

  out.tinselRGB = [];
  const TC = ['gold', 'silver', 'red', 'green', 'custom', 'banana', '#ff8800', '#FF8800', '#0a0', 'a0f', '#000000', '#ffffff', null, 42, '', 'classic', ' gold', '#12345', '#4fc3ff'];
  for (const tc of ['#4fc3ff', '#00ff88', '#000000', '#aa00ff']) for (const c of TC) { T.set({ tinselColor: tc }); out.tinselRGB.push({ tinselColor: tc, color: c, out: fxs(F.tinselRGB(c)) }); }
  for (let i = 0; i < 100; i++) { const tc = rhex(), c = r() < 0.2 ? 'custom' : rhex(); T.set({ tinselColor: tc }); out.tinselRGB.push({ tinselColor: tc, color: c, out: fxs(F.tinselRGB(c)) }); }
  return out;
}

// ------------------------------------------------------------------ replay
function run(sc) {
  const T = TreeXL.create(Object.assign({ period: 12, fps: 20 }, sc.opts));
  const cps = [];
  for (const op of sc.steps) {
    const keys = Object.keys(op);
    if (keys.length !== 1) throw new Error(sc.name + ': op must have exactly one key: ' + JSON.stringify(op));
    const k = keys[0], v = op[k];
    switch (k) {
      case 'set': T.set(v); break;
      case 'autoDecorate': T.autoDecorate(v); break;
      case 'clearOrnaments': T.clearOrnaments(); break;
      case 'clearStrands': T.clearStrands(); break;
      case 'addOrnament': T.addOrnament(v[0], v[1], v[2]); break;
      case 'undoStrand': T.undoStrand(); break;
      case 'paint': {
        const st = T.beginStrand(v.kind, v.color, v.width);
        for (const [col, row, yaw] of v.path) { T.set({ yaw }); T.frame(0); T.extendStrand(st, col, row); }
        T.endStrand(st);
        break;
      }
      case 'checkpoint': {
        const { what, ...args } = v;
        let data;
        switch (what) {
          case 'static': if (args.yaw != null) T.set({ yaw: args.yaw }); T.frame(0); data = staticData(T); break;
          case 'frame':
            if (args.ui) for (const key of ['selected', 'hover']) if (args.ui[key] != null && args.ui[key] < 900 && !T.ornaments.some((o) => o.id === args.ui[key])) throw new Error(sc.name + ': no ornament with id ' + args.ui[key]);
            data = frameData(T, args); break;
          case 'cloud': data = cloudData(T, args); break;
          case 'background': data = backgroundData(T); break;
          case 'brush': data = plain(T.brushProfile(args.kind, args.color, args.width), 'brush'); break;
          case 'preview': data = plain(T.previewOrnament(args.spec), 'preview'); break;
          case 'snap': data = plain(T.snapPreview(args.spec, args.col, args.row), 'snap'); break;
          case 'pick': { const o = T.pick(args.col, args.row); data = { id: o ? o.id : null }; break; }
          case 'schedule': data = plain(T.skySchedule(args.f0, args.f1), 'schedule'); break;
          case 'helpers': data = helpersData(T, args.seed); break;
          default: throw new Error(sc.name + ': unknown checkpoint ' + what);
        }
        cps.push({ what, args, data });
        break;
      }
      default: throw new Error(sc.name + ': unknown op ' + k);
    }
  }
  return { checkpoints: cps };
}

function main() {
  const file = JSON.parse(fs.readFileSync(SCEN, 'utf8'));
  if (file.format !== 1) throw new Error('unknown scenario format');
  fs.mkdirSync(OUT, { recursive: true });
  const names = new Set(); let total = 0;
  for (const sc of file.scenarios) {
    if (names.has(sc.name)) throw new Error('duplicate scenario ' + sc.name);
    names.add(sc.name);
    const t0 = Date.now();
    const gz = zlib.gzipSync(Buffer.from(JSON.stringify(run(sc))), { level: 9 });
    fs.writeFileSync(path.join(OUT, sc.name + '.json.gz'), gz);
    total += gz.length;
    console.log(sc.name.padEnd(16), String(gz.length).padStart(9), 'bytes', ((Date.now() - t0) / 1000).toFixed(1) + 's');
  }
  for (const f of fs.readdirSync(OUT)) if (f.endsWith('.json.gz') && !names.has(f.slice(0, -8))) { fs.unlinkSync(path.join(OUT, f)); console.log('removed stale', f); }
  fs.writeFileSync(path.join(OUT, 'NODE_VERSION'), process.version + '\n');
  console.log('total', total, 'bytes (' + (total / 1048576).toFixed(2) + ' MiB) node', process.version);
}
main();
