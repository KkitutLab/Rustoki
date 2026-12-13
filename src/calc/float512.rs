//! Custom stack-allocated 512-bit significand floating-point engine (`F512`).
//!
//! - 512-bit normalized binary significand (~154.1 decimal digits of precision).
//! - 32-bit binary exponent (`-10^9 ..= +10^9`, covering ~10^±301,000,000).
//! - 100% `Copy`, fixed-size (72 bytes), zero heap allocation on every math operation.

use std::cmp::Ordering;
use std::fmt;

use super::int512::{I512, U512};
use super::num::MathError;

const MAX_EXP: i32 = 1_000_000_000;
const MIN_EXP: i32 = -1_000_000_000;
pub const DEFAULT_DISPLAY_DIGITS: usize = 20;
pub const MAX_DISPLAY_DIGITS: usize = 150;

#[derive(Clone, Copy, Debug)]
pub struct F512 {
    /// Normalized 512-bit mantissa in `[2^511, 2^512 - 1]` (MSB bit 511 is 1 unless `zero`).
    /// Value = `(-1)^neg * (mant / 2^511) * 2^exp`.
    pub mant: [u64; 8],
    pub exp: i32,
    pub neg: bool,
    pub zero: bool,
}

impl F512 {
    pub const ZERO: Self = Self {
        mant: [0; 8],
        exp: 0,
        neg: false,
        zero: true,
    };

    pub const ONE: Self = Self {
        mant: [0, 0, 0, 0, 0, 0, 0, 1u64 << 63],
        exp: 0,
        neg: false,
        zero: false,
    };

    pub const HALF: Self = Self {
        mant: [0, 0, 0, 0, 0, 0, 0, 1u64 << 63],
        exp: -1,
        neg: false,
        zero: false,
    };

    /// Exact 512-bit π
    pub const PI: Self = Self {
        mant: [
            0x4fe1356d6d51c246,
            0x302b0a6df25f1437,
            0xef9519b3cd3a431b,
            0x514a08798e3404dd,
            0x020bbea63b139b22,
            0x29024e088a67cc74,
            0xc4c6628b80dc1cd1,
            0xc90fdaa22168c234,
        ],
        exp: 1,
        neg: false,
        zero: false,
    };

    /// Exact 512-bit τ = 2π
    pub const TAU: Self = Self {
        mant: Self::PI.mant,
        exp: 2,
        neg: false,
        zero: false,
    };

    /// Exact 512-bit π/2
    pub const FRAC_PI_2: Self = Self {
        mant: Self::PI.mant,
        exp: 0,
        neg: false,
        zero: false,
    };

    /// Exact 512-bit e
    pub const E: Self = Self {
        mant: [
            0xd3df1ed5d5fd6561,
            0xf681b202aec4617a,
            0x7d2fe363630c75d8,
            0xcc939dce249b3ef9,
            0xa9e13641146433fb,
            0xd8b9c583ce2d3695,
            0xafdc5620273d3cf1,
            0xadf85458a2bb4a9a,
        ],
        exp: 1,
        neg: false,
        zero: false,
    };

    /// Exact 512-bit ln(2)
    pub const LN2: Self = Self {
        mant: [
            0x27573b291169b825,
            0xed2eae35c1382144,
            0x559552fb4afa1b10,
            0xe7b876206debac98,
            0x8a0d175b8baafa2b,
            0x40f343267298b62d,
            0xc9e3b39803f2f6af,
            0xb17217f7d1cf79ab,
        ],
        exp: -1,
        neg: false,
        zero: false,
    };

    /// Exact 512-bit ln(10)
    pub const LN10: Self = Self {
        mant: [
            0xfb8f788402e516d6,
            0x2c622418410be2da,
            0xcc70cbc02c5f0d68,
            0x962f02d7b1a8105c,
            0x83c61e8201f02d72,
            0xe28fecf9da5df90e,
            0xea56d62b82d30a28,
            0x935d8dddaaa8ac16,
        ],
        exp: 1,
        neg: false,
        zero: false,
    };

    /// Exact 512-bit sqrt(2)
    pub const SQRT2: Self = Self {
        mant: [
            0x780487363dfa2769,
            0x0f74a85e439c7b4a,
            0xa8b1fe6fdc83db39,
            0x4afc83043ab8a2c3,
            0xed17ac8583339915,
            0x1d6f60ba893ba84c,
            0x597d89b3754abe9f,
            0xb504f333f9de6484,
        ],
        exp: 0,
        neg: false,
        zero: false,
    };

    /// Exact 512-bit golden ratio φ = (1 + √5) / 2
    pub const PHI: Self = Self {
        mant: [
            0x60eb25d20799af1b,
            0x80c4378494201801,
            0x81a3822dadf8c13f,
            0x93b3f858a9e93dbf,
            0xfc363508e860c74a,
            0x084113b5f9d13928,
            0xf9ce60302e76e41a,
            0xcf1bbcdcbfa53e0a,
        ],
        exp: 0,
        neg: false,
        zero: false,
    };

    /// Exact 512-bit Euler-Mascheroni constant γ
    pub const EULER_GAMMA: Self = Self {
        mant: [
            0xe43b4673d74bafea,
            0x1056ae9132135a08,
            0xd0649ccb621057d1,
            0x8e4b59fa03a9f0ee,
            0x0c03df34709affbd,
            0xa1cecc3af65cc019,
            0xd1be3f810152cb56,
            0x93c467e37db0c7a4,
        ],
        exp: -1,
        neg: false,
        zero: false,
    };

    #[inline]
    pub const fn is_zero(self) -> bool {
        self.zero
    }

    #[inline]
    pub const fn is_neg(self) -> bool {
        self.neg && !self.zero
    }

    #[inline]
    pub const fn neg(self) -> Self {
        if self.zero {
            Self::ZERO
        } else {
            Self {
                neg: !self.neg,
                ..self
            }
        }
    }

    #[inline]
    pub const fn abs(self) -> Self {
        Self { neg: false, ..self }
    }

