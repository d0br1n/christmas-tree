//! ECMAScript number semantics and the engine's private numeric helpers (`tree_xl.js:28-60`).
//!
//! Float functions are bit-exact against V8 (Node v24.14.1), as checked by `tests/golden.rs::helpers_match_js`.
//! `exp acos atan2` are the `libm` crate (fdlibm lineage, like V8's `ieee754`); `sin cos` are a port of V8's fdlibm
//! ([`crate::fdlibm_trig`]); `pow` is a port of Arm's optimized-routines `pow` (what Node's host libm runs) wrapped with
//! V8's special cases ([`crate::arm_pow`]); `hypot` is a port of V8's `Math.hypot`.

// ------------------------------------------------------------------------------------------ integer coercions

/// ECMAScript ToInt32 (`x | 0`): truncate, then wrap modulo 2^32. NaN and +-Infinity give 0.
/// (Never use `x as i32` for this: it saturates.)
pub fn to_int32(x: f64) -> i32 {
    // fast path: inside i32's range ToInt32 is plain truncation (NaN fails the test and takes the slow path)
    if x.abs() < 2_147_483_648.0 {
        return x as i32;
    }
    if !x.is_finite() {
        return 0;
    }
    // fmod is exact, so the remainder keeps every low bit of the truncated integer
    let m = x.trunc() % 4_294_967_296.0;
    m as i64 as i32
}

/// ECMAScript ToUint32 (`x >>> 0`).
pub fn to_uint32(x: f64) -> u32 {
    to_int32(x) as u32
}

/// `Math.imul`.
pub fn imul(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b)
}

// ------------------------------------------------------------------------------------------ Math.*

/// `Math.round`: halves go to +Infinity, the sign of zero is kept (`Math.round(-0.4)` is `-0`),
/// and `0.49999999999999994` rounds to 0.
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 && x < 0.0 { -0.0 } else { r }
}

/// `Math.max(a, b)`: NaN propagates, and +0 beats -0.
pub fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() { b } else { a }
    } else if a > b {
        a
    } else {
        b
    }
}

/// `Math.min(a, b)`: NaN propagates, and -0 beats +0.
pub fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

/// `Math.sin`: V8's fdlibm port (see [`crate::fdlibm_trig`]).
pub fn sin(x: f64) -> f64 {
    crate::fdlibm_trig::sin(x)
}
/// `Math.cos`: V8's fdlibm port (see [`crate::fdlibm_trig`]).
pub fn cos(x: f64) -> f64 {
    crate::fdlibm_trig::cos(x)
}
pub fn exp(x: f64) -> f64 {
    libm::exp(x)
}
pub fn acos(x: f64) -> f64 {
    libm::acos(x)
}
pub fn atan2(y: f64, x: f64) -> f64 {
    libm::atan2(y, x)
}
pub fn sqrt(x: f64) -> f64 {
    x.sqrt()
}

/// `Math.pow`, as V8 computes it (`v8::internal::math::pow` with the default `--use-std-math-pow`): ECMAScript's
/// special cases first (NaN exponent, `+-1 ** +-Infinity`), V8's `y == 2` and `y == 0.5` shortcuts, then the host
/// libm's `pow`, which on Linux is the Arm optimized-routines algorithm (see [`crate::arm_pow`]; the FMA build, as chosen
/// on x86-64 CPUs with FMA).
pub fn pow(x: f64, y: f64) -> f64 {
    if y.is_nan() || (y.is_infinite() && x.abs() == 1.0) {
        return f64::NAN;
    }
    if y == 2.0 {
        return x * x;
    }
    if y == 0.5 {
        // x ** 0.5 == sqrt(x), except for -Infinity; the + 0 turns -0 into +0
        return if x.is_infinite() {
            f64::INFINITY
        } else {
            (x + 0.0).sqrt()
        };
    }
    crate::arm_pow::pow::<true>(x, y)
}

