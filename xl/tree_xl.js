/* ASCII Christmas tree XL — procedural 3D glyph tree, interactive + deterministic animation.
 *
 * Runs in the browser (inlined into index.html) and under node (build.js writes the
 * plain-text preview and runs the determinism tests).
 *
 * World space: X right, Y DOWN (row units), Z toward the viewer.
 * Orthographic camera tilted down by TILT: row = Y*cos + Z*sin, col = CX + X*ASP.
 *
 * Pipeline
 *   background (once):  sky stars, moon, hills, snow ground with drifts, woven basket, 3D gifts
 *   tree cloud (on "messy" change): ~170k surface samples in TREE-LOCAL space (tiers of drooping
 *                        branches + trunk), with normals and branch attributes
 *   compose(yaw):       rotate cloud -> shadow map + z-buffer over the background depth ->
 *                        foliage shading (key light, moon rim, cast shadows, screen-space contact
 *                        shadow, rim lips, snow dusting) -> decorations (tree-local anchors,
 *                        depth-tested) -> static grid for that view
 *   frame(i):           pure function of (state, frame index): static grid + animated overlays
 *                        (lights, tinsel, glints, star, snow, sky events), additive glow,
 *                        bloom list and off-grid sprites. Loops exactly every `frames` frames.
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) module.exports = factory();
  else root.TreeXL = factory();
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  // ------------------------------------------------------------------ constants
  const COLS = 160, ROWS = 100, N = COLS * ROWS;
  const ASP = 5 / 3;                 // cell height / width (JetBrains Mono: 0.6em advance, 1.0em line)
  const CX = 80;
  const TILT = 8 * Math.PI / 180;
  const CA = Math.cos(TILT), SA = Math.sin(TILT);
  const YG = 92;                     // ground plane (world Y)
  const APEX = 12.5;
  const TAU = 2 * Math.PI;

  const LKEY = norm3([-0.58, -0.52, 0.63]);   // warm key light, upper left front
  const LRIM = norm3([0.80, -0.35, -0.48]);   // cool moon rim, upper right back
  const KEY = [1.00, 0.80, 0.56];
  const RIM = [0.55, 0.75, 1.00];
  const VIEW = [0, -SA, CA];

  // ------------------------------------------------------------------ helpers
  function norm3(v) { const l = Math.hypot(v[0], v[1], v[2]) || 1; return [v[0] / l, v[1] / l, v[2] / l]; }
  function clamp(x, a, b) { return x < a ? a : x > b ? b : x; }
  function smooth(a, b, x) { const t = clamp((x - a) / (b - a), 0, 1); return t * t * (3 - 2 * t); }
  function mix(a, b, t) { return a + (b - a) * t; }
  function mix3(a, b, t) { return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]; }
  function hash(a, b, c, d) {
    let h = 0x811c9dc5 ^ Math.imul(a | 0, 0x9e3779b1);
    h = Math.imul(h ^ (b | 0), 0x85ebca6b); h ^= h >>> 13;
    h = Math.imul(h ^ (c | 0), 0xc2b2ae35); h ^= h >>> 16;
    h = Math.imul(h ^ (d | 0), 0x27d4eb2f); h ^= h >>> 15;
    h = Math.imul(h, 0x2c1b3c6d); h ^= h >>> 12;
    return (h >>> 0) / 4294967296;
  }
  function rng(seed) {
    let a = seed | 0;
    return function () {
      a = (a + 0x6D2B79F5) | 0; let t = Math.imul(a ^ (a >>> 15), 1 | a);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }
  function pack(c) {
    const r = clamp(Math.round(c[0] * 255), 0, 255), g = clamp(Math.round(c[1] * 255), 0, 255), b = clamp(Math.round(c[2] * 255), 0, 255);
    return (r << 16) | (g << 8) | b;
  }
  function unpack(p) { return [((p >> 16) & 255) / 255, ((p >> 8) & 255) / 255, (p & 255) / 255]; }
  function hex(h) { return [parseInt(h.slice(1, 3), 16) / 255, parseInt(h.slice(3, 5), 16) / 255, parseInt(h.slice(5, 7), 16) / 255]; }
  function tone1(x) { return x < 0.8 ? Math.max(0, x) : 0.8 + 0.2 * (1 - Math.exp(-(x - 0.8) / 0.2)); }
  function tone(c) { return [tone1(c[0]), tone1(c[1]), tone1(c[2])]; }
  function lum(c) { return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]; }
  // '#rgb' / '#rrggbb' (with or without '#') -> '#rrggbb' lower case, anything else -> null
  function normHex(v) {
    if (typeof v !== 'string') return null;
    let h = v.trim().replace(/^#/, '').toLowerCase();
    if (/^[0-9a-f]{3}$/.test(h)) h = h[0] + h[0] + h[1] + h[1] + h[2] + h[2];
    return /^[0-9a-f]{6}$/.test(h) ? '#' + h : null;
  }
  // any picked colour -> a tinsel base colour that reads on the night sky and the foliage:
  // keep the hue, scale dark picks up to a minimum luminance (TINSEL_MIN_LUM), then lift toward grey if still too dark (black -> gunmetal)
  const TINSEL_MIN_LUM = 0.36;
  function tinselBase(h) {
    let c = hex(h); const L = lum(c);
    if (L < TINSEL_MIN_LUM) {
      const mx = Math.max(c[0], c[1], c[2]);
      if (mx > 0.004) { const k = Math.min(TINSEL_MIN_LUM / Math.max(L, 1e-4), 1 / mx); c = [c[0] * k, c[1] * k, c[2] * k]; }
      const L2 = lum(c);
      if (L2 < TINSEL_MIN_LUM) { const a = TINSEL_MIN_LUM - L2; c = [Math.min(1, c[0] + a), Math.min(1, c[1] + a), Math.min(1, c[2] + a * 1.08)]; }
    }
    return c;
  }
  function palette(P, v) {
    for (let n = 1; n < P.length; n++) if (v <= P[n][0]) return mix3(P[n - 1][1], P[n][1], (v - P[n - 1][0]) / (P[n][0] - P[n - 1][0]));
    return P[P.length - 1][1].slice();
  }
  function dirGlyph(a) {
    const d = ((a % Math.PI) + Math.PI) % Math.PI * 180 / Math.PI;
    return d < 22.5 || d >= 157.5 ? '-' : d < 67.5 ? '\\' : d < 112.5 ? '|' : '/';
  }
  function scrAngle(dx, dy, dz) { return Math.atan2(dy * CA + dz * SA, dx); }
  function shadeSphere(n, base, gloss) {
    const diff = Math.max(0, n[0] * LKEY[0] + n[1] * LKEY[1] + n[2] * LKEY[2]);
    const hv = norm3([LKEY[0] + VIEW[0], LKEY[1] + VIEW[1], LKEY[2] + VIEW[2]]);
    const spec = Math.pow(Math.max(0, n[0] * hv[0] + n[1] * hv[1] + n[2] * hv[2]), gloss);
    const rim = Math.pow(Math.max(0, n[0] * LRIM[0] + n[1] * LRIM[1] + n[2] * LRIM[2]), 2);
    const fres = Math.pow(1 - Math.max(0, n[2]), 2.2);
    const ry = 2 * n[1] * n[2];
    const env = ry < -0.25 ? [0.10, 0.14, 0.32] : ry > 0.3 ? [0.55, 0.62, 0.85] : [0.10, 0.32, 0.16];
    return {
      c: [base[0] * (0.10 + 1.05 * diff) + KEY[0] * spec * 1.5 + RIM[0] * rim * 0.55 + env[0] * fres * 0.55,
        base[1] * (0.10 + 1.05 * diff) + KEY[1] * spec * 1.5 + RIM[1] * rim * 0.55 + env[1] * fres * 0.55,
        base[2] * (0.10 + 1.05 * diff) + KEY[2] * spec * 1.5 + RIM[2] * rim * 0.65 + env[2] * fres * 0.55],
      diff, spec, rim,
    };
  }
  const P_ = (a) => a.map(x => [x[0], hex(x[1])]);
  const FOL_PAL = P_([[0, '#020c09'], [0.15, '#06281a'], [0.32, '#0d4a29'], [0.5, '#1b7a3a'], [0.68, '#3aa548'], [0.84, '#8acb5c'], [1, '#eef5aa']]);
  const SNOW_PAL = P_([[0, '#0b1430'], [0.3, '#1e3266'], [0.55, '#5a73b2'], [0.75, '#b8c6e8'], [1, '#fff3e0']]);
  const ORN_COLORS = {
    red: hex('#d7182a'), gold: hex('#e7b53c'), blue: hex('#2a62e0'), silver: hex('#b9c3d6'), purple: hex('#8a3cc9'),
    teal: hex('#18a8a0'), copper: hex('#c9652c'), pink: hex('#e0508f'), white: hex('#e9eef5'), brown: hex('#9a5a2a'),
    green: hex('#1f9a4a'), ice: hex('#bfe4ff'),
  };
  // glyph templates for non-spherical ornaments (roles: a main, b secondary, w white, digits = candy stripes)
  const TEMPLATES = {
    bell: { rows: [' (∞) ', ' /"\\ ', '(   )', '/___\\', '  o  '], roles: [' bbb ', ' aaa ', 'aaaaa', 'aaaaa', '  a  '], cyl: true, a: 'gold', b: 'red' },
    star: { kind: 'star', a: 'gold', b: 'gold',
      rows: ['    ^    ', '___/#\\___', '\\#######/', ' /##^##\\ ', '/_/   \\_\\'],
      roles: ['    a    ', 'aaaafaaaa', 'afffffffa', ' affaffa ', 'aaa   aaa'] },
    flake: { rows: ['\\ | /', ' \\|/ ', '--*--', ' /|\\ ', '/ | \\'], roles: ['aaaaa', 'aaaaa', 'aawaa', 'aaaaa', 'aaaaa'], a: 'ice', b: 'white', noFill: true },
    ginger: { kind: 'ginger', a: 'brown', b: 'white',
      rows: ['   ,-.   ', '  (o#o)  ', ' ~)\\_/(~ ', '(~##o##~)', '  )#o#(  ', ' (~/ \\~) '],
      roles: ['   aaa   ', '  awfwa  ', ' wawwwaw ', 'awffrffwa', '  afgfa  ', ' awa awa '] },
    cane: { kind: 'cane', a: 'red', b: 'white',
      rows: [' .--. ', "//  \\\\", "//  ''", '//    ', '//    ', "''    "],
      roles: [' 2121 ', '11  22', '22  11', '11    ', '22    ', '11    '] },
    heart: { rows: ['(\\/)', ' \\/ '], roles: ['aaaa', ' aa '], a: 'red', b: 'red' },
    drum: { rows: [' _=_ ', '|XXX|', '|___|'], roles: [' bbb ', 'abbba', 'aaaaa'], a: 'red', b: 'gold' },
    pine: { rows: [' ,^, ', '(###)', ' `"` '], roles: [' aaa ', 'aaaaa', ' aaa '], a: 'copper', b: 'brown' },
  };
  const ORNAMENT_TYPES = ['bauble'].concat(Object.keys(TEMPLATES));

  // ------------------------------------------------------------------ engine
  function create(opts) {
    opts = opts || {};
    const SEED = opts.seed == null ? 2026 : opts.seed;
    const FPS = opts.fps || 20;
    const PERIOD = opts.period || 12;
    const NFRAMES = Math.round(FPS * PERIOD);
    const R = rng(SEED);
    const H = (hz) => Math.max(1, Math.round(hz * PERIOD));      // integer harmonic of the loop

    const state = {
      yaw: 0, spin: false, snow: 0.6, lights: true, lightMode: 'mixed', lightColors: 'multi', brightness: 1,
      messy: 0.3, tinsel: true, icicles: true, strung: true, tinselWidth: 1,
      tinselColor: '#4fc3ff', prehungColor: 'classic',
      skyEvents: true, skyRate: 'rare', skyLoop: 0, skyLoopFrom: 0, skyTriggers: [],   // sky events; skyLoop > 0 = loop-safe clip of [skyLoopFrom, +skyLoop)   // custom tinsel colour (hex) for painting; pre-hung: 'classic' gold+silver, a preset name or a hex
    };

    // ---------------------------------------------------------------- tiers
    const NT = 11, RMAX = 26.5, YBOT = 77;
    let tiers = [], branchVar = [];
    function buildTiers(m) {
      const Rg = rng(SEED * 7 + 1);
      tiers = []; branchVar = [];
      let y = 0; const raw = [];
      for (let k = 0; k < NT; k++) { const t = k / (NT - 1); const drop = 1 + 0.55 * t; raw.push({ yA: y, drop }); y += drop * 0.58; }
      const last = raw[NT - 1], total = last.yA + last.drop, sc = (YBOT - APEX) / total;
      for (let k = 0; k < NT; k++) {
        const t = k / (NT - 1);
        const j1 = Rg() - 0.5, j2 = Rg() - 0.5;
        const yA = APEX + raw[k].yA * sc + (k > 0 ? j1 * (0.2 + 1.6 * m) : 0), drop = raw[k].drop * sc, yR = yA + drop;
        const base = 2.2 + (RMAX - 2.2) * ((yR - APEX - drop * 0.6) / (YBOT - APEX - raw[NT - 1].drop * sc * 0.6));
        const Rr = base * (k % 2 ? 1.02 : 0.985) * (1 + j2 * (0.04 + 0.2 * m));
        const nB = Math.round(6 + 12 * t + Rg() * 1.5);
        tiers.push({ k, yA, drop, yR, Rr, nB, off: Rg() });
        const arr = [];
        for (let j = 0; j < nB; j++) {
          const a = Rg(), b = Rg(), c = Rg(), d = Rg(), e = Rg();
          arr.push({ len: 0.94 + (a - 0.5) * (0.12 + 0.5 * m) + (d < 0.1 + 0.35 * m ? e * 0.3 * m : 0), droop: 1 + (b - 0.5) * (0.5 + 1.8 * m), tone: c });
        }
        branchVar.push(arr);
      }
    }
    function tierP(T, phi, s, out) {
      const q = (phi / TAU) * T.nB + T.off;
      const j = Math.floor(q + 0.5);
      const w = 2 * (q - j);
      const bv = branchVar[T.k][((j % T.nB) + T.nB) % T.nB];
      const h = Math.cos(w * Math.PI / 2);
      const r = T.Rr * (0.06 + 0.94 * Math.pow(s, 1.6)) * (1 + 0.12 * h * s * s) + 0.5 * h * s;
      const y = T.yA + T.drop * (0.72 * s + 0.28 * s * s * s) + 1.7 * h * h * Math.pow(s, 4) * bv.droop;
      out[0] = r * Math.cos(phi); out[1] = y; out[2] = r * Math.sin(phi);
      out[3] = h; out[4] = w; out[5] = bv.len * (1 - 0.34 * Math.pow(1 - h, 1.6)); out[6] = bv.tone; out[7] = j;
    }

    // ---------------------------------------------------------------- tree cloud (tree-local)
    let NS = 0, CAP = 0;
    let CXs, CYs, CZs, CNX, CNY, CNZ, CS, CH, CTONE, CW, CPHI, CSX, CSY, CSZ, CK, CM;
    function alloc(cap) {
      const f = () => new Float32Array(cap);
      const old = CAP ? [CXs, CYs, CZs, CNX, CNY, CNZ, CS, CH, CTONE, CW, CPHI, CSX, CSY, CSZ, CK, CM] : null;
      CXs = f(); CYs = f(); CZs = f(); CNX = f(); CNY = f(); CNZ = f(); CS = f(); CH = f(); CTONE = f(); CW = f(); CPHI = f();
      CSX = f(); CSY = f(); CSZ = f(); CK = new Uint8Array(cap); CM = new Uint8Array(cap);
      if (old) [CXs, CYs, CZs, CNX, CNY, CNZ, CS, CH, CTONE, CW, CPHI, CSX, CSY, CSZ, CK, CM].forEach((a, i) => a.set(old[i]));
      CAP = cap;
    }
    function pushSample(x, y, z, nx, ny, nz, m, k, s, h, tn, w, phi, sx, sy, sz) {
      if (NS >= CAP) alloc(Math.ceil(CAP * 1.5));
      const n = NS++;
      CXs[n] = x; CYs[n] = y; CZs[n] = z; CNX[n] = nx; CNY[n] = ny; CNZ[n] = nz; CM[n] = m; CK[n] = k;
      CS[n] = s; CH[n] = h; CTONE[n] = tn; CW[n] = w; CPHI[n] = phi; CSX[n] = sx; CSY[n] = sy; CSZ[n] = sz;
    }
    function buildCloud() {
      const m = state.messy;
      buildTiers(m);
      NS = 0; if (!CAP) alloc(200000);
      const P = new Float64Array(8), A = new Float64Array(8), B = new Float64Array(8), C = new Float64Array(8), D = new Float64Array(8);
      const STEP = 0.23;
      for (const T of tiers) {
        const slant = Math.hypot(T.Rr, T.drop);
        const ns = Math.ceil(slant / STEP);
        for (let si = 0; si <= ns; si++) {
          const s = si / ns;
          const r0 = Math.max(0.4, T.Rr * (0.06 + 0.94 * Math.pow(s, 1.6)) * 1.12);
          const nphi = Math.ceil(TAU * r0 * 1.25 / STEP);
          for (let pi = 0; pi < nphi; pi++) {
            const phi = (pi + 0.5 * (si & 1)) / nphi * TAU;
            tierP(T, phi, s, P);
            if (s > P[5]) continue;
            const e = 0.004;
            tierP(T, phi + e, s, A); tierP(T, phi - e, s, B);
            tierP(T, phi, Math.min(1, s + 0.01), C); tierP(T, phi, Math.max(0, s - 0.01), D);
            const ux = A[0] - B[0], uy = A[1] - B[1], uz = A[2] - B[2];
            const vx = C[0] - D[0], vy = C[1] - D[1], vz = C[2] - D[2];
            let nx = uy * vz - uz * vy, ny = uz * vx - ux * vz, nz = ux * vy - uy * vx;
            if (nx * Math.cos(phi) + nz * Math.sin(phi) - ny * 0.5 < 0) { nx = -nx; ny = -ny; nz = -nz; }
            let l = Math.hypot(nx, ny, nz) || 1; nx /= l; ny /= l; nz /= l;
            const nn = 0.10 + 0.32 * m, hs = (si * 7919 + pi * 104729 + T.k * 31) | 0;
            nx += (hash(hs, 1, 2, 3) - 0.5) * nn; ny += (hash(hs, 4, 5, 6) - 0.5) * nn * 0.8; nz += (hash(hs, 7, 8, 9) - 0.5) * nn * 0.5;
            l = Math.hypot(nx, ny, nz); nx /= l; ny /= l; nz /= l;
            const vl = Math.hypot(vx, vy, vz) || 1;
            pushSample(P[0], P[1], P[2], nx, ny, nz, 1, T.k, s, P[3], P[6], P[4], phi, vx / vl, vy / vl, vz / vl);
          }
        }
      }
      for (let y = APEX + 44; y <= YG; y += 0.2) {
        const rr = 2.1 + 0.25 * Math.max(0, (y - (YG - 6))) / 6;
        for (let pi = 0; pi < 64; pi++) {
          const phi = pi / 64 * TAU, c = Math.cos(phi), s = Math.sin(phi);
          pushSample(rr * c, y, rr * s, c, 0, s, 2, 0, 0, 0, 0, 0, phi, 0, 1, 0);
        }
      }
      buildStrings();
    }

    // ---------------------------------------------------------------- shadow map (key light)
    const e1 = norm3([LKEY[2], 0, -LKEY[0]]);
    const e2 = norm3([LKEY[1] * e1[2] - LKEY[2] * e1[1], LKEY[2] * e1[0] - LKEY[0] * e1[2], LKEY[0] * e1[1] - LKEY[1] * e1[0]]);
    const SM = 0.42, SMW = 640, SMH = 640, SMO = 120;
    const smap = new Float32Array(SMW * SMH);
    function shadowAt(x, y, z, bias) {
      const uf = (x * e1[0] + y * e1[1] + z * e1[2]) / SM + SMW / 2;
      const vf = (x * e2[0] + y * e2[1] + z * e2[2]) / SM + SMO;
      const d = x * LKEY[0] + y * LKEY[1] + z * LKEY[2];
      let lit = 0;
      const u0 = Math.floor(uf), v0 = Math.floor(vf);
      for (let dv = -2; dv <= 2; dv++) for (let du = -2; du <= 2; du++) {
        const u = u0 + du, v = v0 + dv;
        if (u < 0 || v < 0 || u >= SMW || v >= SMH) { lit++; continue; }
        if (smap[v * SMW + u] - d < bias) lit++;
      }
      return lit / 25;
    }
    function splatTreeShadow(yaw) {
      smap.fill(-1e9);
      const c = Math.cos(yaw), s = Math.sin(yaw);
      const a1 = e1[0], a2 = e1[1], a3 = e1[2], b1 = e2[0], b2 = e2[1], b3 = e2[2], l1 = LKEY[0], l2 = LKEY[1], l3 = LKEY[2];
      for (let n = 0; n < NS; n++) {
        const x = CXs[n] * c - CZs[n] * s, z = CXs[n] * s + CZs[n] * c, y = CYs[n];
        const u = ((x * a1 + y * a2 + z * a3) / SM + SMW / 2) | 0, v = ((x * b1 + y * b2 + z * b3) / SM + SMO) | 0;
        if (u < 0 || v < 0 || u >= SMW || v >= SMH) continue;
        const d = x * l1 + y * l2 + z * l3, i = v * SMW + u;
        if (d > smap[i]) smap[i] = d;
      }
    }

    // ================================================================ BACKGROUND (once)
    const bch = new Uint16Array(N).fill(32), bfg = new Uint32Array(N), bbg = new Int32Array(N).fill(-1), blayer = new Uint8Array(N);
    const bzb = new Float32Array(N).fill(-1e9);
    const bLIT = new Float32Array(N);
    function bput(x, y, c, col, ly, bold) {
      x = Math.floor(x); y = Math.floor(y);
      if (x < 0 || y < 0 || x >= COLS || y >= ROWS) return -1;
      const i = y * COLS + x;
      bch[i] = typeof c === 'number' ? c : c.charCodeAt(0);
      bfg[i] = pack(col) | (bold ? 0x1000000 : 0);
      if (ly != null) blayer[i] = ly;
      return i;
    }
    const BA = new Float32Array(N * 10);
    const bmat = new Uint8Array(N);
    function bsplat(x, y, z, nx, ny, nz, m, a, b, c, d, rowOverride, depOverride) {
      const col = CX + x * ASP, row = rowOverride == null ? y * CA + z * SA : rowOverride;
      const ix = Math.floor(col), iy = Math.floor(row);
      if (ix < 0 || iy < 0 || ix >= COLS || iy >= ROWS) return;
      const dep = depOverride == null ? z * CA - y * SA : depOverride;
      const i = iy * COLS + ix;
      if (dep <= bzb[i]) return;
      bzb[i] = dep; bmat[i] = m;
      const o = i * 10;
      BA[o] = x; BA[o + 1] = y; BA[o + 2] = z; BA[o + 3] = nx; BA[o + 4] = ny; BA[o + 5] = nz; BA[o + 6] = a; BA[o + 7] = b; BA[o + 8] = c; BA[o + 9] = d;
    }
    const GIFTS = [
      { x: -21, z: 11, w: 11, d: 9, h: 7.5, yaw: 0.35, col: '#c8102e', rib: '#f4d27a', pat: 'stripes', bow: 'big' },
      { x: -33, z: 3, w: 7.5, d: 7.5, h: 11, yaw: -0.3, col: '#1f4fbf', rib: '#e8edf5', pat: 'dots', bow: 'small' },
      { x: -11, z: 20, w: 7, d: 6, h: 4.5, yaw: 0.15, col: '#e2a92b', rib: '#b0122a', pat: 'plain', bow: 'small' },
      { x: 20, z: 10, w: 12, d: 9, h: 6.5, yaw: -0.4, col: '#13804a', rib: '#d81f3b', pat: 'plaid', bow: 'big' },
      { x: 33, z: 1, w: 8, d: 8, h: 9, yaw: 0.25, col: '#7a2fb5', rib: '#f1c84b', pat: 'stars', bow: 'small' },
      { x: 12, z: 21, w: 6.5, d: 5.5, h: 4, yaw: -0.2, col: '#d9dee8', rib: '#2f7fd8', pat: 'stripes', bow: 'small' },
    ];
    function groundH(x, z) {
      let h = 0;
      h += 1.6 * Math.exp(-((x + 30) ** 2) / 260 - ((z + 6) ** 2) / 120);
      h += 1.2 * Math.exp(-((x - 34) ** 2) / 200 - ((z - 2) ** 2) / 160);
      h += 0.9 * Math.exp(-((x + 8) ** 2) / 500 - ((z - 22) ** 2) / 50);
      h += 0.8 * Math.exp(-((x - 46) ** 2) / 120 - ((z - 26) ** 2) / 90);
      h += 0.9 * Math.exp(-((x + 47) ** 2) / 100 - ((z - 24) ** 2) / 80);
      const r = Math.hypot(x, z);
      h += 1.4 * Math.exp(-((r - 7.8) ** 2) / 5) * (r > 7.3 ? 1 : 0.3);
      for (const g of GIFTS) { const dd = Math.hypot((x - g.x) / (g.w * 0.75), (z - g.z) / (g.d * 0.75)); if (dd > 0.85) h += 0.9 * Math.exp(-((dd - 1) ** 2) * 6); }
      h += 0.25 * Math.sin(x * 0.21 + z * 0.13) + 0.18 * Math.sin(x * 0.07 - z * 0.31);
      return h;
    }
    function buildGround() {
      for (let z = -125; z <= 75; z += 0.45) for (let x = -52; x <= 52; x += 0.2) {
        const h = groundH(x, z), e = 0.25;
        const dx = (groundH(x + e, z) - groundH(x - e, z)) / (2 * e), dz = (groundH(x, z + e) - groundH(x, z - e)) / (2 * e);
        const nn = norm3([-dx, -1, -dz]);
        bsplat(x, YG - h, z, nn[0], nn[1], nn[2], 4, h, 0, 0, 0);
      }
    }
    const BY0 = YG - 6.5;
    function buildBasket() {
      for (let y = BY0; y <= YG; y += 0.12) {
        const f = (y - BY0) / (YG - BY0), rr = 7.4 - 1.0 * f;
        for (let pi = 0; pi < 420; pi++) {
          const phi = pi / 420 * TAU, c = Math.cos(phi), s = Math.sin(phi), nn = norm3([c, -0.15, s]);
          bsplat(rr * c, y, rr * s, nn[0], nn[1], nn[2], 3, phi, f, 0, 0);
        }
      }
      for (let rr = 0; rr <= 7.9; rr += 0.15) for (let pi = 0; pi < 420; pi++) {
        const phi = pi / 420 * TAU, rim = rr > 6.9;
        const yy = BY0 - (rim ? 0.3 : 0.6 * Math.exp(-((rr - 4.5) ** 2) / 6));
        bsplat(rr * Math.cos(phi), yy, rr * Math.sin(phi), 0, -1, 0, rim ? 3 : 5, phi, rim ? -1 : rr, 0, 0);
      }
    }
    // gifts are seen with a slightly steeper local tilt so their lids read
    const GT = 24 * Math.PI / 180, GCA = Math.cos(GT), GSA = Math.sin(GT);
    function buildGifts() {
      GIFTS.forEach((g, gi) => {
        const c = Math.cos(g.yaw), s = Math.sin(g.yaw);
        const baseRow = YG * CA + g.z * SA, baseDep = g.z * CA - YG * SA;
        const emit = (lx, ly, lz, n, face, u, v) => {
          const wx = g.x + lx * c - lz * s, ddz = lx * s + lz * c, wz = g.z + ddz;
          const row = baseRow - ly * GCA + ddz * GSA, dep = baseDep + ddz * GCA + ly * GSA + 0.5;
          bsplat(wx, YG - ly, wz, n[0] * c - n[2] * s, n[1], n[0] * s + n[2] * c, 6, gi, face, u, v, row, dep);
        };
        const hw = g.w / 2, hd = g.d / 2, st = 0.12;
        for (let a = -hw; a <= hw; a += st) for (let b = 0; b <= g.h; b += st) { emit(a, b, hd, [0, 0, 1], 0, a / hw, b / g.h); emit(a, b, -hd, [0, 0, -1], 0, a / hw, b / g.h); }
        for (let a = -hd; a <= hd; a += st) for (let b = 0; b <= g.h; b += st) { emit(hw, b, a, [1, 0, 0], 1, a / hd, b / g.h); emit(-hw, b, a, [-1, 0, 0], 1, a / hd, b / g.h); }
        for (let a = -hw; a <= hw; a += st) for (let b = -hd; b <= hd; b += st) emit(a, g.h, b, [0, -1, 0], 2, a / hw, b / hd);
        g.topRow = baseRow - g.h * GCA; g.topCol = CX + g.x * ASP;
      });
    }
    function blurField(src, mask, rx, ry) {
      const out = new Float32Array(N);
      for (let i = 0; i < N; i++) {
        if (!mask[i]) continue;
        const cx = i % COLS, cy = (i / COLS) | 0; let s = 0, n = 0;
        for (let dy = -ry; dy <= ry; dy++) for (let dx = -rx; dx <= rx; dx++) {
          const x = cx + dx, y = cy + dy; if (x < 0 || y < 0 || x >= COLS || y >= ROWS) continue;
          const j = y * COLS + x; if (!mask[j]) continue; s += src[j]; n++;
        }
        out[i] = s / n;
      }
      return out;
    }
    function shadeBackground() {
      // moon
      const MOON = { x: 136, y: 13, r: 5.2 };
      const craters = [[-0.35, -0.2, 0.28], [0.25, 0.3, 0.22], [0.1, -0.45, 0.16], [-0.2, 0.45, 0.14], [0.45, -0.05, 0.12]];
      for (let y = Math.floor(MOON.y - MOON.r) - 1; y <= MOON.y + MOON.r + 1; y++) for (let x = Math.floor(MOON.x - MOON.r * ASP) - 1; x <= MOON.x + MOON.r * ASP + 1; x++) {
        let cov = 0;
        for (let sy = 0; sy < 3; sy++) for (let sx = 0; sx < 3; sx++) { const u = (x + (sx + 0.5) / 3 - MOON.x) / (MOON.r * ASP), v = (y + (sy + 0.5) / 3 - MOON.y) / MOON.r; if (u * u + v * v <= 1) cov++; }
        if (cov < 2) continue;
        const u = (x + 0.5 - MOON.x) / (MOON.r * ASP), v = (y + 0.5 - MOON.y) / MOON.r;
        const nz = Math.sqrt(Math.max(0, 1 - u * u - v * v));
        let b = clamp(-0.55 * u + 0.25 * v + 0.8 * nz, 0, 1), cr = 0;
        for (const c of craters) { const dd = Math.hypot(u - c[0], v - c[1]); if (dd < c[2]) cr = Math.max(cr, 1 - dd / c[2]); }
        b *= 1 - 0.35 * cr;
        const col = mix3([0.30, 0.34, 0.48], [1.0, 0.97, 0.86], Math.pow(b, 0.8));
        const edge = cov < 6;
        const ch = edge ? (Math.abs(v) > 0.6 ? '-' : (u < 0 ? '(' : ')')) : '.:-=+*#%@'[clamp(Math.floor(b * 9), 0, 8)];
        const i = bput(x, y, ch, col, 1);
        if (i >= 0 && !edge) bbg[i] = pack([col[0] * 0.35, col[1] * 0.36, col[2] * 0.42]);
      }
      // distant hills with snow caps and tiny pines
      const hillTop = new Float32Array(COLS), hill2Top = new Float32Array(COLS);
      for (let x = 0; x < COLS; x++) {
        hillTop[x] = 68.5 + 3.2 * Math.sin(x * 0.045 + 1.3) + 1.6 * Math.sin(x * 0.11 + 0.4) + 0.7 * Math.sin(x * 0.27);
        hill2Top[x] = 72.0 + 2.0 * Math.sin(x * 0.06 + 3.1) + 1.0 * Math.sin(x * 0.17 + 2.0);
      }
      for (let x = 0; x < COLS; x++) for (let y = Math.floor(hillTop[x]); y < ROWS; y++) {
        const i = y * COLS + x;
        if (bzb[i] > -1e8) continue;
        const near = y >= hill2Top[x], tops = near ? hill2Top : hillTop, top = tops[x], dy = y - top;
        const sl = (x > 0 && x < COLS - 1) ? tops[x + 1] - tops[x - 1] : 0, lit = clamp(0.5 - sl * 0.6, 0, 1);
        if (dy < 1.1) { bput(x, y, dy < 0.5 ? '_' : '~', mix3(near ? [0.42, 0.50, 0.72] : [0.36, 0.43, 0.64], [0.82, 0.87, 0.99], lit * (near ? 0.7 : 0.5)), 2); continue; }
        const k = clamp(1 - dy / 9, 0, 1);
        const col = mix3(near ? [0.10, 0.13, 0.24] : [0.08, 0.10, 0.20], near ? [0.30, 0.36, 0.56] : [0.22, 0.27, 0.44], k * (0.4 + 0.6 * lit));
        bput(x, y, (near ? '.,:;' : '.:')[Math.floor(hash(x, y, 7, 1) * (near ? 4 : 2))], col, 2);
        bbg[i] = pack([col[0] * 0.35, col[1] * 0.38, col[2] * 0.5]);
      }
      for (let n = 0; n < 40; n++) {
        const x = Math.floor(R() * COLS), near = R() < 0.5;
        const base = Math.floor((near ? hill2Top[x] : hillTop[x]) + 0.6), hgt = near ? 2 + Math.floor(R() * 2) : 1 + Math.floor(R() * 2);
        const col = near ? [0.13, 0.20, 0.30] : [0.11, 0.15, 0.27], sn = near ? [0.62, 0.70, 0.88] : [0.42, 0.48, 0.66];
        for (let j = 0; j < hgt; j++) {
          const y = base - hgt + j;
          if (y < 0 || bzb[y * COLS + x] > -1e8) continue;
          if (j === 0) bput(x, y, hgt > 2 ? '^' : 'A', sn, 2);
          else { bput(x, y, j === hgt - 1 ? 'A' : '^', col, 2); if (hgt > 2 && j === hgt - 1) { bput(x - 1, y, '/', col, 2); bput(x + 1, y, '\\', col, 2); } }
        }
      }
      // ground, basket, gifts
      const GV = new Float32Array(N), gband = new Int16Array(N), gcol = new Uint32Array(N);
      for (let i = 0; i < N; i++) {
        const m = bmat[i]; if (!m) continue;
        const o = i * 10, x = BA[o], y = BA[o + 1], z = BA[o + 2], nx = BA[o + 3], ny = BA[o + 4], nz = BA[o + 5];
        const cx = i % COLS, cy = (i / COLS) | 0;
        const diff = Math.max(0, nx * LKEY[0] + ny * LKEY[1] + nz * LKEY[2]);
        const rimv = Math.max(0, nx * LRIM[0] + ny * LRIM[1] + nz * LRIM[2]);
        if (m === 4) {
          const sh = shadowAt(x, y, z, 0.9);
          const v = clamp(diff * sh * 1.0 + 0.07 + rimv * 0.18, 0, 1);
          const fog = smooth(-120, 0, z);
          const col = mix3([0.17, 0.22, 0.40], palette(SNOW_PAL, v), 0.2 + 0.8 * fog);
          GV[i] = v * (0.25 + 0.75 * fog) + 0.0001; bLIT[i] = v * fog;
          gband[i] = Math.floor(BA[o + 6] * 0.75 + 0.5) + 1; gcol[i] = pack(col);
          blayer[i] = 3;
        } else if (m === 3) {
          const phi = BA[o + 6], f = BA[o + 7];
          const sh = shadowAt(x, y, z, 0.8);
          const v = clamp(0.12 + diff * (0.35 + 0.65 * sh) * 1.05 + 0.25 * rimv, 0, 1);
          let ch, base;
          if (f < 0) { ch = '='; base = [0.98, 0.74, 0.34]; }
          else {
            const band = Math.min(5, Math.floor(f * 6));
            if (band === 2) { ch = '='; base = [0.80, 0.08, 0.12]; }
            else if (band === 5) { ch = '_'; base = [0.55, 0.36, 0.17]; }
            else { ch = ((Math.floor(phi * 22 / Math.PI) + band) % 2) ? '/' : '\\'; base = [0.74, 0.50, 0.24]; }
          }
          const col = tone(mix3([base[0] * 0.10, base[1] * 0.08, base[2] * 0.08], [base[0] * 1.55, base[1] * 1.5, base[2] * 1.45], v));
          bput(cx, cy, ch, col, 5, v > 0.6);
          bbg[i] = pack([col[0] * 0.28, col[1] * 0.22, col[2] * 0.16]);
        } else if (m === 5) {
          const sh = shadowAt(x, y, z, 0.8);
          const col = palette(SNOW_PAL, clamp(0.25 + 0.6 * sh, 0, 1) * 0.9);
          bput(cx, cy, hash(cx, cy, 1, 2) < 0.5 ? '~' : '-', col, 5);
          bbg[i] = pack([col[0] * 0.35, col[1] * 0.37, col[2] * 0.45]);
        } else if (m === 6) {
          const gi = BA[o + 6], g = GIFTS[gi], face = BA[o + 7], u = BA[o + 8], vv = BA[o + 9];
          const base = hex(g.col), rib = hex(g.rib);
          const lit = face === 2 ? 1.0 : 0.25 + 0.95 * diff;
          const L = clamp(0.14 + lit * 0.9 + rimv * 0.25, 0, 1.25);
          const onRib = face === 2 ? (Math.abs(u) < 0.13 || Math.abs(vv) < 0.15) : Math.abs(u) < 0.13;
          let ch = ' ', c;
          if (onRib) { c = [rib[0] * L, rib[1] * L, rib[2] * L]; ch = face === 2 ? (Math.abs(u) < 0.13 && Math.abs(vv) < 0.15 ? '#' : Math.abs(u) < 0.13 ? '|' : '=') : '|'; }
          else {
            c = [base[0] * L, base[1] * L, base[2] * L];
            const pu = (u + 1) * (face === 1 ? g.d : g.w) / 2, pv = face === 2 ? (vv + 1) * g.d / 2 : vv * g.h;
            if (g.pat === 'stripes' && Math.floor(pu * 1.2 + pv * 0.9) % 2 === 0) { c = mix3(c, [L, L, L * 0.95], 0.45); ch = '/'; }
            else if (g.pat === 'dots' && Math.floor(pu * 1.6) % 2 === 0 && Math.floor(pv) % 2 === 0) { ch = 'o'; c = mix3(c, [L, L, L], 0.5); }
            else if (g.pat === 'plaid') { const a = Math.floor(pu * 1.4) % 3 === 0, b = Math.floor(pv) % 3 === 0; if (a || b) { ch = a && b ? '+' : a ? '|' : '-'; c = mix3(c, [0.95 * L, 0.85 * L, 0.3 * L], 0.45); } }
            else if (g.pat === 'stars' && hash(Math.floor(pu * 1.5), Math.floor(pv), gi, face) < 0.22) { ch = '*'; c = mix3(c, [L, 0.9 * L, 0.4 * L], 0.7); }
            else if (g.pat === 'plain') ch = (Math.floor(pu * 2) + Math.floor(pv)) % 2 ? ' ' : '.';
          }
          const edge = face === 2 ? (Math.abs(u) > 0.93 || Math.abs(vv) > 0.9) : (Math.abs(u) > 0.95 || vv > 0.96);
          if (edge) { ch = face === 2 ? (Math.abs(vv) > 0.9 ? '_' : '|') : (vv > 0.96 ? '_' : '|'); c = mix3(c, [1, 1, 1], face === 2 ? 0.15 : 0); }
          c = tone(c);
          bput(cx, cy, ch === ' ' ? 32 : ch, mix3(c, [1, 1, 1], 0.12), 6, L > 0.8);
          bbg[i] = pack([c[0] * 0.72, c[1] * 0.72, c[2] * 0.72]);
        }
      }
      const GB = blurField(GV, GV, 3, 1);
      for (let i = 0; i < N; i++) if (GV[i] > 0) { const c = palette(SNOW_PAL, GB[i] * 0.85); bbg[i] = pack([c[0] * 0.32, c[1] * 0.35, c[2] * 0.42]); }
      for (let i = COLS; i < N; i++) {
        if (!gband[i]) continue;
        const cx = i % COLS, cy = (i / COLS) | 0, col = unpack(gcol[i]), up = gband[i - COLS], hn = hash(cx, cy, 31, 4);
        let ch = ' ', c = col;
        if (up && up !== gband[i] && hn < 0.8) { ch = up > gband[i] ? '_' : '-'; c = mix3(col, [1, 1, 1], 0.2); }
        else if (hn < 0.06) ch = '.';
        else if (hn < 0.085) ch = '\'';
        else if (hn < 0.10 && bLIT[i] > 0.5) ch = '·';
        if (ch !== ' ') bput(cx, cy, ch, c, 3); else { bch[i] = 32; bfg[i] = gcol[i]; }
      }
      // bows on the gifts
      GIFTS.forEach((g) => {
        const rib = hex(g.rib), x = Math.round(g.topCol), y = Math.round(g.topRow) - 1;
        const rows = g.bow === 'big' ? [' _  _ ', '( \\/ )', ' _)(_ '] : ['(\\/)', ' )( '];
        const w = rows[0].length;
        rows.forEach((r, j) => {
          for (let k = 0; k < r.length; k++) {
            if (r[k] === ' ') continue;
            const L = 1 - 0.5 * (k / w);
            const i = bput(x - (w >> 1) + k, y - rows.length + 2 + j, r[k], tone([rib[0] * (0.6 + 0.6 * L), rib[1] * (0.6 + 0.6 * L), rib[2] * (0.6 + 0.6 * L)]), 6, true);
            if (i >= 0) { bzb[i] = Math.max(bzb[i], 999); bbg[i] = pack([rib[0] * 0.3, rib[1] * 0.3, rib[2] * 0.3]); }
          }
        });
      });
      // red bow on the basket front
      {
        const row = Math.floor((BY0 + 6.5 * 0.42) * CA + 7.1 * SA);
        ['_  _', '\\\\//', '//\\\\'].forEach((r, j) => { for (let k = 0; k < r.length; k++) { if (r[k] === ' ') continue; const i = bput(CX - 2 + k, row - 1 + j, r[k], [1, 0.25, 0.25], 5, true); if (i >= 0) bbg[i] = pack([0.35, 0.03, 0.05]); } });
      }
    }

    // ================================================================ COMPOSE (per view)
    const sch = new Uint16Array(N), sfg = new Uint32Array(N), sbg = new Int32Array(N), layer = new Uint8Array(N);
    const zb = new Float32Array(N), sidx = new Int32Array(N), LIT = new Float32Array(N);
    const FK = new Uint8Array(N), FV = new Float32Array(N), FD = new Float32Array(N), FR = new Float32Array(N), FA = new Float32Array(N), FOCC = new Float32Array(N), FSH = new Float32Array(N), FUP = new Float32Array(N);
    const dz = new Float32Array(N), dkind = new Uint8Array(N), owner = new Int32Array(N);
    let composedYaw = NaN, version = 0, dirty = true;
    const bulbs = [], tinselCells = [], glintCells = [], starCells = [];
    function put(x, y, c, col, ly, bold) {
      x = Math.floor(x); y = Math.floor(y);
      if (x < 0 || y < 0 || x >= COLS || y >= ROWS) return -1;
      const i = y * COLS + x;
      sch[i] = typeof c === 'number' ? c : c.charCodeAt(0);
      sfg[i] = pack(col) | (bold ? 0x1000000 : 0);
      if (ly != null) layer[i] = ly;
      return i;
    }
    const RAMP = [' .  ', '.,.\'', ':;:,', '=+-=', '*+x*', '%&%x', '#W#%', '@#@W'];

    // ornament occlusion as a smooth function of yaw: every tree sample that projects into an ornament's screen footprint
    // and lies in front of it adds kernel(screen offset) * ramp(depth in front). Samples move continuously with the yaw and
    // both weights are smooth, so the sum has no steps (unlike counting covered cells). Footprints are listed per cell.
    let OFP = [];
    const ofpHead = new Int32Array(N).fill(-1); let ofpIdx = new Int32Array(4096), ofpNext = new Int32Array(4096), ofpN = 0, ofpCells = [];
    function ornFootprint(it) {
      if (it.type === 'bauble') return it.r < 1.2 ? [1.8, 1.0] : [it.r * ASP + 0.8, it.r + 0.6];
      const tp = TEMPLATES[it.type]; return [Math.max(...tp.rows.map(q => q.length)) / 2 + 0.5, tp.rows.length / 2 + 0.5];
    }
    function prepOrnOcclusion(yaw) {
      for (const i of ofpCells) ofpHead[i] = -1;
      ofpCells = []; ofpN = 0; OFP = [];
      for (const it of ornaments) {
        const sp = ornamentScreen(it, yaw), [rx, ry] = ornFootprint(it);
        const F = { it, sp, rx, ry, D: 0 }, k = OFP.length; OFP.push(F);
        for (let y = Math.floor(sp.cy - ry); y <= Math.floor(sp.cy + ry); y++) for (let x = Math.floor(sp.col - rx); x <= Math.floor(sp.col + rx); x++) {
          if (x < 0 || y < 0 || x >= COLS || y >= ROWS) continue;
          if (ofpN >= ofpIdx.length) { const a = new Int32Array(ofpN * 2), b = new Int32Array(ofpN * 2); a.set(ofpIdx); b.set(ofpNext); ofpIdx = a; ofpNext = b; }
          const i = y * COLS + x; if (ofpHead[i] < 0) ofpCells.push(i);
          ofpIdx[ofpN] = k; ofpNext[ofpN] = ofpHead[i]; ofpHead[i] = ofpN++;
        }
      }
    }
    function renderTree(yaw) {
      const c = Math.cos(yaw), s = Math.sin(yaw);
      splatTreeShadow(yaw);
      zb.set(bzb); sidx.fill(-1);
      prepOrnOcclusion(yaw);
      for (let n = 0; n < NS; n++) {
        const x = CXs[n] * c - CZs[n] * s, z = CXs[n] * s + CZs[n] * c, y = CYs[n];
        const fx = CX + x * ASP, fy = y * CA + z * SA;
        if (fx < 0 || fy < 0 || fx >= COLS || fy >= ROWS) continue;
        const dep = z * CA - y * SA, i = (fy | 0) * COLS + (fx | 0);
        if (dep > zb[i]) { zb[i] = dep; sidx[i] = n; }
        for (let e = ofpHead[i]; e >= 0; e = ofpNext[e]) {
          const F = OFP[ofpIdx[e]], u = (fx - F.sp.col) / F.rx, v = (fy - F.sp.cy) / F.ry, d2 = u * u + v * v;
          if (d2 >= 1 || dep <= F.sp.dep + OCC_D0) continue;
          const kk = (1 - d2) * (1 - d2);
          F.D += kk * smooth(F.sp.dep + OCC_D0, F.sp.dep + OCC_D1, dep);
        }
      }
      FK.fill(0);
      for (let i = 0; i < N; i++) {
        const n = sidx[i]; if (n < 0) continue;
        const x = CXs[n] * c - CZs[n] * s, z = CXs[n] * s + CZs[n] * c, y = CYs[n];
        const nx = CNX[n] * c - CNZ[n] * s, nz = CNX[n] * s + CNZ[n] * c, ny = CNY[n];
        const diff = Math.max(0, nx * LKEY[0] + ny * LKEY[1] + nz * LKEY[2]);
        if (CM[n] === 2) {
          const sh = shadowAt(x, y, z, 0.8), v = 0.16 + diff * (0.3 + 0.7 * sh) * 0.95;
          const col = tone(mix3([0.10, 0.06, 0.04], [0.85, 0.55, 0.30], v));
          const streak = hash(Math.floor((CPHI[n] + yaw) * 14), 0, 1, 1);
          put(i % COLS, (i / COLS) | 0, v > 0.6 ? (streak < 0.5 ? '|' : '#') : v > 0.35 ? (streak < 0.5 ? '|' : ')') : (streak < 0.5 ? ':' : '|'), col, 5);
          sbg[i] = pack([col[0] * 0.18, col[1] * 0.14, col[2] * 0.1]);
          continue;
        }
        const sh = shadowAt(x, y, z, 1.0);
        const rim = Math.pow(Math.max(0, nx * LRIM[0] + ny * LRIM[1] + nz * LRIM[2]), 1.3);
        const hemi = 0.5 - 0.5 * ny;
        const ao = (0.45 + 0.55 * smooth(0.0, 0.8, CS[n])) * (0.62 + 0.38 * CH[n]);
        FK[i] = CK[n] + 1; FD[i] = diff * (0.4 + 0.6 * sh); FR[i] = rim; FA[i] = ao * (0.85 + 0.15 * hemi); FUP[i] = -ny; FSH[i] = sh;
      }
      for (let i = 0; i < N; i++) {
        if (!FK[i]) continue;
        const cx = i % COLS;
        let occ = 0;
        for (let dy = 1; dy <= 4; dy++) { const j = i - dy * COLS; if (j < 0) break; if (zb[j] > -1e8 && zb[j] - zb[i] > 1.2) occ += (5 - dy) / 10; }
        for (let dx = -2; dx <= 2; dx++) { if (!dx || cx + dx < 0 || cx + dx >= COLS) continue; const j = i + dx; if (zb[j] > -1e8 && zb[j] - zb[i] > 1.5) occ += 0.07; }
        occ = Math.min(0.8, occ); FOCC[i] = occ;
        FV[i] = clamp((0.13 + FD[i] * 0.92) * FA[i] * (1 - occ) + FR[i] * 0.32 * FA[i] * (1 - 0.5 * occ), 0, 1);
      }
      const FVB = blurField(FV, FK, 2, 1);
      const wild = state.messy;
      for (let i = 0; i < N; i++) {
        if (!FK[i]) continue;
        const n = sidx[i], cx = i % COLS, cy = (i / COLS) | 0;
        const v = FV[i], k = FK[i] - 1;
        // texture hash in tree-local coordinates so the needle pattern turns with the tree
        const hq = hash(k, Math.floor(CPHI[n] * 60), Math.floor(CS[n] * 22), 3);
        const below = i + COLS;
        const lip = cy + 1 >= ROWS || zb[below] < -1e8 || (zb[i] - zb[below] > 1.2);
        const openL = cx === 0 || (sidx[i - 1] < 0 && blayer[i - 1] < 3 && bzb[i - 1] < -1e8);
        const openR = cx === COLS - 1 || (sidx[i + 1] < 0 && blayer[i + 1] < 3 && bzb[i + 1] < -1e8);
        let col = palette(FOL_PAL, v);
        const hue = CTONE[n] - 0.5;
        col = [col[0] * (1 + 0.30 * hue), col[1], col[2] * (1 - 0.40 * hue)];
        const rimC = FR[i] * 0.30 * FA[i] * (1 - FOCC[i]);
        col = [col[0] + RIM[0] * rimC, col[1] + RIM[1] * rimC, col[2] + RIM[2] * rimC * 1.2];
        let ch, bold = v > 0.62;
        const snowy = FUP[i] > 0.5 && CS[n] > 0.45 && CH[n] > 0.6 && FSH[i] > 0.7 && FOCC[i] < 0.05 && !lip && hash(k, Math.floor(CPHI[n] * 40), Math.floor(CS[n] * 14), 77) < 0.32 * smooth(0.5, 0.8, FUP[i]);
        if (snowy) {
          const sv = clamp(0.25 + 0.8 * FD[i], 0, 1);
          col = palette(SNOW_PAL, sv); ch = sv > 0.55 ? '~' : '-'; bold = sv > 0.7;
        } else if (lip) {
          const lv = clamp(v + 0.12, 0, 1);
          col = palette(FOL_PAL, lv); col = [col[0] * (1 + 0.3 * hue) + RIM[0] * rimC, col[1] + RIM[1] * rimC, col[2] * (1 - 0.4 * hue) + RIM[2] * rimC];
          ch = (openL || openR) ? (lv > 0.4 ? 'V' : 'v') : 'VvWw'[Math.floor(hq * 4)];
          if (lv < 0.25) ch = hq < 0.5 ? 'v' : 'w';
          bold = lv > 0.5;
        } else if (openL) { ch = '/'; col = palette(FOL_PAL, clamp(v + 0.1, 0, 1)); }
        else if (openR) { ch = '\\'; col = [col[0] + RIM[0] * 0.12, col[1] + RIM[1] * 0.12, col[2] + RIM[2] * 0.14]; }
        else {
          const band = clamp(Math.floor(v * RAMP.length + (hq - 0.5) * wild * 2.2), 0, RAMP.length - 1);
          ch = RAMP[band][Math.floor(hq * 4)];
          if (band === 3 || band === 4) {
            const stem = Math.abs(CW[n]) < 0.14;
            if (stem || hq < 0.55) {
              const sx = CSX[n] * c - CSZ[n] * s, sz = CSX[n] * s + CSZ[n] * c, sy = CSY[n];
              if (stem) ch = dirGlyph(scrAngle(sx, sy, sz));
              else {
                const tphi = CPHI[n] + yaw, sg = CW[n] < 0 ? -1 : 1;
                ch = dirGlyph(scrAngle(0.55 * sx - 0.6 * sg * Math.sin(tphi), 0.55 * sy + 0.55, 0.55 * sz + 0.6 * sg * Math.cos(tphi)));
              }
            }
          }
        }
        col = tone(col);
        put(cx, cy, ch, col, 4, bold);
        LIT[i] = v;
        const bc = palette(FOL_PAL, FVB[i] * 0.9);
        sbg[i] = (openL || openR) ? -1 : pack(tone([bc[0] * 0.22, bc[1] * 0.24, bc[2] * 0.24]));
      }
    }

    // ---------------------------------------------------------------- decorations (tree-local)
    let ornaments = [];        // {id, type, color, r, local:[x,y,z], tier, phi, s, band, stripes, dots}
    let nextId = 1;
    let strings = [];
    let icicleDefs = [];
    function envelope(T, phi, s, out) {
      const r = T.Rr * (0.06 + 0.94 * Math.pow(s, 1.6)) * (1 + 0.12 * s * s) + 0.5 * s + 0.35;
      out[0] = r * Math.cos(phi); out[2] = r * Math.sin(phi);
      out[1] = T.yA + T.drop * (0.72 * s + 0.28 * s * s * s) + 1.0 * Math.pow(s, 4);
    }
    function curveFn(st) {
      const T = tiers[st.k], out = [0, 0, 0];
      return (u, P, yaw) => {
        const phi = u * TAU + st.phase, f = (u * st.nSw) % 1;
        const s = st.s0 + st.sag * Math.sin(Math.PI * f) * (1 + st.wob * 0.35 * Math.sin(u * 37 + st.phase * 3));
        envelope(T, phi, Math.min(1, s), out);
        const cs = Math.cos(yaw), sn = Math.sin(yaw), x = out[0] * 1.03, z = out[2] * 1.03;
        P[0] = x * cs - z * sn; P[1] = out[1]; P[2] = x * sn + z * cs;
      };
    }
    function buildStrings() {
      const Rs = rng(SEED * 13 + 5);
      strings = [];
      const patterns = ['chase', 'twinkle', 'pulse', 'chase', 'warm', 'twinkle', 'pulse', 'chase', 'twinkle', 'warm', 'chase'];
      for (let k = 0; k < NT; k++) {
        const T = tiers[k], irr = state.messy;
        const a = Rs(), b = Rs(), c = Rs(), d = Rs();
        if (k >= 1 && k % 2 === 1) strings.push({ kind: 'tinsel', k, s0: 0.50, sag: 0.30 * (1 + (a - 0.5) * irr), nSw: Math.max(3, Math.round(T.Rr * 0.55)), phase: b * TAU, col: k % 4 === 1 ? hex('#ffd45a') : hex('#dfe6f2'), wob: irr });
        const st = { kind: 'lights', k, s0: 0.70, sag: 0.22 * (1 + (c - 0.5) * irr), nSw: Math.max(2, Math.round(T.Rr * 0.45)), phase: d * TAU, pattern: patterns[k], spacing: patterns[k] === 'warm' ? 2.0 : 3.0, wob: irr };
        const fn = curveFn(st), P = [0, 0, 0]; let acc = 0, prev = null; st.bulbs = [];
        for (let n = 0; n <= 3000; n++) { fn(n / 3000, P, 0); if (prev) acc += Math.hypot(P[0] - prev[0], P[1] - prev[1], P[2] - prev[2]); if (!prev || acc >= st.spacing) { st.bulbs.push([P[0], P[1] + 0.45, P[2]]); acc = 0; } prev = [P[0], P[1], P[2]]; }
        strings.push(st);
      }
      icicleDefs = [];
      const Pt = new Float64Array(8);
      for (const T of tiers) for (let j = 0; j < T.nB; j++) {
        if (hash(T.k, j, 41, SEED) > 0.33) continue;
        const phi = ((j - T.off) / T.nB) * TAU;
        tierP(T, phi, 1, Pt); const sm = Pt[5]; tierP(T, phi, sm, Pt);
        icicleDefs.push({ p: [Pt[0], Pt[1] + 0.3, Pt[2]], len: 1 + Math.floor(hash(T.k, j, 42, 1) * 3), id: T.k * 100 + j });
      }
    }
    let curKind = 1;
    function dput(x, y, depth, c, col, bold, tol, own) {
      x = Math.floor(x); y = Math.floor(y);
      if (x < 0 || y < 0 || x >= COLS || y >= ROWS) return -1;
      const i = y * COLS + x;
      if (zb[i] > depth + (tol == null ? 1.2 : tol)) return -1;
      if (dz[i] > depth + 0.05 && dkind[i] >= curKind) return -1;
      dz[i] = depth; dkind[i] = curKind; owner[i] = own == null ? -1 : own;
      put(x, y, c, col, 7, bold);
      return i;
    }
    function ropeGlyph(f, m) {
      if (m > 0.9) return '\\'; if (m < -0.9) return '/';
      if (m > 0.45) return f < 0.5 ? '\\' : '.';
      if (m < -0.45) return f < 0.5 ? '/' : ',';
      return f < 0.28 ? '\'' : f < 0.55 ? '-' : f < 0.8 ? '.' : '_';
    }
    function traceCurve(fn, steps, yaw, visit) {
      const P = [0, 0, 0]; let last = -1, prev = null;
      for (let n = 0; n <= steps; n++) {
        fn(n / steps, P, yaw);
        const col = CX + P[0] * ASP, row = P[1] * CA + P[2] * SA, dep = P[2] * CA - P[1] * SA;
        const ix = Math.floor(col), iy = Math.floor(row);
        if (ix < 0 || iy < 0 || ix >= COLS || iy >= ROWS) { prev = null; continue; }
        const i = iy * COLS + ix;
        if (i !== last) { const m = prev ? (row - prev[1]) / ((col - prev[0]) || 1e-3) : 0; visit(i, ix, iy, row - iy, m, dep, n); last = i; }
        prev = [col, row];
      }
    }
    const BULB_COLS = [hex('#ff3b3b'), hex('#ffcf3a'), hex('#3bd16f'), hex('#3aa8ff'), hex('#ff5fd2'), hex('#ff8a2a')];
    const WARM = hex('#ffd9a0');
    // tinsel width 1 = the original strand + sparse fringe; wider adds hanging fringe rows below and sparkle tips above
    const TW_LAYERS = [null, null,
      [[1, 1], [-1, 0.5], [2, 0.45]],
      [[1, 1], [2, 0.85], [-1, 0.8], [3, 0.35]],
      [[1, 1], [2, 0.95], [3, 0.7], [-1, 0.95], [-2, 0.35]],
      [[1, 1], [2, 1], [3, 0.85], [4, 0.5], [-1, 1], [-2, 0.6]]];
    const TW_GLYPHS = { 1: '|!|;', 2: "|:!'", 3: ":'.,", '-1': "*'+`", '-2': ".'`" };
    function tinselAlong(fn, steps, yaw, key, col, tol, bold, width) {
      tol = tol || 1.6; width = clamp(width || 1, 1, 5);
      let n = 0;
      traceCurve(fn, steps, yaw, (i, x, y, f, m, dep, step) => {
        if (dep < -3) return;
        const g = ropeGlyph(f, m);
        const ch = (g === '-' || g === '.' || g === '\'' || g === '_') ? '~' : g;
        const lt = bold ? clamp(0.75 + 0.35 * (LIT[i] || 0.3) + 0.25 * hash(step, key, 9, 9), 0, 1.25) : clamp(0.35 + 0.65 * (LIT[i] || 0.3) + 0.25 * hash(step, key, 9, 9), 0, 1.2);
        const c = tone(mix3([col[0] * 0.25, col[1] * 0.2, col[2] * 0.15], col, lt));
        const id = dput(x, y, dep, ch, c, lt > 0.6, tol);
        if (id >= 0) {
          tinselCells.push({ i: id, dep: dz[id], ph: hash(step, key, 4, 4), base: c, ch: sch[id], pos: n++ });
          if (width === 1) {
            if ((bold || hash(step, key, 5, 1) < 0.55) && y + 1 < ROWS) {
              const fc = tone(mix3(c, [0, 0, 0], bold ? 0.3 : 0.45));
              const j = dput(x, y + 1, dep - 0.1, hash(step, key, 6, 1) < 0.5 ? '\'' : ',', fc, false, tol - 0.4);
              if (j >= 0) tinselCells.push({ i: j, dep: dz[j], ph: hash(step, key, 7, 4), base: fc, ch: sch[j], pos: n, fringe: true });
            }
          } else for (const [d, p] of TW_LAYERS[width]) {
            if (hash(step, key, 20 + d, 3) >= p) continue;
            const yy = y + d; if (yy < 0 || yy >= ROWS) continue;
            const xx = x + (Math.abs(d) >= 2 ? Math.round((hash(step, key, 30 + d, 5) - 0.5) * 1.6) : 0);
            const set = TW_GLYPHS[d > 0 ? Math.min(d, 3) : Math.max(d, -2)], hv = hash(step, key, 40 + d, 7), hb = hash(step, key, 50 + d, 9);
            const g2 = set[Math.floor(hv * set.length)];
            const fc = d > 0 ? tone(mix3(c, [0, 0, 0], clamp(0.02 + 0.11 * d - 0.1 * hb, 0, 0.7)))      // hanging strands darken with length
              : tone(mix3(c, [1, 0.98, 0.9], (g2 === '*' || g2 === '+') ? 0.45 : 0.15 * hb));              // tips above catch the light
            const j = dput(xx, yy, dep - 0.1 * Math.abs(d), g2, fc, Math.abs(d) === 1 || g2 === '*', tol + 0.6);
            if (j >= 0) tinselCells.push({ i: j, dep: dz[j], ph: hash(step, key, 60 + d, 4), base: fc, ch: sch[j], pos: n, fringe: true });
          }
        }
      });
    }
    function lightsAlong(fn, steps, yaw, bulbsLocal, sid, pattern, tol) {
      tol = tol || 1.4;
      traceCurve(fn, steps, yaw, (i, x, y, f, m, dep) => { if (dep < -3) return; dput(x, y, dep, ropeGlyph(f, m), [0.13, 0.17, 0.13], false, tol); });
      const cs = Math.cos(yaw), sn = Math.sin(yaw);
      bulbsLocal.forEach((p, idx) => {
        const x = p[0] * cs - p[2] * sn, z = p[0] * sn + p[2] * cs, y = p[1];
        const col = CX + x * ASP, row = y * CA + z * SA, dep = z * CA - y * SA;
        if (dep < -2) return;
        const i = dput(col, row, dep + 0.3, 'o', [0.2, 0.2, 0.2], false, tol + 0.2);
        if (i < 0) return;
        bulbs.push({ i, dep: dz[i], x: Math.floor(col), y: Math.floor(row), sid, idx, pattern, ph: hash(sid, idx, 1, 2), sp: 1 + Math.floor(hash(sid, idx, 3, 4) * 3) });
      });
    }
    function drawStrings(yaw) {
      for (const st of strings) {
        const T = tiers[st.k], fn = curveFn(st), steps = Math.ceil(TAU * T.Rr * ASP * 3.2);
        if (st.kind === 'tinsel') { if (state.tinsel) tinselAlong(fn, steps, yaw, st.k, state.prehungColor === 'classic' ? st.col : tinselRGB(state.prehungColor), 1.6, false, state.tinselWidth); }
        else if (state.strung) lightsAlong(fn, steps, yaw, st.bulbs, st.k, st.pattern);
      }
    }
    // ---- strands painted by the user: control points in tree-local cylinder coords [phi, y, r]
    let userStrands = [], strandSeq = 1;
    const TINSEL_COLS = { gold: hex('#ffd45a'), silver: hex('#dfe6f2'), red: hex('#ff4d5e'), green: hex('#6be38f') };
    // a tinsel colour spec: preset name (exact preset look), 'custom' (the current custom colour) or a hex string (any colour)
    function tinselSpec(color) {
      if (color === 'custom') return state.tinselColor;
      if (TINSEL_COLS[color]) return color;
      return normHex(color) || 'gold';
    }
    function tinselRGB(color) { const sp = tinselSpec(color); return TINSEL_COLS[sp] || tinselBase(sp); }
    function strandGeom(st) {
      if (st.geom) return st.geom;
      const P = st.pts, dense = [];
      for (let k = 0; k + 1 < P.length; k++) {
        const a = P[k], b = P[k + 1];
        const seg = Math.hypot((b[0] - a[0]) * (a[2] + b[2]) / 2, b[1] - a[1]);
        const nn = Math.max(1, Math.ceil(seg / 0.2));
        for (let j = 0; j < nn; j++) { const f = j / nn; dense.push([mix(a[0], b[0], f), mix(a[1], b[1], f), mix(a[2], b[2], f)]); }
      }
      dense.push(P[P.length - 1]);
      // drape: shallow scallops along the arc so it hangs like a real garland
      const amp = st.kind === 'tinsel' ? 0.8 : 0.5, per = st.kind === 'tinsel' ? 5.5 : 4.5;
      let s = 0; const pts = [];
      for (let k = 0; k < dense.length; k++) {
        const d = dense[k];
        if (k) { const q = dense[k - 1]; s += Math.hypot((d[0] - q[0]) * d[2], d[1] - q[1]); }
        pts.push([d[2] * Math.cos(d[0]), d[1] + amp * Math.abs(Math.sin(Math.PI * s / per)), d[2] * Math.sin(d[0])]);
      }
      const bl = [];
      if (st.kind === 'lights') {
        let acc = 0, next = 0.6;
        for (let k = 1; k < pts.length; k++) { acc += Math.hypot(pts[k][0] - pts[k - 1][0], pts[k][1] - pts[k - 1][1], pts[k][2] - pts[k - 1][2]); if (acc >= next) { bl.push([pts[k][0], pts[k][1] + 0.45, pts[k][2]]); next += 2.8; } }
      }
      return (st.geom = { pts, bulbs: bl });
    }
    function strandFn(g) {
      const n = g.pts.length;
      return (u, P, yaw) => {
        const t = clamp(u, 0, 1) * (n - 1), k = Math.min(n - 2, Math.floor(t)), f = t - k, a = g.pts[k], b = g.pts[k + 1];
        const x = mix(a[0], b[0], f), z = mix(a[2], b[2], f), cs = Math.cos(yaw), sn = Math.sin(yaw);
        P[0] = x * cs - z * sn; P[1] = mix(a[1], b[1], f); P[2] = x * sn + z * cs;
      };
    }
    // brush cursor: the cross-section a painted strand will have, as cells relative to the pointer cell.
    // Tinsel uses the same glyph sets, layer rows and colour formulas as tinselAlong (painted = bold);
    // the centre column carries every layer so the profile always shows the full height of the width.
    const BRUSH_HALF = 3, BRUSH_BACK = pack([0.02, 0.03, 0.07]);
    function brushProfile(kind, color, width) {
      const cells = [];
      if (kind === 'lights') {
        const bc = bulbColor({ idx: 0, sid: 100 + strandSeq, pattern: 'chase' });
        for (const dx of [-1, 1]) cells.push({ dx, dy: 0, ch: '-', color: pack([0.22, 0.28, 0.22]), bold: false });
        cells.push({ dx: 0, dy: 0, ch: '●', color: pack(tone(mix3(bc, [1, 1, 1], 0.35))), bold: true });
        return { kind: 'lights', cells, rows: 1, cols: 3, top: 0, glow: [Math.round(bc[0] * 255), Math.round(bc[1] * 255), Math.round(bc[2] * 255)] };
      }
      width = clamp(Math.round(width || state.tinselWidth) || 1, 1, 5);
      const col = tinselRGB(color), key = 977;
      let top = 0, bot = 0;
      for (let dx = -BRUSH_HALF; dx <= BRUSH_HALF; dx++) {
        const step = dx + BRUSH_HALF;
        const lt = clamp(0.75 + 0.35 * 0.6 + 0.25 * hash(step, key, 9, 9), 0, 1.25);
        const c = tone(mix3([col[0] * 0.25, col[1] * 0.2, col[2] * 0.15], col, lt));
        cells.push({ dx, dy: 0, ch: '~', color: pack(c), bold: lt > 0.6 });
        if (width === 1) {
          cells.push({ dx, dy: 1, ch: hash(step, key, 6, 1) < 0.5 ? '\'' : ',', color: pack(tone(mix3(c, [0, 0, 0], 0.3))), bold: false });
          bot = 1;
        } else for (const [d, pr] of TW_LAYERS[width]) {
          if (dx !== 0 && hash(step, key, 20 + d, 3) >= pr) continue;
          const set = TW_GLYPHS[d > 0 ? Math.min(d, 3) : Math.max(d, -2)], hv = hash(step, key, 40 + d, 7), hb = hash(step, key, 50 + d, 9);
          const g2 = set[Math.floor(hv * set.length)];
          const fc = d > 0 ? tone(mix3(c, [0, 0, 0], clamp(0.02 + 0.11 * d - 0.1 * hb, 0, 0.7)))
            : tone(mix3(c, [1, 0.98, 0.9], (g2 === '*' || g2 === '+') ? 0.45 : 0.15 * hb));
          cells.push({ dx, dy: d, ch: g2, color: pack(fc), bold: Math.abs(d) === 1 || g2 === '*' });
          top = Math.min(top, d); bot = Math.max(bot, d);
        }
      }
      return { kind: 'tinsel', width, cells, rows: bot - top + 1, cols: 2 * BRUSH_HALF + 1, top };
    }
    function drawUserStrands(yaw) {
      for (const st of userStrands) {
        if (st.pts.length < 2) continue;
        const g = strandGeom(st), fn = strandFn(g), steps = Math.max(8, g.pts.length * 2);
        if (st.kind === 'tinsel') tinselAlong(fn, steps, yaw, 50 + st.id, tinselRGB(st.color), 2.8, true, st.width || 1);
        else lightsAlong(fn, steps, yaw, g.bulbs, 100 + st.id, 'chase', 2.6);
      }
    }
    function contactShadow(cx, cy, rx, r, k) {
      k = k == null ? 1 : k; const fa = 1 - 0.6 * k, fb = 1 - 0.5 * k;
      for (let y = Math.floor(cy - r * 0.2); y <= Math.ceil(cy + r + 1); y++) for (let x = Math.floor(cx - rx * 0.3); x <= Math.ceil(cx + rx + 2); x++) {
        if (x < 0 || y < 0 || x >= COLS || y >= ROWS) continue;
        const i = y * COLS + x; if (layer[i] !== 4) continue;
        const u = (x + 0.5 - cx - 1.4) / (rx + 1), v = (y + 0.5 - cy - 0.7) / (r + 0.6);
        if (u * u + v * v < 1) { const c = unpack(sfg[i]); sfg[i] = pack([c[0] * fa, c[1] * fa, c[2] * (fa + 0.08 * k)]) | (sfg[i] & 0x1000000); if (sbg[i] >= 0) { const b = unpack(sbg[i]); sbg[i] = pack([b[0] * fb, b[1] * fb, b[2] * (fb + 0.05 * k)]); } }
      }
    }
    const ornBox = new Map(), ownerCells = new Map(), ornVis = new Map();
    function shadeScale(c, lf) { const k = 0.5 + 0.5 * lf; return [c[0] * k, c[1] * k, c[2] * k]; }
    // glyph cells of a bauble centred at (cx, cy): shading is carried by glyph density and glyph colour only
    // bauble as a block of character cells: coloured cell fill behind each body glyph (first-version look), rim glyphs on the sky
    function baubleCells(it, cx, cy, lf) {
      const r = it.r, base = ORN_COLORS[it.color] || ORN_COLORS.red, rx = r * ASP, out = [];
      const gloss = it.color === 'silver' || it.color === 'gold' ? 50 : 30;
      const fx = Math.floor(cx), fy = Math.floor(cy);
      if (r < 1.2) {
        const L = shadeScale(shadeSphere(norm3([-0.6, 0, 0.8]), base, 30).c, lf), Rr = shadeScale(shadeSphere(norm3([0.6, 0, 0.8]), base, 30).c, lf), C = shadeScale(shadeSphere([0, 0, 1], base, 30).c, lf);
        out.push({ x: fx - 1, y: fy, ch: '(', c: tone(L), bold: true, dz: 0, bg: -1 });
        out.push({ x: fx, y: fy, ch: '°', c: mix3([0.8, 0.8, 0.8], [1, 0.97, 0.9], lf), bold: true, dz: 0.3, glint: true, bg: pack(tone([C[0] * 0.75, C[1] * 0.75, C[2] * 0.75])) });
        out.push({ x: fx + 1, y: fy, ch: ')', c: tone([Rr[0] * 0.8, Rr[1] * 0.8, Rr[2] * 0.8]), bold: false, dz: 0, bg: -1 });
        return out;
      }
      out.push({ x: fx, y: Math.floor(cy - r - 1.1), ch: '|', c: shadeScale([0.70, 0.58, 0.30], lf), bold: false, dz: 0, bg: -1 });
      for (let dx = -1; dx <= 1; dx++) out.push({ x: fx + dx, y: Math.floor(cy - r - 0.25), ch: dx ? (dx < 0 ? '[' : ']') : '=', c: shadeScale(mix3([1.0, 0.86, 0.5], [0.4, 0.28, 0.12], (dx + 1) / 2), lf), bold: true, dz: 0.1,
        bg: pack(shadeScale(mix3([0.45, 0.34, 0.12], [0.18, 0.12, 0.05], (dx + 1) / 2), lf)) });
      let best = -1, bestK = -1;
      for (let y = Math.floor(cy - r - 0.5); y <= Math.ceil(cy + r + 0.5); y++) for (let x = Math.floor(cx - rx - 1); x <= Math.ceil(cx + rx + 1); x++) {
        let cov = 0;
        for (let sy = 0; sy < 4; sy++) for (let sx = 0; sx < 4; sx++) { const u = (x + (sx + 0.5) / 4 - cx) / rx, v = (y + (sy + 0.5) / 4 - cy) / r; if (u * u + v * v <= 1) cov++; }
        if (cov < 3) continue;
        cov /= 16;
        let u = (x + 0.5 - cx) / rx, v = (y + 0.5 - cy) / r;
        const d = Math.hypot(u, v); if (d > 0.97) { u *= 0.97 / d; v *= 0.97 / d; }
        const nz = Math.sqrt(Math.max(0, 1 - u * u - v * v));
        const sh = shadeSphere([u, v, nz], base, gloss);
        let c = shadeScale(sh.c, lf), deco = null;
        if (it.band && Math.abs(v + 0.05) < 0.2) { c = mix3(c, shadeScale(mix3([1.0, 0.84, 0.42], [0.25, 0.16, 0.05], 1 - Math.min(1, sh.diff * 1.2)), lf), 0.8); deco = '='; }
        if (it.stripes && (((Math.floor((u * 1.6 - v * 0.9 + 4) * 2.2)) % 2) === 0)) { c = mix3(c, [0.96, 0.94, 0.9], 0.55 * (0.3 + sh.diff) * (0.5 + 0.5 * lf)); deco = deco || '/'; }
        if (it.dots && hash(x - fx, y - fy, 13, it.id) < 0.3 && cov > 0.9) deco = deco || '·';
        const L = clamp(lum(c), 0, 1);
        let ch, fg, bg = -1, bold = false;
        if (cov < 0.62) {                       // rim: curve glyphs, no fill
          ch = Math.abs(v) < 0.55 ? (u < 0 ? '(' : ')') : v < 0 ? (Math.abs(u) < 0.45 ? '-' : '.') : (Math.abs(u) < 0.45 ? '-' : u < 0 ? '`' : '\'');
          fg = tone([c[0] * 1.1 + 0.05, c[1] * 1.1 + 0.05, c[2] * 1.1 + 0.05]); bold = true;
        } else {                                // body: glyph on a coloured cell fill
          bg = pack(tone([c[0] * 0.62, c[1] * 0.62, c[2] * 0.62]));
          fg = tone([c[0] * 1.15 + 0.04, c[1] * 1.15 + 0.04, c[2] * 1.15 + 0.06]);
          ch = deco || (L > 0.75 ? '%' : L > 0.5 ? '=' : L > 0.3 ? ':' : L > 0.15 ? '.' : ' ');
          if (u > 0.25 && u < 0.7 && v > 0.15 && v < 0.6 && r >= 1.8 && !deco) { ch = (u + v) < 0.85 ? '\'' : '.'; fg = tone(mix3(c, [0.75, 0.85, 1.0], 0.55)); }
          bold = L > 0.55;
          if (sh.spec > best) { best = sh.spec; bestK = out.length; }
        }
        out.push({ x, y, ch, c: fg, bold, dz: nz * r * 0.5, bg });
      }
      if (bestK >= 0) { const q = out[bestK]; Object.assign(q, { ch: r >= 2.2 ? '@' : '*', c: mix3([0.8, 0.8, 0.8], [1, 1, 0.96], lf), bold: true, glint: true, bg: pack(mix3(unpack(q.bg), [1, 0.95, 0.85], 0.55 * lf)) }); }
      return out;
    }
    // one ornament cell at visibility vis in [0,1]: below 1 the ornament thins out (a fixed hash per ornament cell decides
    // which cells go first, so the set only shrinks or grows as vis moves) and its colours blend toward what is under it
    const SKY_UNDER = [0.03, 0.05, 0.10];
    function oput(x, y, depth, ch, col, bold, bg, own, vis, hk) {
      x = Math.floor(x); y = Math.floor(y);
      if (x < 0 || y < 0 || x >= COLS || y >= ROWS) return -1;
      if (vis < 0.999 && hk > vis * 1.35 - 0.1) return -1;
      if (vis < 0.999) {
        const i = y * COLS + x, k = clamp((1 - vis) * 0.9, 0, 0.9);
        col = mix3(col, sch[i] === 32 ? SKY_UNDER : unpack(sfg[i]), k);
        if (bg >= 0) bg = pack(mix3(unpack(bg), sbg[i] >= 0 ? unpack(sbg[i]) : SKY_UNDER, k));
        bold = bold && vis > 0.6;
      }
      const id = dput(x, y, depth, ch, col, bold, 3.6, own);
      if (id >= 0 && bg >= 0) sbg[id] = bg;
      return id;
    }
    function drawBauble(it, cx, cy, depth, own, lf, vis) {
      vis = vis == null ? 1 : vis;
      const fx = Math.floor(cx), fy = Math.floor(cy);
      for (const q of baubleCells(it, cx, cy, lf)) {
        const i = oput(q.x, q.y, depth + q.dz, q.ch, q.c, q.bold, q.bg, own, vis, hash(q.x - fx, q.y - fy, it.id, 91));
        if (i >= 0 && q.glint && vis > 0.5) glintCells.push({ i, ph: hash(it.id, 3, 3, 1) });
      }
      if (it.r < 1.2) { ornBox.set(own, { shape: 'ring', x: cx, y: Math.floor(cy) + 0.5, rx: 2.3, ry: 1.2 }); return; }
      ornBox.set(own, { shape: 'ring', x: cx, y: cy, rx: it.r * ASP + 0.7, ry: it.r + 0.45 });
      contactShadow(cx, cy, it.r * ASP, it.r, vis);
    }
    // glyph cells of a template ornament in its own grid; star facets, cane stripes and gingerbread icing are shaded per cell
    function templateCells(type, colorName, lf) {
      const tp = TEMPLATES[type], out = [];
      const h = tp.rows.length, w = Math.max(...tp.rows.map(q => q.length));
      const A = ORN_COLORS[colorName] || ORN_COLORS[tp.a], B = ORN_COLORS[tp.b];
      for (let j = 0; j < h; j++) for (let i = 0; i < tp.rows[j].length; i++) {
        let ch = tp.rows[j][i]; const role = tp.roles[j][i];
        if (ch === ' ' && !(tp.cyl && role !== ' ')) continue;
        const u = ((i + 0.5) / w) * 2 - 1, v = ((j + 0.5) / h) * 2 - 1;
        let n, base = A, gloss = 18, hot = false;
        if (tp.kind === 'star') {               // bevelled 5-point star: each arm has a lit and a shadowed facet
          const dx = (i + 0.5 - w / 2) / ASP, dy = j + 0.5 - 2.45;
          if (Math.hypot(dx, dy) < 0.45) { hot = true; n = [0, 0, 1]; ch = '*'; }
          else {
            const ang = Math.atan2(dy, dx), ax = -Math.PI / 2 + Math.round((ang + Math.PI / 2) / (TAU / 5)) * TAU / 5;
            const side = Math.atan2(Math.sin(ang - ax), Math.cos(ang - ax)) < 0 ? -1 : 1;
            n = norm3([-Math.sin(ax) * side * 0.62 + Math.cos(ax) * 0.12, Math.cos(ax) * side * 0.62 + Math.sin(ax) * 0.12, 0.78]);
          }
          gloss = 12;
        } else if (tp.kind === 'cane') {        // striped tube: left column lit, right column shaded, hook top faces up
          const side = (i === 0 || i === 4) ? -1 : (i === 1 || i === 5) ? 1 : 0;
          n = j === 0 ? norm3([u * 0.5, -0.75, 0.6]) : norm3([side * 0.65, 0, 0.76]);
          base = (+role % 2) ? A : [0.97, 0.95, 0.92]; gloss = 30;
        } else if (tp.kind === 'ginger') {      // domed cookie, darker baked edge, white icing, candy buttons
          n = norm3([u * 0.5, v * 0.4, 1]);
          base = role === 'w' ? [0.98, 0.96, 0.9] : role === 'r' ? [0.9, 0.12, 0.14] : role === 'g' ? [0.15, 0.75, 0.3] : role === 'a' ? [A[0] * 0.9, A[1] * 0.85, A[2] * 0.8] : [A[0] * 1.15, A[1] * 1.1, A[2] * 1.05];
        } else {
          n = tp.cyl ? norm3([u * 0.9, -0.2 + v * 0.2, Math.sqrt(Math.max(0.05, 1 - u * u * 0.8))]) : norm3([u * 0.7, v * 0.5, 1]);
          if (role === 'b') base = B; else if (role === 'w') base = [0.95, 0.95, 0.92];
          else if (role >= '1' && role <= '9') base = (+role % 2) ? [0.92, 0.10, 0.12] : [0.97, 0.95, 0.92];
        }
        let c = shadeScale(shadeSphere(n, base, gloss).c, lf);
        if (tp.kind) { const k = 0.3 * (0.5 + 0.5 * lf); c = [c[0] + base[0] * k, c[1] + base[1] * k, c[2] + base[2] * k]; }   // fill light so shadow facets keep their colour
        const L = lum(c);
        if (tp.kind === 'star' && role === 'f' && !hot) ch = L > 0.62 ? '#' : L > 0.42 ? '+' : L > 0.26 ? '=' : ':';
        const fg = hot ? [1, 1, 0.9] : tone([c[0] * 1.15 + 0.05, c[1] * 1.15 + 0.05, c[2] * 1.15 + 0.05]);
        out.push({ x: i, y: j, ch: ch === ' ' ? ':' : ch, c: fg, bold: hot || L > 0.35 || tp.kind === 'cane' || tp.kind === 'ginger', bg: tp.noFill ? -1 : pack(tone([c[0] * 0.45, c[1] * 0.45, c[2] * 0.45])) });
      }
      return { cells: out, w, h };
    }
    function drawTemplate(it, cx, cy, depth, own, lf, vis) {
      vis = vis == null ? 1 : vis;
      const t = templateCells(it.type, it.color, lf), w = t.w, h = t.h;
      const x0 = Math.round(cx - w / 2), y0 = Math.round(cy - h / 2);
      if (it.type !== 'cane') oput(cx, y0 - 1, depth, '|', shadeScale([0.7, 0.6, 0.35], lf), false, -1, own, vis, hash(99, -1, it.id, 91));
      for (const q of t.cells) oput(x0 + q.x, y0 + q.y, depth + 0.4, q.ch, q.c, q.bold, q.bg, own, vis, hash(q.x, q.y, it.id, 91));
      ornBox.set(own, { shape: 'rect', x: x0 - 0.45, y: y0 - 0.45, w: w + 0.9, h: h + 0.9 });
      contactShadow(cx - w / 2 + 1, cy - h / 2 + 0.5, w / 2, h / 2, vis);
    }
    function hangDrop(it) { return it.type === 'bauble' ? (it.r < 1.2 ? 1 : it.r + 1.2) : (TEMPLATES[it.type].rows.length / 2 + 1); }
    function ornamentScreen(it, yaw) {
      const c = Math.cos(yaw), s = Math.sin(yaw), p = it.local;
      const x = p[0] * c - p[2] * s, z = p[0] * s + p[2] * c, y = p[1];
      const col = CX + x * ASP, row = y * CA + z * SA, dep = z * CA - y * SA;
      return { col, row, dep, cx: Math.floor(col) + 0.5, cy: row + hangDrop(it) };
    }
    // which ornaments show for a view: anchor not hidden behind foliage (majority of a 3x3 patch, so
    // nothing flickers at silhouettes while turning), lit by the tree's own key-light shadow map so ornaments
    // darken smoothly as they swing round into the shaded side, and drawn back to front.
    const OCC_D0 = 2, OCC_D1 = 6, OCC_K = 0.25;
    function drawOrnaments(yaw) {
      curKind = 2;
      const vis = [], c = Math.cos(yaw), s = Math.sin(yaw);
      for (const F of OFP) {
        const it = F.it, sp = F.sp;
        if (sp.row < -4 || sp.row >= ROWS + 4 || sp.col < -4 || sp.col >= COLS + 4) continue;
        // visibility = facing x exp(-occluder density): roughly the chance a footprint cell is not covered by foliage in front
        const p = it.local, rl = Math.hypot(p[0], p[2]) || 1;
        const nz = (p[0] * s + p[2] * c) / rl;                      // radial direction toward the viewer: 1 front, -1 back
        const face = smooth(-0.55, -0.12, nz);
        if (face <= 0) continue;
        const dens = F.D / (Math.PI * F.rx * F.ry / 3);            // kernel-weighted samples in front, per cell
        const v = face * Math.exp(-OCC_K * dens);
        if (v < 0.03) continue;
        const hd = hangDrop(it);
        const lx = p[0] + p[0] / rl * 0.8, lz = p[2] + p[2] / rl * 0.8;
        const lf = shadowAt(lx * c - lz * s, p[1] + hd * 0.6, lx * s + lz * c, 1.4);
        vis.push([it, sp, lf, v]); ornVis.set(it.id, v);
      }
      vis.sort((a, b) => a[1].dep - b[1].dep);
      for (const [it, sp, lf, v] of vis) {
        if (it.type === 'bauble') drawBauble(it, sp.cx, sp.cy, sp.dep + 0.6, it.id, lf, v);
        else drawTemplate(it, sp.cx, sp.cy, sp.dep + 0.6, it.id, lf, v);
      }
      curKind = 1;
    }
    function drawIcicles(yaw) {
      if (!state.icicles) return;
      const c = Math.cos(yaw), s = Math.sin(yaw);
      for (const d of icicleDefs) {
        const x = d.p[0] * c - d.p[2] * s, z = d.p[0] * s + d.p[2] * c, y = d.p[1];
        const col = CX + x * ASP, row = y * CA + z * SA, dep = z * CA - y * SA;
        if (dep < 0 || row < 0 || row >= ROWS - 1) continue;
        const i0 = Math.floor(row) * COLS + Math.floor(col);
        if (zb[i0] > dep + 1.5) continue;
        for (let j = 1; j <= d.len; j++) {
          const t = j / (d.len + 0.5);
          const id = dput(col, row + j, dep + 0.2, j === d.len ? (d.len > 1 ? '\'' : '¦') : '|', mix3([0.88, 0.96, 1.0], [0.35, 0.50, 0.75], t), j === 1, 50);
          if (id >= 0 && j === 1) glintCells.push({ i: id, ph: hash(d.id, 43, 1, 1), ice: true });
        }
      }
    }

    // ---- star topper (always faces the viewer)
    const STAR = { cx: CX + 0.5, cy: 7.0, R: 6.0, ri: 0.42 };
    const starTpl = [];
    (function buildTopper() {
      const V = [];
      for (let m = 0; m < 10; m++) { const a = -Math.PI / 2 + m * Math.PI / 5, rr = m % 2 ? STAR.R * STAR.ri : STAR.R; V.push([Math.cos(a) * rr, Math.sin(a) * rr]); }
      const facetNormal = (m) => {
        const A = [0, 0, 2.2], B = [V[m][0], V[m][1], 0], C = [V[(m + 1) % 10][0], V[(m + 1) % 10][1], 0];
        const u = [B[0] - A[0], B[1] - A[1], B[2] - A[2]], v = [C[0] - A[0], C[1] - A[1], C[2] - A[2]];
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        if (n[2] < 0) n = [-n[0], -n[1], -n[2]];
        return norm3(n);
      };
      const inTri = (p, a, b, c) => {
        const d1 = (p[0] - b[0]) * (a[1] - b[1]) - (a[0] - b[0]) * (p[1] - b[1]);
        const d2 = (p[0] - c[0]) * (b[1] - c[1]) - (b[0] - c[0]) * (p[1] - c[1]);
        const d3 = (p[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (p[1] - a[1]);
        return !(((d1 < 0) || (d2 < 0) || (d3 < 0)) && ((d1 > 0) || (d2 > 0) || (d3 > 0)));
      };
      const segDist = (p, b) => { const t = clamp((p[0] * b[0] + p[1] * b[1]) / (b[0] * b[0] + b[1] * b[1]), 0, 1); return [Math.hypot(p[0] - b[0] * t, p[1] - b[1] * t), t]; };
      const GOLD = hex('#f5b52e');
      for (let y = Math.floor(STAR.cy - STAR.R - 1); y <= STAR.cy + STAR.R + 1; y++) for (let x = Math.floor(STAR.cx - STAR.R * ASP - 2); x <= STAR.cx + STAR.R * ASP + 2; x++) {
        let cov = 0; const fc = new Array(10).fill(0);
        for (let sy = 0; sy < 4; sy++) for (let sx = 0; sx < 4; sx++) {
          const p = [((x + (sx + 0.5) / 4) - STAR.cx) / ASP, (y + (sy + 0.5) / 4) - STAR.cy];
          for (let m = 0; m < 10; m++) if (inTri(p, [0, 0], V[m], V[(m + 1) % 10])) { cov++; fc[m]++; break; }
        }
        if (cov < 3) continue;
        cov /= 16;
        let m = 0; for (let q = 1; q < 10; q++) if (fc[q] > fc[m]) m = q;
        const sh = shadeSphere(facetNormal(m), GOLD, 10);
        const c = [sh.c[0] * 1.2 + 0.08, sh.c[1] * 1.1 + 0.05, sh.c[2] * 0.75];
        const L = clamp(lum(c), 0, 1);
        const p = [((x + 0.5) - STAR.cx) / ASP, (y + 0.5) - STAR.cy];
        let rd = 9, rm = -1, rt = 0;
        for (let q = 0; q < 10; q++) { const [d, t] = segDist(p, V[q]); if (d < rd) { rd = d; rm = q; rt = t; } }
        let ch, fg, bg = -1, bold = false;
        if (Math.hypot(p[0], p[1]) < 0.55) { ch = '*'; fg = [1, 1, 0.95]; bg = pack([0.95, 0.78, 0.4]); bold = true; }
        else if (cov < 0.6) { const e0 = V[m], e1_ = V[(m + 1) % 10]; ch = dirGlyph(Math.atan2(e1_[1] - e0[1], e1_[0] - e0[0])); if (ch === '-') ch = p[1] > 0 ? '_' : '-'; fg = tone([c[0] * 1.2, c[1] * 1.15, c[2]]); bold = true; }
        else if (rd < 0.32 && rt > 0.12 && rt < 0.97) { ch = dirGlyph(Math.atan2(V[rm][1], V[rm][0])); const tip = rm % 2 === 0; fg = tip ? [1, 0.96, 0.78] : [0.45, 0.28, 0.06]; bg = pack(tone([c[0] * 0.6, c[1] * 0.6, c[2] * 0.6])); bold = tip; }
        else { ch = L > 0.72 ? '#' : L > 0.52 ? '+' : L > 0.32 ? '=' : ':'; fg = tone([c[0] * 1.15, c[1] * 1.12, c[2] * 1.05]); bg = pack(tone([c[0] * 0.62, c[1] * 0.58, c[2] * 0.5])); bold = L > 0.5; }
        if (x >= 0 && y >= 0 && x < COLS && y < ROWS) starTpl.push({ i: y * COLS + x, ch: ch.charCodeAt(0), fg: pack(fg) | (bold ? 0x1000000 : 0), bg, base: fg });
      }
    })();

    let lastComposeMs = 0;
    function compose(yaw) {
      const t0 = Date.now();
      sch.set(bch); sfg.set(bfg); sbg.set(bbg); layer.set(blayer); LIT.set(bLIT);
      dz.fill(-1e9); dkind.fill(0); owner.fill(-1);
      bulbs.length = 0; tinselCells.length = 0; glintCells.length = 0;
      ornBox.clear(); ornVis.clear();
      renderTree(yaw);
      curKind = 1;
      drawStrings(yaw);
      drawUserStrands(yaw);
      drawOrnaments(yaw);
      drawIcicles(yaw);
      for (const arr of [bulbs, tinselCells]) { let w = 0; for (const b of arr) if (dkind[b.i] === 1 && dz[b.i] === b.dep) arr[w++] = b; arr.length = w; }
      starCells.length = 0;
      for (const t of starTpl) { sch[t.i] = t.ch; sfg[t.i] = t.fg; if (t.bg >= 0) sbg[t.i] = t.bg; layer[t.i] = 7; dz[t.i] = 50; owner[t.i] = -1; starCells.push(t); }
      ownerCells.clear();
      for (let i = 0; i < N; i++) { const o = owner[i]; if (o > 0) { let a = ownerCells.get(o); if (!a) ownerCells.set(o, a = []); a.push(i); } }
      composedYaw = yaw; version++; dirty = false;
      lastComposeMs = Date.now() - t0;
    }
    function ensure(yaw) { if (dirty || yaw !== composedYaw) compose(yaw); }

    // ---------------------------------------------------------------- auto decoration (tree-local, all around)
    function autoDecorate(count) {
      const Ra = rng(SEED * 31 + 7);
      ornaments = [];
      const kinds = [['bauble', 34], ['bell', 4], ['star', 3], ['flake', 3], ['ginger', 3], ['cane', 4], ['heart', 2], ['drum', 1], ['pine', 2]];
      const total = kinds.reduce((a, k) => a + k[1], 0);
      const bcols = ['red', 'gold', 'blue', 'silver', 'purple', 'teal', 'copper', 'pink'];
      const Pt = new Float64Array(8);
      let tries = 0, bc = 0;
      while (ornaments.length < count && tries++ < 5000) {
        const k = 1 + Math.floor(Math.pow(Ra(), 0.7) * (NT - 1));
        const T = tiers[k], phi = Ra() * TAU, sRaw = 0.45 + Ra() * 0.35;
        tierP(T, phi, sRaw, Pt);
        const s = Math.min(sRaw, Pt[5] * 0.92);
        tierP(T, phi, s, Pt);
        const pk = Ra(), r0 = Ra(), r1 = Ra(), o1 = Ra(), o2 = Ra(), o3 = Ra();
        if (Pt[3] < 0.55) continue;
        let pick = pk * total, type = 'bauble';
        for (const kk of kinds) if ((pick -= kk[1]) < 0) { type = kk[0]; break; }
        const scale = k / (NT - 1);
        const r = type === 'bauble' ? (r0 < 0.2 ? 0.8 : 1.6 + scale * (0.9 + r1 * 1.7)) : 0;
        const rad = type === 'bauble' ? r + 1.4 : 3.2;
        const p = [Pt[0], Pt[1], Pt[2]];
        let ok = true;
        for (const o of ornaments) { if (Math.hypot(o.local[0] - p[0], (o.local[1] - p[1]) * 1.2, o.local[2] - p[2]) < (o.rad + rad) * 0.9) { ok = false; break; } }
        if (!ok) continue;
        const it = { id: nextId++, type, local: p, tier: k, phi, s, rad, r };
        if (type === 'bauble') Object.assign(it, { color: bcols[bc++ % bcols.length], band: o1 < 0.28, stripes: o2 < 0.18, dots: o3 < 0.2 });
        else it.color = TEMPLATES[type].a;
        ornaments.push(it);
      }
      dirty = true;
    }

    // ================================================================ ANIMATION
    const skyStars = [];
    for (let n = 0; n < 230; n++) skyStars.push({ x: Math.floor(R() * COLS), y: Math.floor(Math.pow(R(), 1.35) * 70), m: R(), ph: R(), sp: 1 + Math.floor(R() * 3) });
    const SNOW = [];
    function addSnow(n, layerId, vRows, sway, col) {
      for (let k = 0; k < n; k++) {
        const v = vRows * (0.8 + 0.4 * R()), wrap = ROWS + 6;
        let mode, kk = 0, path;
        if (v * PERIOD >= wrap * 0.75) { mode = 'wrap'; kk = Math.max(1, Math.round(v * PERIOD / wrap)); } else { mode = 'fade'; path = v * PERIOD; }
        SNOW.push({ layer: layerId, x0: R() * COLS, y0: R() * (mode === 'wrap' ? wrap : ROWS) - 3, ph: R(), mode, kk, path, wrap, swayA: sway * (0.5 + R()), swayH: 1 + Math.floor(R() * 3), drift: (R() - 0.3) * 6, col, b: 0.6 + 0.4 * R(), size: 1 + R() * 0.6 });
      }
    }
    addSnow(260, 0, 2.6, 0.8, [0.45, 0.52, 0.72]);    // far: behind the tree
    addSnow(200, 1, 6.0, 1.6, [0.78, 0.84, 0.96]);    // mid: grid flakes in front
    addSnow(60, 2, 12.0, 3.0, [0.95, 0.97, 1.0]);     // near: off-grid sprites, big and fast
    const snowCount = [260, 200, 60];
    const RAYS = [];
    for (let m = 0; m < 8; m++) RAYS.push({ a: m * Math.PI / 4, len: m % 2 === 0 ? 14 : 8, main: m % 2 === 0 });

    // ================================================================ SKY EVENTS
    // Shooting stars, rare star showers and a rare aurora. Everything is a pure function of (settings, absolute frame
    // index, seed): time is cut into fixed slots per event type and hashing a slot's index decides whether it holds an
    // event and all of that event's parameters, so any frame renders without history. Manual triggers are stored in
    // state.skyTriggers as {type, start, seed} and replayed the same way. Events only draw on plain sky cells, so the
    // tree, hills, moon and ground occlude them.
    // ---- tuning: average gap = slot / fps / chance (shooting stars x1.2 for the occasional companion)
    const SKY_RATES = {                    // slot length (frames) and the chance that a slot holds an event
      rare:      { mSlot: 80, mP: 0.101, sSlot: 1200, sP: 0.18, aSlot: 2400, aP: 0.175 },    // shooting star ~33 s / shower ~5 min / aurora ~10 min
      sometimes: { mSlot: 80, mP: 0.128, sSlot: 1200, sP: 0.41, aSlot: 2400, aP: 0.57 },   // ~26 s / ~2.4 min / ~3.5 min
      often:     { mSlot: 80, mP: 0.152, sSlot: 600,  sP: 0.46, aSlot: 1400, aP: 0.67 },   // ~22 s / ~65 s / ~105 s
    };
    const SHOWER_METEORS = [70, 90];       // meteors per star shower (min, max): ~8-16 in flight at the peak
    const SHOWER_FRAMES = [160, 240];      // launch window of a shower (8..12 s)
    const SHOWER_EVEN = 0.35;              // share of launches spread evenly over the window (the rest follow a sine: lower = peakier)
    const SKY_KIND = { meteor: 1, shower: 2, aurora: 3 };
    const TRIGGER_LIFE = { meteor: 120, shower: 320, aurora: 1200 };   // upper bounds of each event's lifetime (frames)
    const skyOK = (i) => layer[i] === 0 && sch[i] === 32;
    const hs = (a, b, c, d) => hash(a, b, c, (d | 0) + (SEED | 0) * 977);
    // one meteor from two seeds; start in absolute frames
    function meteorFrom(s1, s2, start, o) {
      o = o || {};
      const x0 = o.x0 != null ? o.x0 : 6 + hs(s1, s2, 6, 1) * 148;
      const left = hs(s1, s2, 3, 1) < 0.15 + 0.7 * x0 / 160;                         // mostly heads into the open sky
      const ang = o.ang != null ? o.ang : 0.22 + hs(s1, s2, 4, 1) * 0.75;               // 13..55 deg below horizontal
      const a = left && o.ang == null ? Math.PI - ang : ang;
      return {
        start, dur: o.dur || Math.round(14 + hs(s1, s2, 5, 1) * 18),
        x0, y0: o.y0 != null ? o.y0 : 1 + Math.pow(hs(s1, s2, 7, 1), 1.3) * 38,
        dx: Math.cos(a), dy: Math.sin(a) / ASP,
        speed: o.speed || 1.6 + hs(s1, s2, 8, 1) * 2.4, len: o.len || 12 + hs(s1, s2, 9, 1) * 20,
        bright: o.bright || 0.7 + hs(s1, s2, 10, 1) * 0.3, head: hs(s1, s2, 11, 1) < 0.35 ? '@' : '*',
        tint: hs(s1, s2, 12, 1), spark: 0.45 + hs(s1, s2, 13, 1) * 0.3,
      };
    }
    // open sky, analytically (independent of yaw / tree settings, so a shower stays a pure function of its seed):
    // screen margins, the tree cone + star, the moon and the hills
    const openSky = (x, y) => x >= 1 && x < COLS - 1 && y >= 0 && y < 58 && Math.abs(x - 80) >= 6 + 0.62 * Math.max(0, y - 3)
      && !(Math.abs(x - 80) < 14 && y < 10) && !(x > 121 && x < 150 && y > 2 && y < 22);
    // star shower: many meteors streaming across the sky, all travelling to the same side (left or right, per shower)
    // but each at its own descent angle (10..65 degrees). Every meteor has its own start point scattered over the open
    // sky (no radiant, no origin), its own time, speed, length and brightness. Launch times build up, peak and tail off.
    function showerFrom(s1, s2, start) {
      const D = Math.round(SHOWER_FRAMES[0] + hs(s1, s2, 20, 2) * (SHOWER_FRAMES[1] - SHOWER_FRAMES[0]));
      const right = hs(s1, s2, 21, 2) < 0.5, n = Math.round(SHOWER_METEORS[0] + hs(s1, s2, 25, 2) * (SHOWER_METEORS[1] - SHOWER_METEORS[0])), ms = [];
      for (let j = 0; j < n; j++) {
        const h = (q) => hs(s1, s2 + j * 131, 30 + q, 3);
        const t0 = start + Math.round(D * (h(7) < SHOWER_EVEN ? h(0) : Math.acos(1 - 2 * h(0)) / Math.PI));   // mostly ~sin: builds up, peaks, tails off
        const d = 0.175 + h(1) * 0.96, a = right ? d : Math.PI - d;   // own angle 10..65 deg below horizontal, same side for all
        let x0 = 0, y0 = 0;
        for (let tries = 0; tries < 8; tries++) {                     // anywhere in the upper/middle open sky
          const hh = (q) => hs(s1, s2 + j * 131 + tries * 7919, 40 + q, 3);
          x0 = 2 + hh(1) * (COLS - 4); y0 = Math.pow(hh(2), 1.15) * 42;
          if (openSky(x0, y0)) break;
        }
        ms.push(meteorFrom(s1 * 7 + j, s2 + 5, t0, {
          ang: a, x0, y0,
          dur: Math.round(12 + h(3) * 12), speed: 1.6 + h(4) * 2.4, len: 8 + h(5) * 14, bright: 0.65 + h(6) * 0.35,
        }));
      }
      return { start, dur: D + 30, ms, side: right ? 'right' : 'left' };
    }
    function auroraFrom(s1, s2, start) {
      const h = (q) => hs(s1, s2, 50 + q, 4);
      const fin = Math.round(80 + h(0) * 50), hold = Math.round(500 + h(1) * 300), fout = Math.round(100 + h(2) * 70);
      const ribbons = [], nr = h(3) < 0.55 ? 3 : 2;
      for (let r = 0; r < nr; r++) {
        const g = (q) => hs(s1, s2 + r * 17, 70 + q, 5);
        ribbons.push({
          y0: 25 + h(4) * 6 - r * (5 + g(0) * 4), x0: 20 + g(1) * 120, hw: 45 + g(2) * 45, bright: r === 0 ? 1 : 0.6 + g(3) * 0.3,
          hgt: 13 + g(4) * 11 - r * 2,
          A1: 2 + g(5) * 3.5, k1: 0.035 + g(6) * 0.04, w1: (0.010 + g(7) * 0.012) * (g(8) < 0.5 ? -1 : 1), p1: g(9) * TAU,
          A2: 0.8 + g(10) * 1.6, k2: 0.11 + g(11) * 0.08, w2: 0.018 + g(12) * 0.02, p2: g(13) * TAU,
          kh: 0.05 + g(14) * 0.05, wh: 0.008 + g(15) * 0.01, ph: g(16) * TAU,
          rf: [0.55 + g(17) * 0.5, 1.3 + g(18) * 0.6, 2.4 + g(19) * 0.9], rw: [0.02 + g(20) * 0.03, -0.03 - g(21) * 0.03, 0.05 + g(22) * 0.05], rp: [g(23) * TAU, g(24) * TAU, g(25) * TAU],
          drift: (g(26) - 0.5) * 0.05,
        });
      }
      return { start, dur: fin + hold + fout, fin, fout, ribbons, violet: 0.6 + h(5) * 0.4 };
    }
    // auto events whose lifetime touches absolute frame fa (and manual triggers)
    function autoEvents(fa, out, kinds) {
      const R = SKY_RATES[state.skyRate] || SKY_RATES.rare;
      if (kinds.meteor) for (let k = Math.floor((fa - 110) / R.mSlot); k <= Math.floor(fa / R.mSlot); k++) {
        if (hs(k, 1, 1, 0) >= R.mP) continue;
        const st = k * R.mSlot + Math.floor(hs(k, 1, 2, 0) * R.mSlot);
        out.push({ kind: 1, ev: meteorFrom(k, 101, st) });
        if (hs(k, 1, 3, 0) < 0.2) out.push({ kind: 1, ev: meteorFrom(k, 202, st + Math.round(12 + hs(k, 1, 4, 0) * 50)) });  // sometimes two close together
      }
      if (kinds.shower) for (let k = Math.floor((fa - 300) / R.sSlot); k <= Math.floor(fa / R.sSlot); k++) {
        if (hs(k, 2, 1, 0) >= R.sP) continue;
        out.push({ kind: 2, ev: showerFrom(k, 303, k * R.sSlot + Math.floor(hs(k, 2, 2, 0) * (R.sSlot - 300))) });
      }
      if (kinds.aurora) for (let k = Math.floor((fa - 1150) / R.aSlot); k <= Math.floor(fa / R.aSlot); k++) {
        if (hs(k, 3, 1, 0) >= R.aP) continue;
        out.push({ kind: 3, ev: auroraFrom(k, 404, k * R.aSlot + Math.floor(hs(k, 3, 2, 0) * (R.aSlot - 1150))) });
      }
    }
    function triggerEvent(tr) {
      const s = tr.seed | 0;
      return tr.type === 'aurora' ? { kind: 3, ev: auroraFrom(s, 909, tr.start) } : tr.type === 'shower' ? { kind: 2, ev: showerFrom(s, 808, tr.start) } : { kind: 1, ev: meteorFrom(s, 707, tr.start) };
    }
    // schedule of auto events between two absolute frames (for statistics / tests)
    function skySchedule(f0, f1) {
      const R = SKY_RATES[state.skyRate] || SKY_RATES.rare, out = [];
      for (let k = Math.floor(f0 / R.mSlot) - 1; k * R.mSlot < f1; k++) if (hs(k, 1, 1, 0) < R.mP) {
        const st = k * R.mSlot + Math.floor(hs(k, 1, 2, 0) * R.mSlot); out.push({ type: 'meteor', start: st });
        if (hs(k, 1, 3, 0) < 0.2) out.push({ type: 'meteor', start: st + Math.round(12 + hs(k, 1, 4, 0) * 50) });
      }
      for (let k = Math.floor(f0 / R.sSlot) - 1; k * R.sSlot < f1; k++) if (hs(k, 2, 1, 0) < R.sP) { const e = showerFrom(k, 303, k * R.sSlot + Math.floor(hs(k, 2, 2, 0) * (R.sSlot - 300))); out.push({ type: 'shower', start: e.start, dur: e.dur, meteors: e.ms.length }); }
      for (let k = Math.floor(f0 / R.aSlot) - 1; k * R.aSlot < f1; k++) if (hs(k, 3, 1, 0) < R.aP) { const e = auroraFrom(k, 404, k * R.aSlot + Math.floor(hs(k, 3, 2, 0) * (R.aSlot - 1150))); out.push({ type: 'aurora', start: e.start, dur: e.dur }); }
      return out.filter(e => e.start >= f0 && e.start < f1).sort((a, b) => a.start - b.start);
    }

    // ---- drawing
    const METEOR_TINTS = [[1, 0.96, 0.86], [0.85, 0.92, 1], [1, 0.9, 0.7], [0.8, 1, 0.9]];
    function slopeGlyph(dx, dy) {
      const s = Math.abs(dy) / Math.max(1e-6, Math.abs(dx));
      if (s < 0.22) return '-';
      if (s > 1.7) return '|';
      return (dx > 0) === (dy > 0) ? '\\' : '/';
    }
    function drawMeteor(m, fa, env) {
      const age = fa - m.start; if (age < 0 || age >= m.dur) return;
      const tau = age / m.dur, travelled = m.speed * age;
      const b = m.bright * env * smooth(0, 0.18, tau) * (1 - smooth(0.62, 1, tau));
      if (b < 0.02) return;
      const hx = m.x0 + m.dx * travelled, hy = m.y0 + m.dy * travelled * 1;
      const L = Math.min(m.len * (0.4 + 0.6 * smooth(0, 0.35, tau)), travelled + 0.5);
      const col = mix3(METEOR_TINTS[Math.floor(m.tint * 4)], [1, 1, 1], 0.25), sg = slopeGlyph(m.dx, m.dy);
      const dl = Math.hypot(m.dx, m.dy * ASP), ux = m.dx / dl, uy = m.dy / dl;     // unit step of one column-width along the path
      let lastI = -1;
      const cells = [];
      for (let s = 0; s <= L; s += 0.45) {
        const x = Math.floor(hx - ux * s), y = Math.floor(hy - uy * s);
        if (x < 0 || y < 0 || x >= COLS || y >= ROWS) continue;
        const i = y * COLS + x; if (i === lastI) continue; lastI = i;
        cells.push([i, s / Math.max(L, 1e-6)]);
      }
      for (let k = cells.length - 1; k >= 0; k--) {                 // tail first, head last
        const [i, q] = cells[k]; if (!skyOK(i)) continue;
        const hv = hash(i, m.start, 3, 9), f = b * Math.pow(1 - q, 1.05);
        if (f < 0.05) continue;
        let ch;
        if (k === 0) {
          const sparkle = tau > m.spark && tau < m.spark + 0.12;
          ch = sparkle ? '✦' : m.head;
          setCell(i, ch, mix3(col, [1, 1, 1], sparkle ? 0.6 : 0.2), true);
          abg[i] = pack(mix3([0.03, 0.05, 0.10], col, (sparkle ? 0.55 : 0.32) * b));
          continue;
        }
        if (q < 0.3) ch = sg;
        else if (q < 0.65) ch = sg === '-' ? (hv < 0.5 ? '~' : '-') : (hv < 0.6 ? sg : '-');
        else ch = hv < 0.45 ? '.' : hv < 0.75 ? '\'' : '`';
        setCell(i, ch, mix3([0.10, 0.13, 0.26], col, Math.min(1, f * 1.15)), q < 0.35 && f > 0.45);
        if (q < 0.18) abg[i] = pack(mix3([0.03, 0.05, 0.10], col, 0.14 * f));
      }
    }
    // aurora: accumulated per cell over its ribbons, then turned into ray glyphs with dark cell fills
    const auR = new Float32Array(N), auG = new Float32Array(N), auB = new Float32Array(N), auI = new Float32Array(N);
    let auList = new Int32Array(4096), auN = 0;
    const AU_STOPS = [[0, [0.78, 1.00, 0.84]], [0.08, [0.25, 1.00, 0.50]], [0.34, [0.12, 0.95, 0.55]], [0.50, [0.12, 0.80, 0.80]], [0.66, [0.52, 0.40, 1.00]], [1.0, [0.95, 0.28, 0.80]]];
    function auColor(q, violet) {
      for (let k = 1; k < AU_STOPS.length; k++) if (q <= AU_STOPS[k][0]) {
        const [q0, c0] = AU_STOPS[k - 1], [q1, c1] = AU_STOPS[k], c = mix3(c0, c1, (q - q0) / (q1 - q0));
        return q > 0.5 ? mix3([0.12, 0.8, 0.8], c, violet) : c;
      }
      return AU_STOPS[AU_STOPS.length - 1][1];
    }
    let groundTint = null;
    function auroraLevel(a, fa, envLoop) {
      const age = fa - a.start; if (age < 0 || age >= a.dur) return 0;
      return smooth(0, a.fin, age) * (1 - smooth(a.dur - a.fout, a.dur, age)) * envLoop;
    }
    function drawAurora(a, fa, E) {
      if (E < 0.01) return 0;
      const t = fa - a.start;
      auN = 0;
      const addc = (i, I, c) => {
        if (auI[i] === 0) { if (auN >= auList.length) { const n2 = new Int32Array(auN * 2); n2.set(auList); auList = n2; } auList[auN++] = i; }
        auI[i] += I; auR[i] += c[0] * I; auG[i] += c[1] * I; auB[i] += c[2] * I;
      };
      for (const r of a.ribbons) {
        for (let x = 0; x < COLS; x++) {
          const ext = smooth(r.hw, r.hw * 0.45, Math.abs(x - r.x0 - r.drift * t));
          if (ext <= 0.01) continue;
          let ray = 0;
          for (let k = 0; k < 3; k++) ray += (0.5 + 0.5 * Math.sin(r.rf[k] * x + r.rw[k] * t + r.rp[k])) * (k === 0 ? 0.5 : k === 1 ? 0.3 : 0.2);
          ray = 0.3 + 0.85 * Math.pow(ray, 1.9) + 0.2 * hash(x, r.p1 * 1000 | 0, Math.floor(t / 9 + x * 0.37), 4);    // rays with dark gaps + fine streaks
          const patch = 0.45 + 0.55 * Math.pow(0.5 + 0.5 * Math.sin(0.043 * x - 0.0045 * t + r.ph) * Math.sin(0.017 * x + 0.003 * t + r.p2), 0.8);
          const B = E * ext * r.bright * ray * patch * 1.15;
          if (B < 0.03) continue;
          const yb = r.y0 + r.A1 * Math.sin(r.k1 * x + r.w1 * t + r.p1) + r.A2 * Math.sin(r.k2 * x - r.w2 * t + r.p2);
          const hgt = r.hgt * (0.62 + 0.24 * Math.sin(r.kh * x + r.wh * t + r.ph) + 0.3 * Math.min(1, ray - 0.3));   // bright rays reach higher
          const yTop = Math.max(0, Math.floor(yb - hgt)), yBot = Math.min(ROWS - 1, Math.floor(yb + 1.6));
          for (let y = yTop; y <= yBot; y++) {
            const i = y * COLS + x; if (layer[i] !== 0) continue;
            const d = yb - (y + 0.5);
            if (d < 0) { const I = B * 0.5 * (1 + d / 1.6); if (I > 0.01) addc(i, I, [1.0, 0.36, 0.6]); continue; }   // faint pink lower fringe
            const q = d / hgt;
            const prof = (q < 0.05 ? 0.85 + q / 0.05 * 0.6 : 1.45 * Math.exp(-1.45 * (q - 0.05))) * (1 - smooth(0.6, 1, q)) + 0.24 * smooth(0.42, 0.62, q) * (1 - smooth(0.82, 1, q));
            const pulse = 0.82 + 0.18 * Math.sin(0.09 * t - 0.75 * y + 0.4 * x);      // shimmer travelling up the rays
            addc(i, B * prof * pulse, auColor(q, a.violet));
          }
        }
      }
      let lit = 0;
      for (let n = 0; n < auN; n++) {
        const i = auList[n], I = auI[i], v = Math.min(1.2, I);
        const c = [Math.round(auR[i] / I * 24) / 24, Math.round(auG[i] / I * 24) / 24, Math.round(auB[i] / I * 24) / 24];   // quantised: fewer distinct colours to paint
        auI[i] = auR[i] = auG[i] = auB[i] = 0;
        if (sch[i] !== 32) continue;                                   // moon / hills / tree in front
        const hv = hash(i, 5, 11, 3), vq = Math.round(v * 16) / 16;
        const starHere = ach[i] !== 32;
        if (v < 0.2 && hv > v * 5.5) continue;                         // soft edges: thin out the faint glyphs
        let ch;
        if (v > 0.85) ch = '|'; else if (v > 0.6) ch = hv < 0.75 ? '|' : '!'; else if (v > 0.42) ch = hv < 0.6 ? '!' : '|';
        else if (v > 0.3) ch = hv < 0.6 ? ':' : '!'; else if (v > 0.19) ch = hv < 0.5 ? ';' : (hv < 0.8 ? ':' : '\'');
        else ch = hv < 0.5 ? '\'' : (hv < 0.8 ? '`' : '.');
        if (starHere && v < 0.45) {                                     // a star behind a thin curtain: keep it, dimmed and tinted
          setCell(i, ach[i], mix3(mix3(unpack(afg[i]), [0, 0, 0], 0.45), c, v), false);
        } else setCell(i, ch, tone([c[0] * (0.42 + 0.95 * vq), c[1] * (0.42 + 0.95 * vq), c[2] * (0.42 + 0.95 * vq)]), v > 0.62);
        if (v > 0.22) { const k = Math.min(1, (vq - 0.15) * 0.5); abg[i] = pack([0.03 * (1 - k) + c[0] * k, 0.05 * (1 - k) + c[1] * k, 0.10 * (1 - k) + c[2] * k * 0.95]); }
        lit++;
      }
      return lit;
    }
    // faint green light on the snow and hill crests (a fixed sparse set of glyph cells)
    function tintGround(E) {
      if (!groundTint) { groundTint = []; for (let i = 0; i < N; i++) if ((blayer[i] === 2 || blayer[i] === 3) && bch[i] !== 32 && hash(i, 3, 5, 8) < 0.55) groundTint.push(i); }
      const k = 0.22 * E;
      for (const i of groundTint) {
        if (layer[i] !== 2 && layer[i] !== 3) continue;
        const c = unpack(afg[i]);
        setCell(i, ach[i], [c[0] * (1 - k * 0.4), Math.min(1, c[1] + k * 0.55), c[2] + k * 0.15], (afg[i] & 0x1000000) !== 0);
      }
    }
    function drawSkyEvents(fa, ui) {
      if (ui && ui.noEvents) return;
      const loopL = ui && ui.loop ? Math.round(ui.loop) : state.skyLoop | 0, A = ui && ui.loopFrom != null ? Math.round(ui.loopFrom) : state.skyLoopFrom | 0;
      let t = fa;
      if (loopL > 0) t = A + (((fa - A) % loopL) + loopL) % loopL;       // loop-safe clip: events of [A, A+L) only
      const evs = [];
      if (state.skyEvents) autoEvents(t, evs, { meteor: true, shower: true, aurora: true });
      for (const tr of state.skyTriggers) if (tr.start <= t && t - tr.start < TRIGGER_LIFE[tr.type]) evs.push(triggerEvent(tr));   // expired ones cost nothing
      const inClip = (s, d) => loopL <= 0 || (s >= A && s + d <= A + loopL);
      const clipEnv = loopL > 0 ? smooth(0, 30, t - A) * smooth(0, 30, A + loopL - 1 - t) : 1;
      // aurora first (behind the meteors)
      let aE = 0;
      for (const e of evs) if (e.kind === 3) { const E = auroraLevel(e.ev, t, clipEnv); if (E > 0.01) { drawAurora(e.ev, t, E); aE = Math.max(aE, E); } }
      if (aE > 0.01) tintGround(aE);
      for (const e of evs) {
        if (e.kind === 1) { if (inClip(e.ev.start, e.ev.dur)) drawMeteor(e.ev, t, 1); }
        else if (e.kind === 2) {
          const sh = e.ev; if (t < sh.start || t >= sh.start + sh.dur + 30) continue;
          for (const m of sh.ms) if (inClip(m.start, m.dur)) drawMeteor(m, t, 1);
        }
      }
    }
    function trigger(type, start, seed) {
      if (!SKY_KIND[type]) return null;
      start = Math.round(+start || 0);
      const tr = { type, start, seed: seed == null ? (Math.imul(start + 1, 2654435761) ^ (state.skyTriggers.length * 40503)) >>> 0 : seed >>> 0 };
      state.skyTriggers = state.skyTriggers.concat([tr]).slice(-40);
      return tr;
    }
    // how far into an event the "now" buttons start it when the clock is paused, so a still frame shows it
    function eventLead(type) { return type === 'aurora' ? 150 : type === 'shower' ? 90 : 9; }

    const ach = new Uint16Array(N), afg = new Uint32Array(N), abg = new Int32Array(N);
    let aVersion = -1;
    const stamp = new Uint32Array(N); let curStamp = 0;
    let touched = new Int32Array(16384), nt = 0, prevTouched = new Int32Array(16384), npt = 0, drawList = new Int32Array(16384);
    const acc = new Float32Array(N * 3);
    const glows = [], sprites = [];
    let groundGlints = null;
    function touch(i) {
      if (stamp[i] !== curStamp) {
        stamp[i] = curStamp;
        if (nt >= touched.length) { const t2 = new Int32Array(touched.length * 2); t2.set(touched); touched = t2; }
        touched[nt++] = i;
        ach[i] = sch[i]; afg[i] = sfg[i]; abg[i] = sbg[i];
        acc[i * 3] = acc[i * 3 + 1] = acc[i * 3 + 2] = 0;
      }
    }
    function setCell(i, c, col, bold) { touch(i); ach[i] = typeof c === 'number' ? c : c.charCodeAt(0); afg[i] = pack(col) | (bold ? 0x1000000 : 0); }
    function addLight(cx, cy, rx, ry, col, k) {
      for (let y = Math.floor(cy - ry); y <= cy + ry; y++) for (let x = Math.floor(cx - rx); x <= cx + rx; x++) {
        if (x < 0 || y < 0 || x >= COLS || y >= ROWS) continue;
        const dx = (x - cx) / rx, dy = (y - cy) / ry, d2 = dx * dx + dy * dy;
        if (d2 >= 1) continue;
        const f = (1 - d2) * (1 - d2) * k, i = y * COLS + x; touch(i);
        acc[i * 3] += col[0] * f; acc[i * 3 + 1] += col[1] * f; acc[i * 3 + 2] += col[2] * f;
      }
    }
    const wave = (u, h, ph) => 0.5 + 0.5 * Math.sin(TAU * (u * h + ph));
    const isSkyish = (i) => layer[i] === 0 || layer[i] === 2 || (layer[i] === 1 && sch[i] === 32);
    function bulbIntensity(b, u) {
      const mode = state.lightMode === 'mixed' ? b.pattern : state.lightMode;
      switch (mode) {
        case 'chase': { const ph = ((b.idx / 4 - u * H(0.9)) % 1 + 1) % 1; return 0.12 + 0.88 * Math.pow(0.5 + 0.5 * Math.cos(TAU * ph), 3); }
        case 'twinkle': {
          const slots = H(1.5), sl = u * slots, s0 = Math.floor(sl), fr = sl - s0;
          const a = hash(b.sid * 997 + b.idx, s0 % slots, 5, 1) > 0.38 ? 1 : 0.1, bb = hash(b.sid * 997 + b.idx, (s0 + 1) % slots, 5, 1) > 0.38 ? 1 : 0.1;
          return mix(a, bb, smooth(0.6, 1, fr));
        }
        case 'pulse': return 0.15 + 0.85 * Math.pow(wave(u, H(0.25), (b.idx % 2) * 0.5), 1.5);
        case 'steady': return 1;
        default: return 0.78 + 0.22 * wave(u, H(2.0) + b.sp, b.ph);
      }
    }
    function bulbColor(b) {
      if (state.lightColors === 'warm') return WARM;
      if (state.lightColors === 'ice') return b.idx % 3 === 0 ? [1, 1, 1] : hex('#8fd3ff');
      if (state.lightColors === 'gold') return b.idx % 2 ? hex('#ffc94a') : hex('#ffe9b0');
      return b.pattern === 'warm' && state.lightMode === 'mixed' ? WARM : BULB_COLS[(b.idx + b.sid) % BULB_COLS.length];
    }

    function yawAt(fi) { return state.spin ? state.yaw + TAU * (((fi % NFRAMES) + NFRAMES) % NFRAMES) / NFRAMES : state.yaw; }
    function frame(fi, ui) {
      const fa = Math.round(fi) || 0;                                   // absolute frame: sky events never repeat
      fi = ((fa % NFRAMES) + NFRAMES) % NFRAMES;                        // everything else loops every NFRAMES
      const u = fi / NFRAMES, t = fi / FPS;
      ensure(yawAt(fi));
      if (!groundGlints) { groundGlints = []; for (let i = 0; i < N; i++) if (blayer[i] === 3 && bLIT[i] > 0.55 && hash(i, 7, 7, 7) < 0.05) groundGlints.push({ i, ph: hash(i, 1, 1, 1), h: 1 + Math.floor(hash(i, 2, 2, 2) * 3) }); }
      if (aVersion !== version) { ach.set(sch); afg.set(sfg); abg.set(sbg); aVersion = version; npt = 0; }
      for (let n = 0; n < npt; n++) { const i = prevTouched[n]; ach[i] = sch[i]; afg[i] = sfg[i]; abg[i] = sbg[i]; }
      curStamp = (curStamp + 1) >>> 0 || 1;
      nt = 0; glows.length = 0; sprites.length = 0;

      // sky stars
      for (const s of skyStars) {
        const i = s.y * COLS + s.x;
        if (layer[i] !== 0 || sch[i] !== 32) continue;
        const b = 0.2 + 0.8 * Math.pow(wave(u, s.sp * H(0.25), s.ph), 2.5) * (0.35 + 0.65 * s.m);
        setCell(i, b > 0.8 ? (s.m > 0.85 ? '✦' : '+') : b > 0.5 ? '*' : b > 0.3 ? '·' : '.', mix3([0.22, 0.27, 0.48], [1, 0.97, 0.9], b), b > 0.8);
      }
      // sky events: shooting stars, star showers, aurora (absolute-time schedule)
      drawSkyEvents(fa, ui);
      // snow
      const snowN = snowCount.map(c => Math.round(c * clamp(state.snow, 0, 1)));
      const seen = [0, 0, 0];
      function flakePos(f) {
        let y, x, alpha = 1;
        if (f.mode === 'wrap') { y = ((f.y0 + u * f.kk * f.wrap) % f.wrap + f.wrap) % f.wrap - 3; x = f.x0 + f.drift * (y / f.wrap); }
        else { const q = (u + f.ph) % 1; y = f.y0 + q * f.path; x = f.x0 + f.drift * q; alpha = smooth(0, 0.12, q) * smooth(1, 0.85, q); }
        x += f.swayA * Math.sin(TAU * (u * f.swayH + f.ph));
        return [((x % COLS) + COLS) % COLS, y, alpha];
      }
      function drawSnow(f) {
        const [x, y, alpha] = flakePos(f);
        const ix = Math.floor(x), iy = Math.floor(y);
        if (iy < 0 || iy >= ROWS) return;
        const i = iy * COLS + ix;
        if (f.layer === 0 && !(isSkyish(i) || (layer[i] === 3 && iy < 84))) return;
        const fr = y - iy, b = alpha * f.b;
        if (b < 0.08) return;
        const under = unpack(ach[i] === 32 ? 0x0b1430 : afg[i]);
        setCell(i, fr < 0.34 ? '\'' : fr < 0.67 ? '·' : '.', mix3(under, f.col, b), false);
      }
      for (const f of SNOW) if (f.layer === 0 && seen[0]++ < snowN[0]) drawSnow(f);
      // lights
      if (state.lights) {
        const br = clamp(state.brightness, 0, 1.6);
        for (const b of bulbs) {
          const I = bulbIntensity(b, u) * br, bc = bulbColor(b);
          setCell(b.i, I > 0.45 ? '●' : 'o', mix3(mix3(bc, [0, 0, 0], 0.6), mix3(bc, [1, 1, 1], 0.35), Math.min(1, I)), I > 0.45);
          if (I > 0.2) {
            addLight(b.x + 0.5, b.y + 0.5, 4.2, 2.4, bc, 0.55 * I);
            glows.push([b.x, b.y, 3.2, Math.round(bc[0] * 255), Math.round(bc[1] * 255), Math.round(bc[2] * 255), 0.30 * Math.min(1.3, I)]);
          }
        }
      } else for (const b of bulbs) setCell(b.i, 'o', [0.25, 0.26, 0.24], false);
      // tinsel shimmer
      for (const tc of tinselCells) {
        const g = Math.pow(Math.max(0, Math.sin(TAU * (tc.pos / 23 - u * H(0.35) + tc.ph * 0.15))), 10);
        const k = Math.min(1, g + Math.pow(wave(u, H(1.1), tc.ph), 14) * 0.8);
        if (k < 0.03) continue;
        setCell(tc.i, !tc.fringe && k > 0.75 ? '*' : tc.ch, mix3(tc.base, [1, 1, 0.92], k * 0.8), k > 0.4);
      }
      // ornament + icicle glints
      for (const gc of glintCells) {
        const k = Math.pow(wave(u, H(0.3), gc.ph), 24);
        if (k < 0.05) continue;
        setCell(gc.i, k > 0.6 ? (gc.ice ? '+' : '✦') : sch[gc.i], mix3(unpack(sfg[gc.i]), [1, 1, 1], k), true);
        if (k > 0.5) glows.push([gc.i % COLS, (gc.i / COLS) | 0, 2.2, 255, 255, 255, 0.25 * k]);
      }
      // ground sparkles
      for (const g of groundGlints) {
        if (layer[g.i] !== 3) continue;
        const k = Math.pow(wave(u, g.h * H(0.2), g.ph), 30);
        if (k < 0.1) continue;
        setCell(g.i, k > 0.6 ? '+' : '·', mix3(unpack(sfg[g.i] || 0x8090b0), [1, 1, 1], k), k > 0.6);
      }
      // star topper: shimmer sweep, breathing rays, halo
      {
        const br = 0.75 + 0.25 * wave(u, H(0.25), 0), sweep = (u * H(0.2)) % 1;
        for (const sc of starCells) {
          const x = sc.i % COLS, y = (sc.i / COLS) | 0;
          const d = ((x - STAR.cx) / ASP + (y - STAR.cy)) / (STAR.R * 2.5) + 0.5;
          const sw = Math.pow(Math.max(0, 1 - Math.abs(d - (sweep * 1.6 - 0.3)) * 5), 2);
          if (sw < 0.05) continue;
          setCell(sc.i, sc.ch, mix3(sc.base, [1, 1, 0.9], sw * 0.85), true);
        }
        for (const r of RAYS) {
          const pul = r.main ? wave(u, H(0.25), 0) : wave(u, H(0.25), 0.5);
          const len = r.len * (0.55 + 0.45 * pul), dx = Math.cos(r.a), dy = Math.sin(r.a), g = dirGlyph(r.a);
          for (let q = STAR.R * 0.95; q < STAR.R + len; q += 0.5) {
            const x = Math.floor(STAR.cx + dx * q * ASP), y = Math.floor(STAR.cy + dy * q);
            if (x < 0 || y < 0 || x >= COLS || y >= ROWS) continue;
            const i = y * COLS + x;
            if (!isSkyish(i)) continue;
            const f = 1 - (q - STAR.R) / len, b = f * (r.main ? 1 : 0.8) * (0.6 + 0.4 * pul);
            if (b < 0.06) continue;
            setCell(i, b > 0.5 ? g : f > 0.25 ? (g === '|' ? ':' : g === '-' ? '-' : '.') : '.', mix3([0.10, 0.12, 0.25], [1.0, 0.88, 0.55], b), b > 0.6);
          }
        }
        glows.push([STAR.cx, STAR.cy, 26, 255, 205, 120, 0.20 * br]);
        glows.push([STAR.cx, STAR.cy, 9, 255, 240, 200, 0.35 * br]);
      }
      if (ui) for (const key of ['hover', 'selected']) {
        const id = ui[key]; if (!id || (key === 'hover' && id === ui.selected)) continue;
        const cells = ownerCells.get(id), box = ornBox.get(id); if (!cells || !box) continue;
        const sel = key === 'selected', k = sel ? 0.32 + 0.18 * Math.sin(TAU * fi / 12) : 0.22;
        for (const i of cells) { touch(i); if (ach[i] !== 32) afg[i] = pack(mix3(unpack(afg[i]), [1, 0.97, 0.85], k)) | 0x1000000; }
        const bx = box.shape === 'rect' ? box.x + box.w / 2 : box.x, by = box.shape === 'rect' ? box.y + box.h / 2 : box.y;
        glows.push([bx - 0.5, by - 0.5, (box.shape === 'rect' ? box.h / 2 : box.ry) * 2.4, 255, 225, 150, sel ? 0.40 + 0.12 * Math.sin(TAU * fi / 12) : 0.26]);
        sprites.push(Object.assign({}, box, { color: sel ? 0xf3c94f : 0xe9edf7, alpha: sel ? 0.95 : 0.55, dash: sel ? [7, 5] : [3, 5], width: sel ? 2.5 : 1.5 }));
      }
      for (const f of SNOW) if (f.layer === 1 && seen[1]++ < snowN[1]) drawSnow(f);
      // near flakes: off-grid sprites
      for (const f of SNOW) {
        if (f.layer !== 2 || seen[2]++ >= snowN[2]) continue;
        const [x, y, alpha] = flakePos(f);
        if (y < -2 || y > ROWS + 1 || alpha * f.b < 0.05) continue;
        sprites.push({ x, y, ch: '*', color: pack(mix3([0.6, 0.65, 0.8], f.col, alpha * f.b)), size: f.size, alpha: alpha * f.b });
      }
      // additive light on touched cells
      for (let n = 0; n < nt; n++) {
        const i = touched[n], o = i * 3, ar = acc[o], ag = acc[o + 1], ab = acc[o + 2];
        if (ar + ag + ab < 0.004) continue;
        if (ach[i] !== 32) { const c = unpack(afg[i]); afg[i] = pack(tone([c[0] + ar * 0.9, c[1] + ag * 0.9, c[2] + ab * 0.9])) | (afg[i] & 0x1000000); }
        if (abg[i] >= 0) { const bg = unpack(abg[i]); abg[i] = pack([bg[0] + ar * 0.22, bg[1] + ag * 0.22, bg[2] + ab * 0.22]); }
      }
      // brush cursor (ui only): cell-aligned, drawn last so it shows the exact colours that will be painted
      if (ui && ui.brush) {
        const b = ui.brush, pr = brushProfile(b.kind, b.color, b.width), bx = Math.floor(b.col), by = Math.floor(b.row);
        for (const q of pr.cells) {
          const x = bx + q.dx, y = by + q.dy; if (x < 0 || y < 0 || x >= COLS || y >= ROWS) continue;
          const i = y * COLS + x; setCell(i, q.ch, unpack(q.color), q.bold);
          abg[i] = BRUSH_BACK;                 // dark backing so the cursor's outline reads over busy branches; glyphs/colours are the painted ones
        }
        if (pr.glow && bx >= 0 && by >= 0 && bx < COLS && by < ROWS) glows.push([bx, by, 3.2, pr.glow[0], pr.glow[1], pr.glow[2], 0.45]);
      }
      const tmp = prevTouched; prevTouched = touched; touched = tmp; npt = nt;
      // the renderer only needs cells that differ from the static layer (light falloff touches many cells it leaves unchanged)
      if (drawList.length < npt) drawList = new Int32Array(prevTouched.length);
      let nd = 0;
      for (let n = 0; n < npt; n++) { const i = prevTouched[n]; if (ach[i] !== sch[i] || afg[i] !== sfg[i] || abg[i] !== sbg[i]) drawList[nd++] = i; }
      return { ch: ach, fg: afg, bg: abg, touched: drawList.subarray(0, nd), glows: glows.slice(), sprites: sprites.slice(), index: fi, t, version, yaw: composedYaw };
    }
    function toText(fr) {
      const lines = [];
      for (let y = 0; y < ROWS; y++) { let s = ''; for (let x = 0; x < COLS; x++) s += String.fromCharCode(fr.ch[y * COLS + x]); lines.push(s.replace(/\s+$/, '')); }
      return lines.join('\n');
    }

    // ================================================================ PUBLIC API
    function set(patch) {
      let rebuild = false;
      for (const k in patch) {
        if (!(k in state) || state[k] === patch[k]) continue;
        let v = patch[k];
        if (k === 'tinselWidth') v = clamp(Math.round(v) || 1, 1, 5);
        else if (k === 'tinselColor') { v = normHex(v); if (!v) continue; }                 // bad values are ignored
        else if (k === 'prehungColor') { v = v === 'classic' || TINSEL_COLS[v] ? v : normHex(v); if (!v) continue; }
        else if (k === 'skyEvents') v = !!v;
        else if (k === 'skyRate') { if (!SKY_RATES[v]) continue; }
        else if (k === 'skyLoop' || k === 'skyLoopFrom') { v = Math.max(k === 'skyLoop' ? 0 : -1e12, Math.round(+v) || 0); }
        else if (k === 'skyTriggers') { if (!Array.isArray(v)) continue; v = v.filter(e => e && SKY_KIND[e.type] && isFinite(e.start)).map(e => ({ type: e.type, start: Math.round(e.start), seed: (e.seed >>> 0) })).slice(-40); }
        if (state[k] === v) continue;
        state[k] = v;
        if (k === 'messy') rebuild = true;
        if (k === 'yaw' || k === 'tinsel' || k === 'icicles' || k === 'strung' || k === 'tinselWidth' || k === 'prehungColor') dirty = true;
      }
      if (rebuild) { buildCloud(); reanchor(); dirty = true; }
    }
    function reanchor() {
      const Pt = new Float64Array(8);
      for (const it of ornaments) { if (it.tier == null) continue; tierP(tiers[it.tier], it.phi, Math.min(it.s, 0.98), Pt); it.local = [Pt[0], Pt[1], Pt[2]]; }
    }
    function findAnchor(type, r, col, row) {
      if (isNaN(composedYaw)) ensure(state.yaw); else if (dirty) ensure(composedYaw);
      const ax = Math.floor(col), ay = Math.floor(row - hangDrop({ type, r }));
      let best = -1, bd = 1e9;
      for (let dy = -3; dy <= 3; dy++) for (let dx = -4; dx <= 4; dx++) {
        const x = ax + dx, y = ay + dy; if (x < 0 || y < 0 || x >= COLS || y >= ROWS) continue;
        const i = y * COLS + x; if (sidx[i] < 0 || CM[sidx[i]] !== 1) continue;
        const d = dx * dx / (ASP * ASP) + dy * dy - 0.35 * zb[i]; if (d < bd) { bd = d; best = i; }
      }
      return best < 0 ? -1 : sidx[best];
    }
    const specType = (spec) => TEMPLATES[spec.type] ? spec.type : 'bauble';
    // drop an ornament whose centre is at screen cell (col,row): anchors it on the branch surface above
    function addOrnament(spec, col, row) {
      const type = specType(spec), r = type === 'bauble' ? (spec.r || 2) : 0;
      const n = findAnchor(type, r, col, row);
      if (n < 0) return null;
      const it = { id: nextId++, type, local: [CXs[n], CYs[n], CZs[n]], tier: CK[n], phi: CPHI[n], s: CS[n], rad: type === 'bauble' ? r + 1.4 : 3.2,
        r, color: spec.color || (type === 'bauble' ? 'red' : TEMPLATES[type].a), band: !!spec.band, stripes: !!spec.stripes, dots: !!spec.dots };
      ornaments.push(it); dirty = true;
      return it;
    }
    // outline (shape sprites) of where addOrnament(spec, col, row) would hang the ornament, or null
    function snapPreview(spec, col, row) {
      const type = specType(spec), r = type === 'bauble' ? (spec.r || 2) : 0;
      const n = findAnchor(type, r, col, row);
      if (n < 0) return null;
      const sp = ornamentScreen({ type, r, local: [CXs[n], CYs[n], CZs[n]] }, composedYaw);
      const hook = { shape: 'dot', x: sp.cx, y: Math.floor(sp.row) + 0.5, r: 0.28 };
      if (type === 'bauble') return r >= 1.2 ? [{ shape: 'ring', x: sp.cx, y: sp.cy, rx: r * ASP + 0.35, ry: r + 0.3 }, hook] : [{ shape: 'ring', x: sp.cx, y: Math.floor(sp.cy) + 0.5, rx: 2.3, ry: 1.2 }, hook];
      const tp = TEMPLATES[type], h = tp.rows.length, w = Math.max(...tp.rows.map(q => q.length));
      const x0 = Math.round(sp.cx - w / 2), y0 = Math.round(sp.cy - h / 2);
      return [{ shape: 'rect', x: x0 - 0.35, y: y0 - 0.35, w: w + 0.7, h: h + 0.7 }, hook];
    }
    function beginStrand(kind, color, width) { const st = { id: strandSeq++, kind: kind === 'lights' ? 'lights' : 'tinsel', color: kind === 'lights' ? (color || 'gold') : tinselSpec(color || 'gold'), width: clamp(Math.round(width || state.tinselWidth) || 1, 1, 5), pts: [] }; userStrands.push(st); return st; }
    // add the branch point under screen cell (col,row) to a strand being painted (uses the last composed view)
    function extendStrand(st, col, row) {
      if (isNaN(composedYaw)) ensure(state.yaw);
      let best = -1, bd = 1e9; const ax = Math.floor(col), ay = Math.floor(row);
      for (let dy = -1; dy <= 1; dy++) for (let dx = -2; dx <= 2; dx++) {
        const x = ax + dx, y = ay + dy; if (x < 0 || y < 0 || x >= COLS || y >= ROWS) continue;
        const i = y * COLS + x; if (sidx[i] < 0 || CM[sidx[i]] !== 1) continue;
        const d = dx * dx / (ASP * ASP) + dy * dy; if (d < bd) { bd = d; best = sidx[i]; }
      }
      if (best < 0) return false;
      let phi = Math.atan2(CZs[best], CXs[best]);
      const r = Math.hypot(CXs[best], CZs[best]) + 1.0, y = CYs[best] - 0.25;
      const last = st.pts[st.pts.length - 1];
      if (last) {
        while (phi - last[0] > Math.PI) phi -= TAU;
        while (phi - last[0] < -Math.PI) phi += TAU;
        if (Math.hypot((phi - last[0]) * (r + last[2]) / 2, y - last[1]) < 1.2) return false;
      }
      st.pts.push([phi, y, r]); st.geom = null; dirty = true;
      return true;
    }
    function endStrand(st) { if (st.pts.length < 2) { const k = userStrands.indexOf(st); if (k >= 0) userStrands.splice(k, 1); } dirty = true; }
    function undoStrand() { userStrands.pop(); dirty = true; }
    function clearStrands() { userStrands = []; dirty = true; }
    function setOrnament(it, patch) { Object.assign(it, patch); dirty = true; }
    function pick(col, row) {
      const x = clamp(Math.floor(col), 0, COLS - 1), y = clamp(Math.floor(row), 0, ROWS - 1);
      const id = owner[y * COLS + x];
      return id > 0 ? ornaments.find(o => o.id === id) || null : null;
    }
    function isTree(col, row) { const x = Math.floor(col), y = Math.floor(row); if (x < 0 || y < 0 || x >= COLS || y >= ROWS) return false; return sidx[y * COLS + x] >= 0 || layer[y * COLS + x] === 7; }
    function removeOrnament(it) { const k = ornaments.indexOf(it); if (k >= 0) { ornaments.splice(k, 1); dirty = true; } }
    function clearOrnaments() { ornaments = []; dirty = true; }
    // glyph sprite of an ornament (for drag ghosts and the palette): [{dx,dy,ch,color,bg}]
    // glyph sprite of an ornament (for drag ghosts and the palette): [{dx,dy,ch,color,bg}] — same cells as on the tree
    function previewOrnament(spec) {
      const type = TEMPLATES[spec.type] ? spec.type : 'bauble';
      if (type === 'bauble') {
        const it = { r: spec.r || 2, color: spec.color || 'red', band: !!spec.band, stripes: !!spec.stripes, dots: !!spec.dots, id: 0 };
        return baubleCells(it, 0.5, 0.5, 1).map(q => ({ dx: q.x, dy: q.y, ch: q.ch, color: pack(q.c), bg: q.bg }));
      }
      const t = templateCells(type, spec.color, 1);
      return t.cells.map(q => ({ dx: q.x - (t.w >> 1), dy: q.y - (t.h >> 1), ch: q.ch, color: pack(q.c), bg: q.bg }));
    }

    // ---------------------------------------------------------------- init
    buildCloud();
    splatTreeShadow(0);
    buildGround(); buildBasket(); buildGifts();
    shadeBackground();
    autoDecorate(opts.ornaments == null ? 64 : opts.ornaments);

    return {
      cols: COLS, rows: ROWS, aspect: ASP, fps: FPS, period: PERIOD, frames: NFRAMES,
      state, set, frame, toText, yawAt,
      trigger, eventLead, skySchedule,
      skyEventInfo: (type, start, seed) => { const e = triggerEvent({ type, start: Math.round(start), seed: seed >>> 0 }).ev; return type === 'shower' ? { start: e.start, dur: e.dur, side: e.side, meteors: e.ms.map(m => ({ start: m.start, dur: m.dur, x0: m.x0, y0: m.y0, dx: m.dx, dy: m.dy, speed: m.speed, len: m.len, bright: m.bright })) } : JSON.parse(JSON.stringify(e)); },
      triggerShootingStar: (start, seed) => trigger('meteor', start, seed), triggerShower: (start, seed) => trigger('shower', start, seed), triggerAurora: (start, seed) => trigger('aurora', start, seed),
      get ornaments() { return ornaments; },
      addOrnament, snapPreview, setOrnament, beginStrand, extendStrand, endStrand, undoStrand, clearStrands,
      get strands() { return userStrands; },
      removeOrnament, clearOrnaments, restoreOrnament: (it) => { ornaments.push(it); dirty = true; }, autoDecorate: (n) => autoDecorate(n || 64), pick, isTree, previewOrnament, brushProfile, tinselRGB, normHex,
      coverage: (yaw) => { ensure(yaw == null ? state.yaw : yaw); return ornaments.map(it => [it.id, it.type, (ownerCells.get(it.id) || []).length, ornVis.get(it.id) || 0]); },
      types: ORNAMENT_TYPES, colors: Object.keys(ORN_COLORS),
      stats: () => ({ samples: NS, bulbs: bulbs.length, tinsel: tinselCells.length, glints: glintCells.length, ornaments: ornaments.length, version, composeMs: lastComposeMs }),
      get static() { return { ch: sch, fg: sfg, bg: sbg, layer }; },
      // read-only view of engine internals for tools/dump_golden.js (golden fixtures for the Rust port); never used by the page
      get debug() {
        const cl = (a) => a.subarray(0, NS);
        return {
          NS, tiers,
          CXs: cl(CXs), CYs: cl(CYs), CZs: cl(CZs), CNX: cl(CNX), CNY: cl(CNY), CNZ: cl(CNZ), CS: cl(CS), CH: cl(CH),
          CTONE: cl(CTONE), CW: cl(CW), CPHI: cl(CPHI), CSX: cl(CSX), CSY: cl(CSY), CSZ: cl(CSZ), CK: cl(CK), CM: cl(CM),
          smap, bch, bfg, bbg, blayer, bzb, bLIT,
          fns: { hash, rng, pack, unpack, tone, lum, palette, tinselBase, normHex, tinselRGB, hex, tone1, clamp, smooth, mix, mix3, norm3 },
        };
      },
    };
  }

  // ------------------------------------------------------------------ renderer
  // Draws exactly what frame(i) describes: grid cells (glyph + optional bg tint), bloom glows,
  // then off-grid sprites. A GIF exporter can call renderer.draw(i) and read the canvas.
  function createRenderer(T, canvas, o) {
    o = o || {};
    const CW = o.cellW || 12, CH = o.cellH || 20;
    const W = T.cols * CW, Hh = T.rows * CH, NN = T.cols * T.rows;
    canvas.width = W; canvas.height = Hh;
    const ctx = canvas.getContext('2d');
    const mk = () => { const c = document.createElement('canvas'); c.width = W; c.height = Hh; return c; };
    const sky = mk(), stat = mk(), sctx = stat.getContext('2d');
    const family = o.family || '"JetBrains Mono", ui-monospace, "DejaVu Sans Mono", Menlo, Consolas, monospace';
    const fontFor = (bold, scale) => (bold ? '700 ' : '400 ') + (CH * 0.96 * (scale || 1)).toFixed(1) + 'px ' + family;
    const rgbCache = new Map();
    const rgb = (p) => { p &= 0xffffff; let s = rgbCache.get(p); if (s === undefined) { if (rgbCache.size > 8192) rgbCache.clear(); s = '#' + p.toString(16).padStart(6, '0'); rgbCache.set(p, s); } return s; };
    const pch = new Uint16Array(NN), pfg = new Uint32Array(NN), pbg = new Int32Array(NN);
    let paintedVersion = -1, fullPaint = true;
    (function paintSky() {
      const g = sky.getContext('2d');
      const lg = g.createLinearGradient(0, 0, 0, Hh);
      lg.addColorStop(0, '#03050f'); lg.addColorStop(0.45, '#0a1230'); lg.addColorStop(0.70, '#17244c'); lg.addColorStop(0.78, '#1d2b57'); lg.addColorStop(1, '#0b1026');
      g.fillStyle = lg; g.fillRect(0, 0, W, Hh);
      const mx = 136 * CW, my = 13 * CH, rg = g.createRadialGradient(mx, my, CH * 2, mx, my, CH * 22);
      rg.addColorStop(0, 'rgba(190,205,255,0.20)'); rg.addColorStop(1, 'rgba(190,205,255,0)'); g.fillStyle = rg; g.fillRect(0, 0, W, Hh);
      const tg = g.createRadialGradient(80 * CW, 52 * CH, CH * 4, 80 * CW, 52 * CH, CH * 55);
      tg.addColorStop(0, 'rgba(255,190,110,0.10)'); tg.addColorStop(1, 'rgba(255,190,110,0)'); g.fillStyle = tg; g.fillRect(0, 0, W, Hh);
    })();
    function drawCell(g, i, ch, fg, bg) {
      const x = (i % T.cols) * CW, y = ((i / T.cols) | 0) * CH;
      if (bg >= 0) { g.fillStyle = rgb(bg); g.fillRect(x, y, CW, CH); }
      if (ch !== 32) {
        const f = fontFor((fg & 0x1000000) !== 0);
        if (g._f !== f) { g.font = f; g._f = f; }
        g.fillStyle = rgb(fg);
        g.fillText(String.fromCharCode(ch), x + CW / 2, y + CH * 0.54);
      }
    }
    // repaint only the static cells that changed since the last paint (cheap for rotation / drops).
    // base = sky + cell tints; stat = base + glyphs. Animated cells are restored from base.
    const base = mk(), bctx = base.getContext('2d');
    const chg = new Int32Array(NN), mark = new Uint8Array(NN);
    function syncStatic() {
      const S = T.static;
      if (fullPaint) { bctx.drawImage(sky, 0, 0); sctx.drawImage(sky, 0, 0); pch.fill(0); pfg.fill(0); pbg.fill(-2); fullPaint = false; }
      mark.fill(0);
      for (let i = 0; i < NN; i++) if (S.ch[i] !== pch[i] || S.fg[i] !== pfg[i] || S.bg[i] !== pbg[i]) mark[i] = 1;
      let n = 0;
      for (let i = 0; i < NN; i++) if (mark[i]) chg[n++] = i;
      if (n > NN * 0.1) {                         // a new view angle: repaint the static layers whole (fewer canvas calls than per cell)
        bctx.drawImage(sky, 0, 0);
        for (let i = 0; i < NN; i++) { const b = S.bg[i]; if (b >= 0) { bctx.fillStyle = rgb(b); bctx.fillRect((i % T.cols) * CW, ((i / T.cols) | 0) * CH, CW, CH); } pch[i] = S.ch[i]; pfg[i] = S.fg[i]; pbg[i] = b; }
        sctx.drawImage(base, 0, 0);
        sctx.textAlign = 'center'; sctx.textBaseline = 'middle';
        for (let pass = 0; pass < 2; pass++) {
          sctx.font = fontFor(pass === 1); let last = '';
          for (let i = 0; i < NN; i++) {
            const ch = S.ch[i], fg = S.fg[i];
            if (ch === 32 || ((fg & 0x1000000) !== 0) !== (pass === 1)) continue;
            const c = rgb(fg); if (c !== last) { sctx.fillStyle = c; last = c; }
            sctx.fillText(String.fromCharCode(ch), (i % T.cols) * CW + CW / 2, ((i / T.cols) | 0) * CH + CH * 0.54);
          }
        }
        return;
      }
      for (let k = 0; k < n; k++) {
        const i = chg[k], x = (i % T.cols) * CW, y = ((i / T.cols) | 0) * CH;
        bctx.drawImage(sky, x, y, CW, CH, x, y, CW, CH);
        if (S.bg[i] >= 0) { bctx.fillStyle = rgb(S.bg[i]); bctx.fillRect(x, y, CW, CH); }
        pch[i] = S.ch[i]; pfg[i] = S.fg[i]; pbg[i] = S.bg[i];
      }
      sctx.textAlign = 'center'; sctx.textBaseline = 'middle';
      for (let k = 0; k < n; k++) { const i = chg[k], x = (i % T.cols) * CW, y = ((i / T.cols) | 0) * CH; sctx.drawImage(base, x, y, CW, CH, x, y, CW, CH); }
      for (let pass = 0; pass < 2; pass++) {
        sctx.font = fontFor(pass === 1);
        for (let k = 0; k < n; k++) {
          const i = chg[k], ch = S.ch[i], fg = S.fg[i];
          if (ch === 32 || ((fg & 0x1000000) !== 0) !== (pass === 1)) continue;
          sctx.fillStyle = rgb(fg);
          sctx.fillText(String.fromCharCode(ch), (i % T.cols) * CW + CW / 2, ((i / T.cols) | 0) * CH + CH * 0.54);
        }
      }
    }
    function drawShape(g, s) {
      g.save();
      g.globalAlpha = s.alpha == null ? 1 : s.alpha;
      g.strokeStyle = g.fillStyle = rgb(s.color == null ? 0xffffff : s.color);
      g.lineWidth = s.width || 2; g.setLineDash(s.dash || []);
      g.shadowColor = 'rgba(0,0,0,0.7)'; g.shadowBlur = 4;
      g.beginPath();
      if (s.shape === 'ring') { g.ellipse(s.x * CW, s.y * CH, s.rx * CW, s.ry * CH, 0, 0, Math.PI * 2); g.stroke(); }
      else if (s.shape === 'rect') { if (g.roundRect) g.roundRect(s.x * CW, s.y * CH, s.w * CW, s.h * CH, CW * 0.8); else g.rect(s.x * CW, s.y * CH, s.w * CW, s.h * CH); g.stroke(); }
      else if (s.shape === 'dot') { g.arc(s.x * CW, s.y * CH, (s.r || 0.3) * CW, 0, Math.PI * 2); g.fill(); }
      g.restore();
    }
    let keys = new Float64Array(4096);
    function draw(fi, extraSprites, ui) {
      const fr = T.frame(fi, ui), S = T.static;
      if (fr.version !== paintedVersion) { syncStatic(); paintedVersion = fr.version; }
      ctx.globalCompositeOperation = 'source-over'; ctx.globalAlpha = 1;
      ctx.drawImage(stat, 0, 0);
      ctx.textAlign = 'center'; ctx.textBaseline = 'middle'; ctx._f = null;
      // animated cells, batched: restore from base, then fills, then regular glyphs, then bold glyphs (one font switch each)
      const tl = fr.touched, nT = tl.length;
      if (keys.length < nT) keys = new Float64Array(nT * 2);
      // restore from base only where no opaque fill covers the cell, merged into runs along each row
      let nk = 0;
      for (let n = 0; n < nT; n++) { const i = tl[n], b = fr.bg[i]; if (b < 0 || b === S.bg[i]) keys[nk++] = i; }
      let ks = keys.subarray(0, nk).sort();
      for (let n = 0; n < nk;) {
        const i0 = ks[n]; let m = n + 1; const row = (i0 / T.cols) | 0;
        while (m < nk && ks[m] === ks[m - 1] + 1 && ((ks[m] / T.cols) | 0) === row) m++;
        const x = (i0 % T.cols) * CW, y = row * CH, w = (m - n) * CW; ctx.drawImage(base, x, y, w, CH, x, y, w, CH); n = m;
      }
      // fills, sorted by colour (fewer fillStyle changes)
      let last = -1; nk = 0;
      for (let n = 0; n < nT; n++) { const i = tl[n], b = fr.bg[i]; if (b >= 0 && b !== S.bg[i]) keys[nk++] = (b & 0xffffff) * 32768 + i; }
      ks = keys.subarray(0, nk).sort();
      for (let n = 0; n < nk; n++) {
        const k = ks[n], col = Math.floor(k / 32768), i = k - col * 32768;
        if (col !== last) { ctx.fillStyle = rgb(col); last = col; }
        ctx.fillRect((i % T.cols) * CW, ((i / T.cols) | 0) * CH, CW, CH);
      }
      for (let pass = 0; pass < 2; pass++) {
        ctx.font = fontFor(pass === 1); nk = 0; last = -1;
        for (let n = 0; n < nT; n++) {
          const i = tl[n], fg = fr.fg[i];
          if (fr.ch[i] === 32 || ((fg & 0x1000000) !== 0) !== (pass === 1)) continue;
          keys[nk++] = (fg & 0xffffff) * 32768 + i;
        }
        ks = keys.subarray(0, nk).sort();
        for (let n = 0; n < nk; n++) {
          const k = ks[n], col = Math.floor(k / 32768), i = k - col * 32768;
          if (col !== last) { ctx.fillStyle = rgb(col); last = col; }
          ctx.fillText(String.fromCharCode(fr.ch[i]), (i % T.cols) * CW + CW / 2, ((i / T.cols) | 0) * CH + CH * 0.54);
        }
      }
      if (fr.glows.length) {
        ctx.globalCompositeOperation = 'lighter';
        for (const gl of fr.glows) {
          const gx = (gl[0] + 0.5) * CW, gy = (gl[1] + 0.5) * CH, r = gl[2] * CW;
          const rg = ctx.createRadialGradient(gx, gy, 0, gx, gy, r);
          rg.addColorStop(0, `rgba(${gl[3]},${gl[4]},${gl[5]},${gl[6]})`); rg.addColorStop(1, `rgba(${gl[3]},${gl[4]},${gl[5]},0)`);
          ctx.fillStyle = rg; ctx.fillRect(gx - r, gy - r, 2 * r, 2 * r);
        }
        ctx.globalCompositeOperation = 'source-over';
      }
      const sp = extraSprites ? fr.sprites.concat(extraSprites) : fr.sprites;
      for (const s of sp) {
        if (s.shape) { drawShape(ctx, s); continue; }
        const x = (s.x + 0.5) * CW, y = (s.y + 0.5) * CH;
        const a = s.alpha == null ? 1 : s.alpha;
        if (s.bg != null && s.bg >= 0) { ctx.globalAlpha = a; ctx.fillStyle = rgb(s.bg); ctx.fillRect(x - CW / 2, y - CH / 2, CW, CH); }
        ctx.globalAlpha = Math.min(1, a + 0.2);
        ctx.font = fontFor(true, s.size || 1); ctx.fillStyle = rgb(s.color);
        ctx.fillText(s.ch, x, y + CH * 0.04);
      }
      ctx.globalAlpha = 1; ctx._f = null;
      return fr;
    }
    return { canvas, width: W, height: Hh, cellW: CW, cellH: CH, draw, repaint() { fullPaint = true; paintedVersion = -1; } };
  }
  return { create, createRenderer, COLS, ROWS };
});