    #[inline]
    pub fn from_u64(v: u64) -> Self {
        if v == 0 {
            return Self::ZERO;
        }
        let lz = v.leading_zeros();
        Self {
            mant: [0, 0, 0, 0, 0, 0, 0, v << lz],
            exp: (63 - lz) as i32,
            neg: false,
            zero: false,
        }
    }

    #[inline]
    pub fn from_i64(v: i64) -> Self {
        if v == 0 {
            return Self::ZERO;
        }
        let f = Self::from_u64(v.unsigned_abs());
        if v < 0 {
            f.neg()
        } else {
            f
        }
    }

    pub fn from_u512(u: U512) -> Self {
        let bl = u.bit_len();
        if bl == 0 {
            return Self::ZERO;
        }
        if bl == 513 {
            // Exact 2^512
            return Self {
                mant: [0, 0, 0, 0, 0, 0, 0, 1u64 << 63],
                exp: 512,
                neg: false,
                zero: false,
            };
        }
        let shift = 512 - bl;
        let shifted = u.checked_shl(shift).unwrap();
        let mut mant = [0u64; 8];
        mant.copy_from_slice(&shifted.0[..8]);
        Self {
            mant,
            exp: (bl - 1) as i32,
            neg: false,
            zero: false,
        }
    }

    pub fn from_i512(i: I512) -> Self {
        let f = Self::from_u512(i.mag);
        if i.neg && !f.zero {
            f.neg()
        } else {
            f
        }
    }

    pub fn from_rat(n: I512, d: U512) -> Result<Self, MathError> {
        Self::from_i512(n).div(Self::from_u512(d))
    }

    pub fn from_f64(v: f64) -> Result<Self, MathError> {
        if !v.is_finite() {
            return Err(if v.is_nan() {
                MathError::Domain
            } else {
                MathError::Overflow
            });
        }
        if v == 0.0 {
            return Ok(Self::ZERO);
        }
        let bits = v.to_bits();
        let neg = (bits >> 63) != 0;
        let raw_exp = ((bits >> 52) & 0x7ff) as i32;
        let frac = bits & ((1u64 << 52) - 1);
        let (sig, exp) = if raw_exp == 0 {
            // Subnormal
            let lz = frac.leading_zeros();
            (frac << lz, -1022 - (lz as i32 - 11))
        } else {
            ((frac | (1u64 << 52)) << 11, raw_exp - 1023)
        };
        Ok(Self {
            mant: [0, 0, 0, 0, 0, 0, 0, sig],
            exp,
            neg,
            zero: false,
        })
    }

    pub fn to_f64(self) -> f64 {
        if self.zero {
            return 0.0;
        }
        if self.exp > 1023 {
            return if self.neg {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        if self.exp < -1075 {
            return 0.0;
        }
        // Top 53 bits with round-to-nearest from bit 10 of mant[7].
        let top = (self.mant[7] as f64) * 2.0_f64.powi(-63);
        let val = top * 2.0_f64.powi(self.exp);
        if self.neg {
            -val
        } else {
            val
        }
    }

    /// Exact conversion to `I512` if the value is an exact integer within `[-2^512, 2^512]`.
    pub fn to_exact_i512(self) -> Option<I512> {
        if self.zero {
            return Some(I512::ZERO);
        }
        if self.exp < 0 || self.exp > 512 {
            return None;
        }
        if self.exp == 512 {
            // Only exact 2^512 fits: all lower bits must be 0.
            if self.mant[0..7] == [0; 7] && self.mant[7] == (1u64 << 63) {
                return Some(I512::from_parts(self.neg, U512::TWO_POW_512));
            }
            return None;
        }
        let frac_bits = (511 - self.exp) as u32;
        if !lower_bits_zero(&self.mant, frac_bits) {
            return None;
        }
        let shifted = shr_512(self.mant, frac_bits);
        let mut limbs = [0u64; 9];
        limbs[..8].copy_from_slice(&shifted);
        Some(I512::from_parts(self.neg, U512(limbs)))
    }

    pub fn to_i64_checked(self) -> Option<i64> {
        self.to_exact_i512()?.to_i64()
    }

    #[inline]
    pub fn mul_pow2(self, k: i32) -> Result<Self, MathError> {
        if self.zero {
            return Ok(Self::ZERO);
        }
        let new_exp = self.exp.checked_add(k).ok_or(MathError::Overflow)?;
        if new_exp > MAX_EXP {
            return Err(MathError::Overflow);
        }
        if new_exp < MIN_EXP {
            return Ok(Self::ZERO);
        }
        Ok(Self {
            exp: new_exp,
            ..self
        })
    }

    pub fn cmp_abs(self, rhs: Self) -> Ordering {
        match (self.zero, rhs.zero) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {}
        }
        match self.exp.cmp(&rhs.exp) {
            Ordering::Equal => {}
            ord => return ord,
        }
        for i in (0..8).rev() {
            match self.mant[i].cmp(&rhs.mant[i]) {
                Ordering::Equal => continue,
                ord => return ord,
            }
        }
        Ordering::Equal
    }

    pub fn cmp_val(self, rhs: Self) -> Ordering {
        if self.zero && rhs.zero {
            return Ordering::Equal;
        }
        match (self.is_neg(), rhs.is_neg()) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => self.cmp_abs(rhs),
            (true, true) => rhs.cmp_abs(self),
        }
    }