/// `Math.hypot(...values)`, ported from V8 (`MathHypot` in `src/builtins/math.tq`): scale every value by the
/// largest absolute value, add the squares with Kahan compensation, take the root and scale back.
/// An infinite argument wins over NaN; no arguments or all zeros give 0.
pub fn hypot(values: &[f64]) -> f64 {
    let mut max = 0.0f64;
    let mut one_is_nan = false;
    for &v in values {
        let a = v.abs();
        if a.is_nan() {
            one_is_nan = true;
        } else if a > max {
            max = a;
        }
    }
    if max == f64::INFINITY {
        return f64::INFINITY;
    }
    if one_is_nan {
        return f64::NAN;
    }
    if max == 0.0 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    let mut compensation = 0.0f64;
    for &v in values {
        let n = v.abs() / max;
        let summand = n * n - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * max
}

// ------------------------------------------------------------------------------------------ engine helpers

/// `norm3`: unit vector; a zero (or NaN-length) vector is divided by 1, as in JS (`|| 1`).
pub fn norm3(v: [f64; 3]) -> [f64; 3] {
    let h = hypot(&v);
    let l = if h == 0.0 || h.is_nan() { 1.0 } else { h };
    [v[0] / l, v[1] / l, v[2] / l]
}

/// `clamp(x, a, b)` = `x < a ? a : x > b ? b : x` (NaN passes through).
pub fn clamp(x: f64, a: f64, b: f64) -> f64 {
    if x < a {
        a
    } else if x > b {
        b
    } else {
        x
    }
}

/// Hermite smoothstep between `a` and `b`.
pub fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = clamp((x - a) / (b - a), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

pub fn mix3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Integer hash to [0, 1). The JS arguments go through `| 0`: callers pass `to_int32(x)` for non-integers.
pub fn hash(a: i32, b: i32, c: i32, d: i32) -> f64 {
    let u = |h: i32, s: u32| ((h as u32) >> s) as i32;
    let mut h = 0x811c_9dc5u32 as i32 ^ imul(a, 0x9e37_79b1u32 as i32);
    h = imul(h ^ b, 0x85eb_ca6bu32 as i32);
    h ^= u(h, 13);
    h = imul(h ^ c, 0xc2b2_ae35u32 as i32);
    h ^= u(h, 16);
    h = imul(h ^ d, 0x27d4_eb2f);
    h ^= u(h, 15);
    h = imul(h, 0x2c1b_3c6d);
    h ^= u(h, 12);
    (h as u32) as f64 / 4_294_967_296.0
}

/// Mulberry32 (`rng(seed)` in the JS): the state is the JS `a` variable.
#[derive(Clone, Debug)]
pub struct Rng(pub i32);

impl Rng {
    /// `rng(seed)`: the seed goes through `| 0`.
    pub fn new(seed: f64) -> Rng {
        Rng(to_int32(seed))
    }

    /// The next value in [0, 1).
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> f64 {
        let u = |h: i32, s: u32| ((h as u32) >> s) as i32;
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let a = self.0;
        let mut t = imul(a ^ u(a, 15), 1 | a);
        t = t.wrapping_add(imul(t ^ u(t, 7), 61 | t)) ^ t;
        ((t ^ u(t, 14)) as u32) as f64 / 4_294_967_296.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fast path of `to_int32` agrees with the general truncate-then-wrap rule around every edge.
    #[test]
    fn to_int32_fast_path_is_exact() {
        let slow = |x: f64| {
            if !x.is_finite() {
                return 0;
            }
            (x.trunc() % 4_294_967_296.0) as i64 as i32
        };
        let edge = 2_147_483_648.0f64;
        let mut xs = vec![0.0, -0.0, 0.5, -0.5, 0.999, -0.999, 1.0, -1.0, 159.99, -3.7, f64::NAN];
        for b in [edge, -edge, 2.0 * edge, 1e10, -1e10, 1e300] {
            for d in [-1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5] {
                xs.push(b + d);
            }
        }
        xs.extend([f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN_POSITIVE]);
        for x in xs {
            assert_eq!(to_int32(x), slow(x), "{x}");
        }
    }
}
