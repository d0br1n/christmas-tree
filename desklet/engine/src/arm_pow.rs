// SPDX-License-Identifier: MIT OR Apache-2.0 WITH LLVM-exception
//! Double-precision `pow` ported from Arm's optimized-routines (`math/scalar/ha/pow.c`, algorithm by Szabolcs Nagy).
//! Copyright (c) 2018-2026, Arm Limited. SPDX-License-Identifier: MIT OR Apache-2.0 WITH LLVM-exception
//! (<https://github.com/ARM-software/optimized-routines>).
//!
//! V8's `Math.pow` calls `std::pow` (`--use-std-math-pow` is on by default), and on Linux that is the host libm; glibc
//! (2.28 and later, 2.39 checked here) ships this same algorithm and tables, so Node's results are reproduced bit for bit.
//! The Arm code was diffed against glibc 2.39's `e_pow.c`: same algorithm, same tables, same polynomial coefficients; the
//! only differences are the unused `DBL_MAX` special case for non-FMA targets under non-nearest rounding, and a
//! multiplication order in the overflow path that gives the identical value.
//!
//! The target here uses `HAVE_FAST_FMA = true` (`FMA = true`, `f64::mul_add`), which is what glibc selects on x86-64
//! CPUs with FMA; `FMA = false` is the generic build. They differ in about 1 of 10^6 random inputs.

#![allow(clippy::excessive_precision, clippy::assign_op_pattern)]

use crate::arm_pow_data::{EXP_TAB, POW_LOG_TAB};

const POW_LOG_TABLE_BITS: u32 = 7;
const N_LOG: u64 = 1 << POW_LOG_TABLE_BITS;
const OFF: u64 = 0x3fe6_9555_0000_0000;
const LN2HI: f64 = 0.6931471805598903;
const LN2LO: f64 = 5.497923018708371e-14;
// poly: A[0] = -0.5, then the scaled coefficients
const A: [f64; 7] = [
    -0.5,
    -0.6666666666666679,
    0.5000000000000007,
    0.7999999995323976,
    -0.6666666663487739,
    -1.142909628459501,
    1.0000415263675542,
];

const EXP_TABLE_BITS: u32 = 7;
const N_EXP: u64 = 1 << EXP_TABLE_BITS;
const INVLN2N: f64 = 184.6649652337873;
const NEGLN2HIN: f64 = -0.005415212348111709;
const NEGLN2LON: f64 = -1.2864023111638346e-14;
const SHIFT: f64 = 6755399441055744.0;
const C2: f64 = 0.49999999999996786;
const C3: f64 = 0.16666666666665886;
const C4: f64 = 0.0416666808410674;
const C5: f64 = 0.008333335853059549;
const SIGN_BIAS: u32 = 0x800 << EXP_TABLE_BITS;

fn top12(x: f64) -> u32 {
    (x.to_bits() >> 52) as u32
}

fn fma(a: f64, b: f64, c: f64) -> f64 {
    a.mul_add(b, c)
}

/// y + tail = log(x); `ix` is the bit pattern of x (subnormals pre-normalised).
fn log_inline<const FMA: bool>(ix: u64) -> (f64, f64) {
    let tmp = ix.wrapping_sub(OFF);
    let i = ((tmp >> (52 - POW_LOG_TABLE_BITS)) % N_LOG) as usize;
    let k = (tmp as i64) >> 52;
    let iz = ix.wrapping_sub(tmp & (0xfffu64 << 52));
    let z = f64::from_bits(iz);
    let kd = k as f64;

    let (invc, logc, logctail) = {
        let t = POW_LOG_TAB[i];
        (f64::from_bits(t.0), f64::from_bits(t.1), f64::from_bits(t.2))
    };

    let (r, rhi, rlo);
    if FMA {
        r = fma(z, invc, -1.0);
        rhi = 0.0;
        rlo = 0.0;
    } else {
        let zhi = f64::from_bits(iz.wrapping_add(1u64 << 31) & (u64::MAX << 32));
        let zlo = z - zhi;
        rhi = zhi * invc - 1.0;
        rlo = zlo * invc;
        r = rhi + rlo;
    }

    let t1 = kd * LN2HI + logc;
    let t2 = t1 + r;
    let lo1 = kd * LN2LO + logctail;
    let lo2 = t1 - t2 + r;

    let ar = A[0] * r;
    let ar2 = r * ar;
    let ar3 = r * ar2;
    let (hi, lo3, lo4);
    if FMA {
        hi = t2 + ar2;
        lo3 = fma(ar, r, -ar2);
        lo4 = t2 - hi + ar2;
    } else {
        let arhi = A[0] * rhi;
        let arhi2 = rhi * arhi;
        hi = t2 + arhi2;
        lo3 = rlo * (ar + arhi);
        lo4 = t2 - hi + arhi2;
    }
    let p = ar3 * (A[1] + r * A[2] + ar2 * (A[3] + r * A[4] + ar2 * (A[5] + r * A[6])));
    let lo = lo1 + lo2 + lo3 + lo4 + p;
    let y = hi + lo;
    (y, hi - y + lo)
}