    pub fn add(self, rhs: Self) -> Result<Self, MathError> {
        if self.zero {
            return Ok(rhs);
        }
        if rhs.zero {
            return Ok(self);
        }
        if self.neg == rhs.neg {
            let (hi, lo) = if self.cmp_abs(rhs) != Ordering::Less {
                (self, rhs)
            } else {
                (rhs, self)
            };
            let diff = hi.exp.saturating_sub(lo.exp) as u32;
            if diff >= 516 {
                return Ok(hi);
            }
            // Place hi in limbs[1..9] (576 bits), shift lo right by `diff` into 576 bits.
            let mut a = [0u64; 9];
            a[1..9].copy_from_slice(&hi.mant);
            let (b, sticky) = shr_576_from_512(lo.mant, diff);
            let (mut sum, carry) = add_576(a, b);
            let mut exp = hi.exp;
            let mut st = sticky;
            if carry {
                st |= (sum[0] & 1) != 0;
                sum = shr1_576_with_top(sum);
                exp = exp.checked_add(1).ok_or(MathError::Overflow)?;
            }
            round_576_to_f512(sum, st, exp, hi.neg)
        } else {
            match self.cmp_abs(rhs) {
                Ordering::Equal => Ok(Self::ZERO),
                ord => {
                    let (hi, lo) = if ord == Ordering::Greater {
                        (self, rhs)
                    } else {
                        (rhs, self)
                    };
                    let diff = hi.exp.saturating_sub(lo.exp) as u32;
                    if diff >= 516 {
                        return Ok(hi);
                    }
                    let mut a = [0u64; 9];
                    a[1..9].copy_from_slice(&hi.mant);
                    let (b, sticky) = shr_576_from_512(lo.mant, diff);
                    let mut res = sub_576(a, b, sticky);
                    let lz = leading_zeros_576(&res);
                    if lz == 576 {
                        return Ok(Self::ZERO);
                    }
                    if lz > 0 {
                        res = shl_576(res, lz);
                    }
                    let exp = hi.exp.checked_sub(lz as i32).ok_or(MathError::Overflow)?;
                    round_576_to_f512(res, false, exp, hi.neg)
                }
            }
        }
    }

    pub fn sub(self, rhs: Self) -> Result<Self, MathError> {
        self.add(rhs.neg())
    }

    pub fn mul(self, rhs: Self) -> Result<Self, MathError> {
        if self.zero || rhs.zero {
            return Ok(Self::ZERO);
        }
        let wide = mul_512_wide(&self.mant, &rhs.mant);
        let neg = self.neg ^ rhs.neg;
        // Product of two normalized [2^511, 2^512) values has MSB at bit 1023 or 1022.
        let top_bit_1023 = (wide[15] & (1u64 << 63)) != 0;
        let mut exp = self
            .exp
            .checked_add(rhs.exp)
            .ok_or(MathError::Overflow)?;
        let (mant, round_bit, sticky) = if top_bit_1023 {
            exp = exp.checked_add(1).ok_or(MathError::Overflow)?;
            let mut m = [0u64; 8];
            m.copy_from_slice(&wide[8..16]);
            let rb = (wide[7] & (1u64 << 63)) != 0;
            let st = (wide[7] & ((1u64 << 63) - 1)) != 0 || wide[0..7].iter().any(|&x| x != 0);
            (m, rb, st)
        } else {
            // Shift left by 1 so bit 1022 becomes bit 1023.
            let mut m = [0u64; 8];
            for i in 0..8 {
                m[i] = (wide[i + 8] << 1) | (wide[i + 7] >> 63);
            }
            let rb = (wide[7] & (1u64 << 62)) != 0;
            let st = (wide[7] & ((1u64 << 62) - 1)) != 0 || wide[0..7].iter().any(|&x| x != 0);
            (m, rb, st)
        };
        finish_round_512(mant, round_bit, sticky, exp, neg)
    }

    pub fn div(self, rhs: Self) -> Result<Self, MathError> {
        if rhs.zero {
            return Err(MathError::DivByZero);
        }
        if self.zero {
            return Ok(Self::ZERO);
        }
        let neg = self.neg ^ rhs.neg;
        let mut exp = self
            .exp
            .checked_sub(rhs.exp)
            .ok_or(MathError::Overflow)?;

        // Prepare 576-bit remainder `rem` and divisor `den` such that `1 <= rem / den < 2`.
        let mut rem = [0u64; 9];
        rem[..8].copy_from_slice(&self.mant);
        let mut den = [0u64; 9];
        den[..8].copy_from_slice(&rhs.mant);

        if cmp_576(&rem, &den) == Ordering::Less {
            rem = shl1_576(rem);
            exp = exp.checked_sub(1).ok_or(MathError::Overflow)?;
        }

        // Produce 512 quotient bits + 1 round bit.
        let mut q = [0u64; 8];
        for bit in (0..512).rev() {
            if cmp_576(&rem, &den) != Ordering::Less {
                rem = sub_576_exact(rem, den);
                q[bit / 64] |= 1u64 << (bit % 64);
            }
            rem = shl1_576(rem);
        }
        let round_bit = cmp_576(&rem, &den) != Ordering::Less;
        if round_bit {
            rem = sub_576_exact(rem, den);
        }
        let sticky = rem.iter().any(|&x| x != 0);
        finish_round_512(q, round_bit, sticky, exp, neg)
    }

    pub fn trunc(self) -> Self {
        if self.zero || self.exp < 0 {
            return Self::ZERO;
        }
        if self.exp >= 511 {
            return self;
        }
        let frac_bits = (511 - self.exp) as u32;
        let mut mant = self.mant;
        clear_lower_bits(&mut mant, frac_bits);
        Self { mant, ..self }
    }

    pub fn floor(self) -> Result<Self, MathError> {
        if self.zero {
            return Ok(Self::ZERO);
        }
        let t = self.trunc();
        if self.neg && self.cmp_val(t) != Ordering::Equal {
            t.sub(Self::ONE)
        } else {
            Ok(t)
        }
    }

    pub fn ceil(self) -> Result<Self, MathError> {
        if self.zero {
            return Ok(Self::ZERO);
        }
        let t = self.trunc();
        if !self.neg && self.cmp_val(t) != Ordering::Equal {
            t.add(Self::ONE)
        } else {
            Ok(t)
        }
    }

    pub fn round(self) -> Result<Self, MathError> {
        if self.zero {
            return Ok(Self::ZERO);
        }
        let half = if self.neg { Self::HALF.neg() } else { Self::HALF };
        Ok(self.add(half)?.trunc())
    }

    /// 512-bit square root via Newton-Raphson (4 iterations from 53-bit seed -> 512 bits).
    pub fn sqrt(self) -> Result<Self, MathError> {
        if self.zero {
            return Ok(Self::ZERO);
        }
        if self.neg {
            return Err(MathError::Domain);
        }
        // Build 53-bit seed at exact half-exponent so even exp = ±500_000_000 works!
        let odd = (self.exp & 1) != 0;
        let half_exp = self.exp.div_euclid(2);
        let top = (self.mant[7] as f64) * 2.0_f64.powi(-63) * if odd { 2.0 } else { 1.0 };
        let mut y = Self::from_f64(top.sqrt())?.mul_pow2(half_exp)?;
        for _ in 0..5 {
            let q = self.div(y)?;
            y = y.add(q)?.mul_pow2(-1)?;
        }
        Ok(y)
    }

    /// 512-bit cube root via Newton-Raphson (5 iterations from 53-bit seed -> 512 bits).
    pub fn cbrt(self) -> Result<Self, MathError> {
        if self.zero {
            return Ok(Self::ZERO);
        }
        let neg = self.neg;
        let a = self.abs();
        let rem = a.exp.rem_euclid(3);
        let third_exp = a.exp.div_euclid(3);
        let scale = match rem {
            0 => 1.0,
            1 => 2.0,
            _ => 4.0,
        };
        let top = (a.mant[7] as f64) * 2.0_f64.powi(-63) * scale;
        let mut y = Self::from_f64(top.cbrt())?.mul_pow2(third_exp)?;
        let three = Self::from_u64(3);
        for _ in 0..6 {
            let y2 = y.mul(y)?;
            let q = a.div(y2)?;
            y = y.mul_pow2(1)?.add(q)?.div(three)?;
        }
        Ok(if neg { y.neg() } else { y })
    }

    /// 512-bit exponential `e^self` via range reduction + halving + Taylor series.
    pub fn exp(self) -> Result<Self, MathError> {
        if self.zero {
            return Ok(Self::ONE);
        }
        // Check exponent bounds: e^x overflows MAX_EXP when x > MAX_EXP * ln(2) ≈ 693,147,180.
        if self.exp >= 30 {
            return if self.neg {
                Ok(Self::ZERO)
            } else {
                Err(MathError::Overflow)
            };
        }
        let k_f = self.div(Self::LN2)?.round()?;
        let k_f64 = k_f.to_f64();
        if k_f64 > (MAX_EXP - 10) as f64 {
            return Err(MathError::Overflow);
        }
        if k_f64 < (MIN_EXP + 10) as f64 {
            return Ok(Self::ZERO);
        }
        let k = k_f64 as i32;
        let r = self.sub(Self::from_i64(k as i64).mul(Self::LN2)?)?;

        // Halve r by 2^10 so |r'| <= 3.4e-4; Taylor series converges to 512 bits in ~42 terms.
        const S: i32 = 10;
        let rp = r.mul_pow2(-S)?;
        let mut sum = Self::ONE;
        let mut term = Self::ONE;
        for n in 1u64..80 {
            term = term.mul(rp)?.div(Self::from_u64(n))?;
            if term.zero || term.exp < -530 {
                break;
            }
            sum = sum.add(term)?;
        }
        for _ in 0..S {
            sum = sum.mul(sum)?;
        }
        sum.mul_pow2(k)
    }

    /// 512-bit natural logarithm `ln(self)` via exponent split + 8 square roots + atanh series.
    pub fn ln(self) -> Result<Self, MathError> {
        if self.zero || self.neg {
            return Err(MathError::Domain);
        }
        if self.cmp_val(Self::ONE) == Ordering::Equal {
            return Ok(Self::ZERO);
        }
        let mut k = self.exp;
        let mut m = Self {
            mant: self.mant,
            exp: 0,
            neg: false,
            zero: false,
        };
        if m.cmp_val(Self::SQRT2) == Ordering::Greater {
            m = m.mul_pow2(-1)?;
            k += 1;
        }
        // Take sqrt 8 times so |m - 1| < 0.0014.
        const S: i32 = 8;
        for _ in 0..S {
            m = m.sqrt()?;
        }
        // ln(m) = 2 * (u + u^3/3 + u^5/5 + ...), u = (m - 1) / (m + 1)
        let u = m.sub(Self::ONE)?.div(m.add(Self::ONE)?)?;
        let u2 = u.mul(u)?;
        let mut term = u;
        let mut sum = u;
        let mut denom = 1u64;
        for _ in 0..64 {
            term = term.mul(u2)?;
            denom += 2;
            let add = term.div(Self::from_u64(denom))?;
            if add.zero || add.exp < sum.exp - 525 {
                break;
            }
            sum = sum.add(add)?;
        }
        let ln_m = sum.mul_pow2(S + 1)?;
        if k == 0 {
            Ok(ln_m)
        } else {
            ln_m.add(Self::from_i64(k as i64).mul(Self::LN2)?)
        }
    }

    pub fn log2(self) -> Result<Self, MathError> {
        self.ln()?.div(Self::LN2)
    }

    pub fn log10(self) -> Result<Self, MathError> {
        self.ln()?.div(Self::LN10)
    }

    pub fn pow_i64(self, exp: i64) -> Result<Self, MathError> {
        if exp == 0 {
            return Ok(Self::ONE);
        }
        if self.zero {
            return if exp < 0 {
                Err(MathError::DivByZero)
            } else {
                Ok(Self::ZERO)
            };
        }
        let neg_exp = exp < 0;
        let mut e = exp.unsigned_abs();
        let mut base = self;
        let mut acc = Self::ONE;
        while e > 0 {
            if (e & 1) != 0 {
                acc = acc.mul(base)?;
            }
            e >>= 1;
            if e > 0 {
                base = base.mul(base)?;
            }
        }
        if neg_exp {
            Self::ONE.div(acc)
        } else {
            Ok(acc)
        }
    }

    pub fn pow(self, rhs: Self) -> Result<Self, MathError> {
        if rhs.zero {
            return Ok(Self::ONE);
        }
        if let Some(ei) = rhs.to_i64_checked() {
            if ei.abs() <= 1_000_000 {
                return self.pow_i64(ei);
            }
        }
        if self.zero {
            return if rhs.neg {
                Err(MathError::DivByZero)
            } else {
                Ok(Self::ZERO)
            };
        }
        if self.neg {
            return Err(MathError::Domain);
        }
        rhs.mul(self.ln()?)?.exp()
    }