fn specialcase(tmp: f64, mut sbits: u64, ki: u64) -> f64 {
    if ki & 0x8000_0000 == 0 {
        // k > 0, the exponent of scale might have overflowed by <= 460
        sbits = sbits.wrapping_sub(1009u64 << 52);
        let scale = f64::from_bits(sbits);
        return pow2(1009) * (scale + scale * tmp);
    }
    // k < 0, need special care in the subnormal range
    sbits = sbits.wrapping_add(1022u64 << 52);
    let scale = f64::from_bits(sbits);
    let mut y = scale + scale * tmp;
    if y.abs() < 1.0 {
        let mut one = 1.0;
        if y < 0.0 {
            one = -1.0;
        }
        let mut lo = scale - y + scale * tmp;
        let hi = one + y;
        lo = one - hi + y + lo;
        y = (hi + lo) - one;
        if y == 0.0 {
            y = f64::from_bits(sbits & 0x8000_0000_0000_0000);
        }
    }
    pow2(-1022) * y
}

/// 2^e as an exactly representable normal double.
fn pow2(e: i32) -> f64 {
    f64::from_bits(((e + 1023) as u64) << 52)
}

/// sign * exp(x + xtail), |xtail| < 2^-8/N and |xtail| <= |x|.
fn exp_inline(x: f64, xtail: f64, sign_bias: u32) -> f64 {
    let mut abstop = top12(x) & 0x7ff;
    if abstop.wrapping_sub(top12(pow2(-54))) >= top12(512.0) - top12(pow2(-54)) {
        if abstop.wrapping_sub(top12(pow2(-54))) >= 0x8000_0000 {
            // avoid spurious underflow for tiny x
            let one = 1.0 + x;
            return if sign_bias != 0 { -one } else { one };
        }
        if abstop >= top12(1024.0) {
            let neg = sign_bias != 0;
            return if x.to_bits() >> 63 != 0 {
                if neg { -0.0 } else { 0.0 }
            } else if neg {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        // large x is special cased below
        abstop = 0;
    }

    let z = INVLN2N * x;
    let mut kd = z + SHIFT;
    let ki = kd.to_bits();
    kd -= SHIFT;
    let mut r = x + kd * NEGLN2HIN + kd * NEGLN2LON;
    r += xtail;
    let idx = (2 * (ki % N_EXP)) as usize;
    let top = ki.wrapping_add(sign_bias as u64) << (52 - EXP_TABLE_BITS);
    let tail = f64::from_bits(EXP_TAB[idx]);
    let sbits = EXP_TAB[idx + 1].wrapping_add(top);
    let r2 = r * r;
    let tmp = tail + r + r2 * (C2 + r * C3) + r2 * r2 * (C4 + r * C5);
    if abstop == 0 {
        return specialcase(tmp, sbits, ki);
    }
    let scale = f64::from_bits(sbits);
    scale + scale * tmp
}

/// 0 if not an integer, 1 if odd, 2 if even; `iy` is the bit pattern of a non-zero finite value.
fn checkint(iy: u64) -> i32 {
    let e = ((iy >> 52) & 0x7ff) as i32;
    if e < 0x3ff {
        return 0;
    }
    if e > 0x3ff + 52 {
        return 2;
    }
    if iy & ((1u64 << (0x3ff + 52 - e)) - 1) != 0 {
        return 0;
    }
    if iy & (1u64 << (0x3ff + 52 - e)) != 0 {
        return 1;
    }
    2
}

/// True if the bit pattern is 0, infinity or NaN (either sign).
fn zeroinfnan(i: u64) -> bool {
    (i << 1).wrapping_sub(1) >= (f64::INFINITY.to_bits() << 1) - 1
}

/// Arm optimized-routines `pow(x, y)` (C99 semantics: `pow(1, NaN)` is 1, `pow(-1, +-inf)` is 1).
pub fn pow<const FMA: bool>(x: f64, y: f64) -> f64 {
    let mut sign_bias = 0u32;
    let mut ix = x.to_bits();
    let iy = y.to_bits();
    let mut topx = top12(x);
    let topy = top12(y);
    if topx.wrapping_sub(0x001) >= 0x7ff - 0x001 || (topy & 0x7ff).wrapping_sub(0x3be) >= 0x43e - 0x3be {
        // special cases: (x < 0x1p-126 or inf or nan) or (|y| < 0x1p-65 or |y| >= 0x1p63 or nan)
        if zeroinfnan(iy) {
            if iy << 1 == 0 {
                return 1.0;
            }
            if ix == 1.0f64.to_bits() {
                return 1.0;
            }
            if ix << 1 > f64::INFINITY.to_bits() << 1 || iy << 1 > f64::INFINITY.to_bits() << 1 {
                return x + y;
            }
            if ix << 1 == 1.0f64.to_bits() << 1 {
                return 1.0;
            }
            if ((ix << 1) < (1.0f64.to_bits() << 1)) == (iy >> 63 == 0) {
                return 0.0; // |x|<1 && y==inf or |x|>1 && y==-inf
            }
            return y * y;
        }
        if zeroinfnan(ix) {
            let mut x2 = x * x;
            if ix >> 63 != 0 && checkint(iy) == 1 {
                x2 = -x2;
            }
            return if iy >> 63 != 0 { 1.0 / x2 } else { x2 };
        }
        // here x and y are non-zero finite
        if ix >> 63 != 0 {
            // finite x < 0
            let yint = checkint(iy);
            if yint == 0 {
                return f64::NAN; // __math_invalid
            }
            if yint == 1 {
                sign_bias = SIGN_BIAS;
            }
            ix &= 0x7fff_ffff_ffff_ffff;
            topx &= 0x7ff;
        }
        if (topy & 0x7ff).wrapping_sub(0x3be) >= 0x43e - 0x3be {
            // note: sign_bias == 0 here because y is not odd
            if ix == 1.0f64.to_bits() {
                return 1.0;
            }
            if (topy & 0x7ff) < 0x3be {
                // |y| < 2^-65, x^y ~= 1 + y*log(x)
                return if ix > 1.0f64.to_bits() { 1.0 + y } else { 1.0 - y };
            }
            return if (ix > 1.0f64.to_bits()) == (topy < 0x800) {
                f64::INFINITY
            } else {
                0.0
            };
        }
        if topx == 0 {
            // normalize subnormal x so exponent becomes negative
            ix = (x * pow2(52)).to_bits();
            ix &= 0x7fff_ffff_ffff_ffff;
            ix -= 52u64 << 52;
        }
    }

    let (hi, lo) = log_inline::<FMA>(ix);
    let (ehi, elo);
    if FMA {
        ehi = y * hi;
        elo = y * lo + fma(y, hi, -ehi);
    } else {
        let yhi = f64::from_bits(iy & (u64::MAX << 27));
        let ylo = y - yhi;
        let lhi = f64::from_bits(hi.to_bits() & (u64::MAX << 27));
        let llo = hi - lhi + lo;
        ehi = yhi * lhi;
        elo = ylo * lhi + y * llo;
    }
    exp_inline(ehi, elo, sign_bias)
}