    /// 512-bit `(sin(self), cos(self))` via π/2 range reduction + halving + Taylor + double-angle.
    pub fn sin_cos(self) -> Result<(Self, Self), MathError> {
        if self.zero {
            return Ok((Self::ZERO, Self::ONE));
        }
        if self.exp > 400 {
            // Beyond ~2^400 radians, 512-bit π doesn't have enough remaining precision.
            return Err(MathError::Domain);
        }
        let q_f = self.div(Self::FRAC_PI_2)?.round()?;
        let q_i = q_f.to_exact_i512().ok_or(MathError::Domain)?;
        let r = self.sub(q_f.mul(Self::FRAC_PI_2)?)?;

        const S: i32 = 9;
        let rp = r.mul_pow2(-S)?;
        let rp2 = rp.mul(rp)?;

        // sin(rp) = rp - rp^3/3! + rp^5/5! - ...
        let mut sin_v = rp;
        let mut term = rp;
        for k in 1u64..40 {
            let denom = Self::from_u64((2 * k) * (2 * k + 1));
            term = term.mul(rp2)?.div(denom)?.neg();
            if term.zero || term.exp < -530 {
                break;
            }
            sin_v = sin_v.add(term)?;
        }

        // cos(rp) = 1 - rp^2/2! + rp^4/4! - ...
        let mut cos_v = Self::ONE;
        let mut cterm = Self::ONE;
        for k in 1u64..40 {
            let denom = Self::from_u64((2 * k - 1) * (2 * k));
            cterm = cterm.mul(rp2)?.div(denom)?.neg();
            if cterm.zero || cterm.exp < -530 {
                break;
            }
            cos_v = cos_v.add(cterm)?;
        }

        // Double-angle S times
        for _ in 0..S {
            let next_sin = sin_v.mul(cos_v)?.mul_pow2(1)?;
            let next_cos = cos_v.mul(cos_v)?.sub(sin_v.mul(sin_v)?)?;
            sin_v = next_sin;
            cos_v = next_cos;
        }

        let quad = (q_i.mag.0[0] & 3) as i32;
        let quad = if q_i.neg && quad != 0 { 4 - quad } else { quad };
        Ok(match quad {
            0 => (sin_v, cos_v),
            1 => (cos_v, sin_v.neg()),
            2 => (sin_v.neg(), cos_v.neg()),
            _ => (cos_v.neg(), sin_v),
        })
    }

    pub fn sin(self) -> Result<Self, MathError> {
        Ok(self.sin_cos()?.0)
    }

    pub fn cos(self) -> Result<Self, MathError> {
        Ok(self.sin_cos()?.1)
    }

    pub fn tan(self) -> Result<Self, MathError> {
        let (s, c) = self.sin_cos()?;
        if c.zero || c.exp < -500 {
            return Err(MathError::Domain);
        }
        s.div(c)
    }

    /// 512-bit arctangent via inversion + 8 half-angle reductions + Taylor series.
    pub fn atan(self) -> Result<Self, MathError> {
        if self.zero {
            return Ok(Self::ZERO);
        }
        let neg = self.neg;
        let mut x = self.abs();
        let invert = x.cmp_val(Self::ONE) == Ordering::Greater;
        if invert {
            x = Self::ONE.div(x)?;
        }
        const S: i32 = 8;
        for _ in 0..S {
            let denom = Self::ONE.add(Self::ONE.add(x.mul(x)?)?.sqrt()?)?;
            x = x.div(denom)?;
        }
        let x2 = x.mul(x)?;
        let mut term = x;
        let mut sum = x;
        let mut denom = 1u64;
        for _ in 0..64 {
            term = term.mul(x2)?.neg();
            denom += 2;
            let add = term.div(Self::from_u64(denom))?;
            if add.zero || add.exp < sum.exp - 525 {
                break;
            }
            sum = sum.add(add)?;
        }
        let mut res = sum.mul_pow2(S)?;
        if invert {
            res = Self::FRAC_PI_2.sub(res)?;
        }
        Ok(if neg { res.neg() } else { res })
    }

    pub fn asin(self) -> Result<Self, MathError> {
        let cmp = self.abs().cmp_val(Self::ONE);
        if cmp == Ordering::Greater {
            return Err(MathError::Domain);
        }
        if cmp == Ordering::Equal {
            return Ok(if self.neg {
                Self::FRAC_PI_2.neg()
            } else {
                Self::FRAC_PI_2
            });
        }
        let denom = Self::ONE.sub(self.mul(self)?)?.sqrt()?;
        self.div(denom)?.atan()
    }

    pub fn acos(self) -> Result<Self, MathError> {
        Self::FRAC_PI_2.sub(self.asin()?)
    }

    pub fn atan2(y: Self, x: Self) -> Result<Self, MathError> {
        if x.zero {
            return if y.zero {
                Ok(Self::ZERO)
            } else if y.neg {
                Ok(Self::FRAC_PI_2.neg())
            } else {
                Ok(Self::FRAC_PI_2)
            };
        }
        let base = y.div(x)?.atan()?;
        if !x.neg {
            Ok(base)
        } else if !y.neg {
            base.add(Self::PI)
        } else {
            base.sub(Self::PI)
        }
    }

    pub fn sinh(self) -> Result<Self, MathError> {
        if self.zero {
            return Ok(Self::ZERO);
        }
        // Small |x|: Taylor series avoids cancellation in (e^x - e^-x)/2.
        if self.exp < -10 {
            let x2 = self.mul(self)?;
            let mut sum = self;
            let mut term = self;
            for k in 1u64..40 {
                let denom = Self::from_u64((2 * k) * (2 * k + 1));
                term = term.mul(x2)?.div(denom)?;
                if term.zero || term.exp < sum.exp - 525 {
                    break;
                }
                sum = sum.add(term)?;
            }
            return Ok(sum);
        }
        let ep = self.exp()?;
        let em = Self::ONE.div(ep)?;
        ep.sub(em)?.mul_pow2(-1)
    }

    pub fn cosh(self) -> Result<Self, MathError> {
        let ep = self.exp()?;
        let em = Self::ONE.div(ep)?;
        ep.add(em)?.mul_pow2(-1)
    }

    pub fn tanh(self) -> Result<Self, MathError> {
        if self.abs().exp >= 10 {
            return Ok(if self.neg { Self::ONE.neg() } else { Self::ONE });
        }
        self.sinh()?.div(self.cosh()?)
    }

    pub fn asinh(self) -> Result<Self, MathError> {
        let neg = self.neg;
        let a = self.abs();
        let res = a.add(a.mul(a)?.add(Self::ONE)?.sqrt()?)?.ln()?;
        Ok(if neg { res.neg() } else { res })
    }

    pub fn acosh(self) -> Result<Self, MathError> {
        if self.cmp_val(Self::ONE) == Ordering::Less {
            return Err(MathError::Domain);
        }
        self.add(self.mul(self)?.sub(Self::ONE)?.sqrt()?)?.ln()
    }

    pub fn atanh(self) -> Result<Self, MathError> {
        if self.abs().cmp_val(Self::ONE) != Ordering::Less {
            return Err(MathError::Domain);
        }
        Self::ONE
            .add(self)?
            .div(Self::ONE.sub(self)?)?
            .ln()?
            .mul_pow2(-1)
    }

    /// High-precision Gamma function Γ(x) via reflection + shift + Stirling asymptotic series.
    pub fn gamma(self) -> Result<Self, MathError> {
        if self.zero {
            return Err(MathError::Domain);
        }
        // Poles at 0, -1, -2, ...
        if self.neg && self.cmp_val(self.trunc()) == Ordering::Equal {
            return Err(MathError::Domain);
        }
        if self.cmp_val(Self::HALF) == Ordering::Less {
            // Reflection formula: Γ(x) = π / (sin(πx) * Γ(1 - x))
            let pi_x = Self::PI.mul(self)?;
            let denom = pi_x.sin()?.mul(Self::ONE.sub(self)?.gamma()?)?;
            return Self::PI.div(denom);
        }

        // Shift argument up to z >= 90 so Stirling series converges to ~140+ decimal digits.
        let mut z = self;
        let mut prod = Self::ONE;
        let target = Self::from_u64(90);
        while z.cmp_val(target) == Ordering::Less {
            prod = prod.mul(z)?;
            z = z.add(Self::ONE)?;
        }

        // ln Γ(z) = (z - 0.5) ln(z) - z + 0.5 ln(2π) + sum_{m=1..M} B_{2m} / (2m(2m-1) z^{2m-1})
        let inv_z = Self::ONE.div(z)?;
        let inv_z2 = inv_z.mul(inv_z)?;
        let bernoulli = compute_even_bernoulli(40)?;
        let mut series = Self::ZERO;
        let mut z_pow = inv_z;
        for (idx, &b2m) in bernoulli.iter().enumerate() {
            let m = (idx + 1) as u64;
            let denom = Self::from_u64((2 * m) * (2 * m - 1));
            let term = b2m.div(denom)?.mul(z_pow)?;
            series = series.add(term)?;
            if term.zero || term.exp < -520 {
                break;
            }
            z_pow = z_pow.mul(inv_z2)?;
        }

        let ln_gamma_z = z
            .sub(Self::HALF)?
            .mul(z.ln()?)?
            .sub(z)?
            .add(Self::TAU.ln()?.mul_pow2(-1)?)?
            .add(series)?;
        let gamma_z = ln_gamma_z.exp()?;
        gamma_z.div(prod)
    }

    pub fn pow10(e: i32) -> Result<Self, MathError> {
        Self::from_u64(10).pow_i64(e as i64)
    }

    /// Parse decimal/scientific literal directly to full 512-bit precision.
    pub fn parse_decimal(raw: &str) -> Option<Self> {
        let cleaned: String = raw.chars().filter(|&c| c != '_').collect();
        if cleaned.is_empty() {
            return None;
        }
        let (neg, rest) = if let Some(r) = cleaned.strip_prefix('-') {
            (true, r)
        } else if let Some(r) = cleaned.strip_prefix('+') {
            (false, r)
        } else {
            (false, cleaned.as_str())
        };

        let (mant_part, exp_part) = match rest.find(['e', 'E']) {
            Some(idx) => (&rest[..idx], Some(&rest[idx + 1..])),
            None => (rest, None),
        };
        let exp10: i32 = match exp_part {
            Some(e) => {
                if e.is_empty() {
                    return None;
                }
                e.parse::<i32>().ok()?
            }
            None => 0,
        };
        let (int_part, frac_part) = match mant_part.find('.') {
            Some(idx) => (&mant_part[..idx], Some(&mant_part[idx + 1..])),
            None => (mant_part, None),
        };
        if int_part.is_empty() && frac_part.is_none_or(|f| f.is_empty()) {
            return None;
        }
        if !int_part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if let Some(fp) = frac_part {
            if !fp.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
        }

        let frac_len = frac_part.map_or(0, |f| f.len()) as i32;
        let mut digits = String::with_capacity(int_part.len() + frac_len as usize);
        digits.push_str(int_part);
        if let Some(fp) = frac_part {
            digits.push_str(fp);
        }
        let trimmed = digits.trim_start_matches('0');
        if trimmed.is_empty() {
            return Some(Self::ZERO);
        }

        // Accumulate up to 170 significant digits in chunks of 18 digits (10^18 < 2^64).
        let keep = trimmed.len().min(170);
        let dropped = (trimmed.len() - keep) as i32;
        let net_exp = exp10.checked_sub(frac_len)?.checked_add(dropped)?;

        let mut acc = Self::ZERO;
        let mut i = 0;
        let bytes = &trimmed.as_bytes()[..keep];
        while i < keep {
            let end = (i + 18).min(keep);
            let chunk_len = (end - i) as u32;
            let mut val = 0u64;
            for &b in &bytes[i..end] {
                val = val * 10 + (b - b'0') as u64;
            }
            if !acc.zero {
                let scale = Self::from_u64(10u64.pow(chunk_len));
                acc = acc.mul(scale).ok()?;
            }
            acc = acc.add(Self::from_u64(val)).ok()?;
            i = end;
        }

        if net_exp != 0 {
            let scale = Self::pow10(net_exp).ok()?;
            acc = acc.mul(scale).ok()?;
        }
        Some(if neg { acc.neg() } else { acc })
    }

    /// Format to `sig_digits` significant decimal digits (`1..=150`).
    pub fn format_sig(self, sig_digits: usize) -> String {
        let sig = sig_digits.clamp(1, MAX_DISPLAY_DIGITS);
        if self.zero {
            return "0".to_string();
        }
        let abs = self.abs();
        // Estimate decimal exponent: exp * log10(2)
        let mut e10 = ((abs.exp as f64) * std::f64::consts::LOG10_2).floor() as i32;
        let mut scaled = match Self::pow10(-e10) {
            Ok(p) => match abs.mul(p) {
                Ok(v) => v,
                Err(_) => return format!("{:e}", self.to_f64()),
            },
            Err(_) => return format!("{:e}", self.to_f64()),
        };

        let ten = Self::from_u64(10);
        while scaled.cmp_val(ten) != Ordering::Less {
            if let Ok(v) = scaled.div(ten) {
                scaled = v;
                e10 += 1;
            } else {
                break;
            }
        }
        while !scaled.zero && scaled.cmp_val(Self::ONE) == Ordering::Less {
            if let Ok(v) = scaled.mul(ten) {
                scaled = v;
                e10 -= 1;
            } else {
                break;
            }
        }

        // Extract `sig + 1` digits for half-up rounding.
        let mut digits = Vec::with_capacity(sig + 1);
        let mut cur = scaled;
        for _ in 0..=sig {
            let d_f = cur.trunc();
            let d = d_f.to_i64_checked().unwrap_or(0).clamp(0, 9) as u8;
            digits.push(d);
            cur = match cur.sub(Self::from_u64(d as u64)).and_then(|v| v.mul(ten)) {
                Ok(v) => v,
                Err(_) => Self::ZERO,
            };
        }

        let guard = digits.pop().unwrap_or(0);
        if guard >= 5 {
            let mut carry = 1u8;
            for d in digits.iter_mut().rev() {
                let s = *d + carry;
                if s >= 10 {
                    *d = s - 10;
                    carry = 1;
                } else {
                    *d = s;
                    carry = 0;
                    break;
                }
            }
            if carry != 0 {
                digits.insert(0, 1);
                digits.pop();
                e10 += 1;
            }
        }

        // Trim trailing zeros
        let mut last_nz = digits.len();
        while last_nz > 1 && digits[last_nz - 1] == 0 {
            last_nz -= 1;
        }
        let trimmed = &digits[..last_nz];

        let mut out = String::new();
        if self.neg {
            out.push('-');
        }

        // Use fixed notation when exponent is moderate; scientific otherwise.
        let fixed_hi = sig.min(20) as i32;
        if e10 >= -5 && e10 < fixed_hi {
            if e10 >= 0 {
                let int_len = (e10 + 1) as usize;
                if int_len >= trimmed.len() {
                    for &d in trimmed {
                        out.push((b'0' + d) as char);
                    }
                    for _ in trimmed.len()..int_len {
                        out.push('0');
                    }
                } else {
                    for &d in &trimmed[..int_len] {
                        out.push((b'0' + d) as char);
                    }
                    out.push('.');
                    for &d in &trimmed[int_len..] {
                        out.push((b'0' + d) as char);
                    }
                }
            } else {
                out.push_str("0.");
                for _ in 0..((-e10 - 1) as usize) {
                    out.push('0');
                }
                for &d in trimmed {
                    out.push((b'0' + d) as char);
                }
            }
        } else {
            out.push((b'0' + trimmed[0]) as char);
            if trimmed.len() > 1 {
                out.push('.');
                for &d in &trimmed[1..] {
                    out.push((b'0' + d) as char);
                }
            }
            out.push_str(&format!("*10^{e10}"));
        }
        out
    }
}

impl fmt::Display for F512 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format_sig(DEFAULT_DISPLAY_DIGITS))
    }
}

/// Computes even Bernoulli numbers `B_2, B_4, ..., B_{2*count}` using Akiyama-Tanigawa in F512.
fn compute_even_bernoulli(count: usize) -> Result<Vec<F512>, MathError> {
    let max_n = 2 * count;
    let mut a = vec![F512::ZERO; max_n + 1];
    let mut out = Vec::with_capacity(count);
    for m in 0..=max_n {
        a[m] = F512::ONE.div(F512::from_u64((m + 1) as u64))?;
        for j in (1..=m).rev() {
            let diff = a[j - 1].sub(a[j])?;
            a[j - 1] = F512::from_u64(j as u64).mul(diff)?;
        }
        if m >= 2 && m % 2 == 0 {
            out.push(a[0]);
        }
    }
    Ok(out)
}

// --- Low-level stack-only 512/576/1024-bit helpers ---

fn lower_bits_zero(mant: &[u64; 8], bits: u32) -> bool {
    if bits == 0 {
        return true;
    }
    if bits >= 512 {
        return mant.iter().all(|&x| x == 0);
    }
    let full_words = (bits / 64) as usize;
    let rem_bits = bits % 64;
    for &w in &mant[..full_words] {
        if w != 0 {
            return false;
        }
    }
    if rem_bits != 0 && (mant[full_words] & ((1u64 << rem_bits) - 1)) != 0 {
        return false;
    }
    true
}

fn clear_lower_bits(mant: &mut [u64; 8], bits: u32) {
    if bits == 0 {
        return;
    }
    if bits >= 512 {
        *mant = [0; 8];
        return;
    }
    let full_words = (bits / 64) as usize;
    let rem_bits = bits % 64;
    for w in &mut mant[..full_words] {
        *w = 0;
    }
    if rem_bits != 0 {
        mant[full_words] &= !((1u64 << rem_bits) - 1);
    }
}

fn shr_512(m: [u64; 8], shift: u32) -> [u64; 8] {
    if shift == 0 {
        return m;
    }
    if shift >= 512 {
        return [0; 8];
    }
    let ws = (shift / 64) as usize;
    let bs = shift % 64;
    let mut out = [0u64; 8];
    for i in ws..8 {
        let mut v = m[i] >> bs;
        if bs != 0 && i + 1 < 8 {
            v |= m[i + 1] << (64 - bs);
        }
        out[i - ws] = v;
    }
    out
}

/// Places a 512-bit mantissa into the upper 8 limbs of a 576-bit buffer and shifts right by `shift`.
/// Returns `(shifted_576, sticky)`.
fn shr_576_from_512(m: [u64; 8], shift: u32) -> ([u64; 9], bool) {
    let mut buf = [0u64; 9];
    buf[1..9].copy_from_slice(&m);
    if shift == 0 {
        return (buf, false);
    }
    if shift >= 576 {
        return ([0; 9], m.iter().any(|&x| x != 0));
    }
    let ws = (shift / 64) as usize;
    let bs = shift % 64;
    let mut sticky = false;
    for &w in &buf[..ws] {
        if w != 0 {
            sticky = true;
            break;
        }
    }
    if !sticky && bs != 0 && (buf[ws] & ((1u64 << bs) - 1)) != 0 {
        sticky = true;
    }
    let mut out = [0u64; 9];
    for i in ws..9 {
        let mut v = buf[i] >> bs;
        if bs != 0 && i + 1 < 9 {
            v |= buf[i + 1] << (64 - bs);
        }
        out[i - ws] = v;
    }
    (out, sticky)
}

fn add_576(a: [u64; 9], b: [u64; 9]) -> ([u64; 9], bool) {
    let mut out = [0u64; 9];
    let mut carry = 0u128;
    for (i, slot) in out.iter_mut().enumerate() {
        let s = a[i] as u128 + b[i] as u128 + carry;
        *slot = s as u64;
        carry = s >> 64;
    }
    (out, carry != 0)
}

fn sub_576(a: [u64; 9], b: [u64; 9], sticky_borrow: bool) -> [u64; 9] {
    let mut out = [0u64; 9];
    let mut borrow = u128::from(sticky_borrow);
    for (i, slot) in out.iter_mut().enumerate() {
        let av = a[i] as u128;
        let bv = b[i] as u128 + borrow;
        if av >= bv {
            *slot = (av - bv) as u64;
            borrow = 0;
        } else {
            *slot = ((1u128 << 64) + av - bv) as u64;
            borrow = 1;
        }
    }
    out
}

fn sub_576_exact(a: [u64; 9], b: [u64; 9]) -> [u64; 9] {
    sub_576(a, b, false)
}

fn shr1_576_with_top(a: [u64; 9]) -> [u64; 9] {
    let mut out = [0u64; 9];
    for i in 0..8 {
        out[i] = (a[i] >> 1) | (a[i + 1] << 63);
    }
    out[8] = (a[8] >> 1) | (1u64 << 63);
    out
}

fn shl1_576(a: [u64; 9]) -> [u64; 9] {
    let mut out = [0u64; 9];
    out[0] = a[0] << 1;
    for i in 1..9 {
        out[i] = (a[i] << 1) | (a[i - 1] >> 63);
    }
    out
}

fn shl_576(a: [u64; 9], shift: u32) -> [u64; 9] {
    if shift == 0 {
        return a;
    }
    if shift >= 576 {
        return [0; 9];
    }
    let ws = (shift / 64) as usize;
    let bs = shift % 64;
    let mut out = [0u64; 9];
    for i in 0..9 {
        if i + ws < 9 {
            out[i + ws] |= a[i] << bs;
        }
        if bs != 0 && i + ws + 1 < 9 {
            out[i + ws + 1] |= a[i] >> (64 - bs);
        }
    }
    out
}

fn leading_zeros_576(a: &[u64; 9]) -> u32 {
    for i in (0..9).rev() {
        if a[i] != 0 {
            return ((8 - i) as u32) * 64 + a[i].leading_zeros();
        }
    }
    576
}

fn cmp_576(a: &[u64; 9], b: &[u64; 9]) -> Ordering {
    for i in (0..9).rev() {
        match a[i].cmp(&b[i]) {
            Ordering::Equal => continue,
            ord => return ord,
        }
    }
    Ordering::Equal
}

fn round_576_to_f512(
    buf: [u64; 9],
    sticky_in: bool,
    exp: i32,
    neg: bool,
) -> Result<F512, MathError> {
    let mut mant = [0u64; 8];
    mant.copy_from_slice(&buf[1..9]);
    let round_bit = (buf[0] & (1u64 << 63)) != 0;
    let sticky = sticky_in || (buf[0] & ((1u64 << 63) - 1)) != 0;
    finish_round_512(mant, round_bit, sticky, exp, neg)
}

fn finish_round_512(
    mut mant: [u64; 8],
    round_bit: bool,
    sticky: bool,
    mut exp: i32,
    neg: bool,
) -> Result<F512, MathError> {
    // Round-to-nearest-even
    let lsb_odd = (mant[0] & 1) != 0;
    if round_bit && (sticky || lsb_odd) {
        let mut carry = 1u128;
        for slot in mant.iter_mut() {
            let s = *slot as u128 + carry;
            *slot = s as u64;
            carry = s >> 64;
            if carry == 0 {
                break;
            }
        }
        if carry != 0 {
            mant = [0, 0, 0, 0, 0, 0, 0, 1u64 << 63];
            exp = exp.checked_add(1).ok_or(MathError::Overflow)?;
        }
    }
    if exp > MAX_EXP {
        return Err(MathError::Overflow);
    }
    if exp < MIN_EXP {
        return Ok(F512::ZERO);
    }
    Ok(F512 {
        mant,
        exp,
        neg,
        zero: false,
    })
}

fn mul_512_wide(a: &[u64; 8], b: &[u64; 8]) -> [u64; 16] {
    let mut out = [0u64; 16];
    for i in 0..8 {
        let ai = a[i] as u128;
        if ai == 0 {
            continue;
        }
        let mut carry = 0u128;
        for j in 0..8 {
            let prod = ai * (b[j] as u128) + (out[i + j] as u128) + carry;
            out[i + j] = prod as u64;
            carry = prod >> 64;
        }
        let mut k = i + 8;
        while carry != 0 && k < 16 {
            let s = out[k] as u128 + carry;
            out[k] = s as u64;
            carry = s >> 64;
            k += 1;
        }
    }
    out
}
