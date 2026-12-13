//! Hybrid exact 512-bit integer / exact 512-bit rational / custom 512-bit float (`F512`) tower.

use std::cmp::Ordering;
use std::fmt;

use super::float512::{F512, MAX_DISPLAY_DIGITS};
use super::int512::{I512, U512};

pub const DEFAULT_DEC_DIGITS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathError {
    DivByZero,
    Overflow,
    Domain,
    NotInteger,
    BitWidthOverflow,
}

impl MathError {
    pub fn message(self) -> &'static str {
        match self {
            Self::DivByZero => "0으로 나눌 수 없어",
            Self::Overflow => "결과 값이 허용 범위를 초과했어",
            Self::Domain => "정의역을 벗어난 입력이야",
            Self::NotInteger => "정수만 사용할 수 있는 연산이야",
            Self::BitWidthOverflow => "512비트 정수 범위를 초과했어",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Num {
    Int(I512),
    /// Reduced rational `num / den` with `den > 1` and `gcd(|num|, den) == 1`.
    Rat(I512, U512),
    /// Custom stack-allocated 512-bit precision floating-point (~154 decimal digits).
    Float(F512),
}

impl Num {
    pub const ZERO: Self = Self::Int(I512::ZERO);
    pub const ONE: Self = Self::Int(I512::ONE);

    #[inline]
    pub const fn from_i64(v: i64) -> Self {
        Self::Int(I512::from_i64(v))
    }

    #[inline]
    pub const fn from_u64(v: u64) -> Self {
        Self::Int(I512::from_u64(v))
    }

    #[inline]
    pub const fn from_u512(v: U512) -> Self {
        Self::Int(I512::from_u512(v))
    }

    #[inline]
    pub const fn from_f512(v: F512) -> Self {
        if v.zero {
            Self::ZERO
        } else {
            Self::Float(v)
        }
    }

    pub fn from_rat(num: I512, den: U512) -> Result<Self, MathError> {
        if den.is_zero() {
            return Err(MathError::DivByZero);
        }
        if num.is_zero() {
            return Ok(Self::ZERO);
        }
        if den.is_one() {
            return Ok(Self::Int(num));
        }
        let g = U512::gcd(num.mag, den);
        let (n_mag, _) = num.mag.div_rem(g).ok_or(MathError::DivByZero)?;
        let (d_mag, _) = den.div_rem(g).ok_or(MathError::DivByZero)?;
        if d_mag.is_one() {
            Ok(Self::Int(I512::from_parts(num.neg, n_mag)))
        } else {
            Ok(Self::Rat(I512::from_parts(num.neg, n_mag), d_mag))
        }
    }

    pub fn to_f512(self) -> Result<F512, MathError> {
        match self {
            Self::Int(i) => Ok(F512::from_i512(i)),
            Self::Rat(n, d) => F512::from_rat(n, d),
            Self::Float(f) => Ok(f),
        }
    }

    pub fn as_i512(self) -> Result<I512, MathError> {
        match self {
            Self::Int(i) => Ok(i),
            Self::Rat(_, _) => Err(MathError::NotInteger),
            Self::Float(f) => f.to_exact_i512().ok_or(MathError::NotInteger),
        }
    }

    pub fn as_nonneg_u512(self) -> Result<U512, MathError> {
        let i = self.as_i512()?;
        if i.is_neg() {
            return Err(MathError::Domain);
        }
        Ok(i.mag)
    }

    pub fn as_u32(self) -> Result<u32, MathError> {
        let i = self.as_i512()?;
        if i.is_neg() {
            return Err(MathError::Domain);
        }
        i.to_u32().ok_or(MathError::Overflow)
    }

    pub fn as_i64(self) -> Result<i64, MathError> {
        let i = self.as_i512()?;
        i.to_i64().ok_or(MathError::Overflow)
    }

    pub fn is_truthy(self) -> bool {
        match self {
            Self::Int(i) => !i.is_zero(),
            Self::Rat(n, _) => !n.is_zero(),
            Self::Float(f) => !f.is_zero(),
        }
    }

    pub fn is_zero(self) -> bool {
        !self.is_truthy()
    }

    pub fn is_neg(self) -> bool {
        match self {
            Self::Int(i) => i.is_neg(),
            Self::Rat(n, _) => n.is_neg(),
            Self::Float(f) => f.neg && !f.zero,
        }
    }

    pub fn format_compact(self) -> String {
        format!("{self}")
    }

    /// Parse a decimal/fractional/scientific literal. Exact `Int`/`Rat` up to 512-bit, else `F512`.
    pub fn parse_decimal(raw: &str) -> Option<Self> {
        let cleaned: String = raw.chars().filter(|&c| c != '_').collect();
        if cleaned.is_empty() {
            return None;
        }
        let (mant_part, exp_part) = match cleaned.find(['e', 'E']) {
            Some(idx) => (&cleaned[..idx], Some(&cleaned[idx + 1..])),
            None => (cleaned.as_str(), None),
        };
        let exp: i32 = match exp_part {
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
        let net_exp = exp.checked_sub(frac_len)?;

        let mut digits = String::with_capacity(int_part.len() + frac_len as usize);
        digits.push_str(int_part);
        if let Some(fp) = frac_part {
            digits.push_str(fp);
        }
        let trimmed = digits.trim_start_matches('0');
        if trimmed.is_empty() {
            return Some(Self::ZERO);
        }
        if let Some(mant) = U512::parse_radix(trimmed, 10) {
            if net_exp == 0 {
                return Some(Self::Int(I512::from_u512(mant)));
            } else if net_exp > 0 && net_exp <= 155 {
                if let Some(scale) = U512::from_u64(10).checked_pow(net_exp as u32) {
                    if let Some(v) = mant.checked_mul(scale) {
                        return Some(Self::Int(I512::from_u512(v)));
                    }
                }
            } else if net_exp < 0 && (-net_exp) <= 154 {
                if let Some(scale) = U512::from_u64(10).checked_pow((-net_exp) as u32) {
                    if let Ok(r) = Self::from_rat(I512::from_u512(mant), scale) {
                        return Some(r);
                    }
                }
            }
        }

        // Fall back to full 512-bit F512 (never truncated to f64!)
        F512::parse_decimal(&cleaned).map(Self::from_f512)
    }

    pub fn neg(self) -> Self {
        match self {
            Self::Int(i) => Self::Int(i.neg()),
            Self::Rat(n, d) => Self::Rat(n.neg(), d),
            Self::Float(f) => Self::from_f512(f.neg()),
        }
    }

    pub fn abs(self) -> Self {
        match self {
            Self::Int(i) => Self::Int(i.abs()),
            Self::Rat(n, d) => Self::Rat(n.abs(), d),
            Self::Float(f) => Self::from_f512(f.abs()),
        }
    }

    pub fn add(self, rhs: Self) -> Result<Self, MathError> {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => match a.checked_add(b) {
                Some(v) => Ok(Self::Int(v)),
                None => Ok(Self::from_f512(F512::from_i512(a).add(F512::from_i512(b))?)),
            },
            (Self::Int(a), Self::Rat(bn, bd)) => rat_add(a, U512::ONE, bn, bd),
            (Self::Rat(an, ad), Self::Int(b)) => rat_add(an, ad, b, U512::ONE),
            (Self::Rat(an, ad), Self::Rat(bn, bd)) => rat_add(an, ad, bn, bd),
            (a, b) => Ok(Self::from_f512(a.to_f512()?.add(b.to_f512()?)?)),
        }
    }

    pub fn sub(self, rhs: Self) -> Result<Self, MathError> {
        self.add(rhs.neg())
    }

    pub fn mul(self, rhs: Self) -> Result<Self, MathError> {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => match a.checked_mul(b) {
                Some(v) => Ok(Self::Int(v)),
                None => Ok(Self::from_f512(F512::from_i512(a).mul(F512::from_i512(b))?)),
            },
            (Self::Int(a), Self::Rat(bn, bd)) => rat_mul(a, U512::ONE, bn, bd),
            (Self::Rat(an, ad), Self::Int(b)) => rat_mul(an, ad, b, U512::ONE),
            (Self::Rat(an, ad), Self::Rat(bn, bd)) => rat_mul(an, ad, bn, bd),
            (a, b) => Ok(Self::from_f512(a.to_f512()?.mul(b.to_f512()?)?)),
        }
    }

    pub fn div(self, rhs: Self) -> Result<Self, MathError> {
        if rhs.is_zero() {
            return Err(MathError::DivByZero);
        }
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => {
                let signed_a = if b.neg { a.neg() } else { a };
                Self::from_rat(signed_a, b.mag)
            }
            (Self::Int(a), Self::Rat(bn, bd)) => {
                let inv_num = I512::from_parts(bn.neg, bd);
                rat_mul(a, U512::ONE, inv_num, bn.mag)
            }
            (Self::Rat(an, ad), Self::Int(b)) => {
                let signed_a = if b.neg { an.neg() } else { an };
                rat_mul(signed_a, ad, I512::ONE, b.mag)
            }
            (Self::Rat(an, ad), Self::Rat(bn, bd)) => {
                let inv_num = I512::from_parts(bn.neg, bd);
                rat_mul(an, ad, inv_num, bn.mag)
            }
            (a, b) => Ok(Self::from_f512(a.to_f512()?.div(b.to_f512()?)?)),
        }
    }

    pub fn idiv(self, rhs: Self) -> Result<Self, MathError> {
        if rhs.is_zero() {
            return Err(MathError::DivByZero);
        }
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => {
                let q = a.div_floor(b).ok_or(MathError::Overflow)?;
                Ok(Self::Int(q))
            }
            (a, b) => a.div(b)?.floor(),
        }
    }

    /// Truncating remainder `%` (C/Rust style).
    pub fn rem(self, rhs: Self) -> Result<Self, MathError> {
        if rhs.is_zero() {
            return Err(MathError::DivByZero);
        }
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => {
                let r = a.rem_trunc(b).ok_or(MathError::DivByZero)?;
                Ok(Self::Int(r))
            }
            (a, b) => {
                let q = a.div(b)?.trunc()?;
                a.sub(b.mul(q)?)
            }
        }
    }

    /// Euclidean modulo (`Mod[a, b]` in Wolfram Alpha: result has sign of `b`).
    pub fn modulo(self, rhs: Self) -> Result<Self, MathError> {
        if rhs.is_zero() {
            return Err(MathError::DivByZero);
        }
        let q = self.idiv(rhs)?;
        self.sub(rhs.mul(q)?)
    }

    pub fn pow(self, rhs: Self) -> Result<Self, MathError> {
        // Exact integer exponent cases
        if let Self::Int(exp) = rhs {
            if exp.is_zero() {
                return Ok(Self::ONE);
            }
            if let Some(e) = exp.mag.to_u64().and_then(|v| u32::try_from(v).ok()) {
                if !exp.neg {
                    match self {
                        Self::Int(base) => {
                            if let Some(mag) = base.mag.checked_pow(e) {
                                let neg = base.neg && (e & 1) != 0;
                                return Ok(Self::Int(I512::from_parts(neg, mag)));
                            }
                            return Ok(Self::from_f512(
                                F512::from_i512(base).pow_i64(e as i64)?,
                            ));
                        }
                        Self::Rat(n, d) => {
                            if let (Some(nm), Some(dm)) =
                                (n.mag.checked_pow(e), d.checked_pow(e))
                            {
                                let neg = n.neg && (e & 1) != 0;
                                return Self::from_rat(I512::from_parts(neg, nm), dm);
                            }
                            return Ok(Self::from_f512(self.to_f512()?.pow_i64(e as i64)?));
                        }
                        Self::Float(f) => return Ok(Self::from_f512(f.pow_i64(e as i64)?)),
                    }
                } else {
                    if self.is_zero() {
                        return Err(MathError::DivByZero);
                    }
                    match self {
                        Self::Int(base) => {
                            if let Some(den) = base.mag.checked_pow(e) {
                                let neg = base.neg && (e & 1) != 0;
                                return Self::from_rat(I512::from_parts(neg, U512::ONE), den);
                            }
                            return Ok(Self::from_f512(
                                F512::from_i512(base).pow_i64(-(e as i64))?,
                            ));
                        }
                        Self::Rat(n, d) => {
                            if let (Some(nm), Some(dm)) =
                                (d.checked_pow(e), n.mag.checked_pow(e))
                            {
                                let neg = n.neg && (e & 1) != 0;
                                return Self::from_rat(I512::from_parts(neg, nm), dm);
                            }
                            return Ok(Self::from_f512(self.to_f512()?.pow_i64(-(e as i64))?));
                        }
                        Self::Float(f) => return Ok(Self::from_f512(f.pow_i64(-(e as i64))?)),
                    }
                }
            }
        }

        // Exact unit-fraction root: x^(1/k)
        if let Self::Rat(en, ed) = rhs {
            if !en.neg && en.mag.is_one() {
                if let Some(k) = ed.to_u64().and_then(|v| u32::try_from(v).ok()) {
                    if let Some(exact) = self.try_exact_root(k)? {
                        return Ok(exact);
                    }
                }
            }
        }

        let bf = self.to_f512()?;
        let ef = rhs.to_f512()?;
        Ok(Self::from_f512(bf.pow(ef)?))
    }

    pub fn try_exact_root(self, k: u32) -> Result<Option<Self>, MathError> {
        if k == 0 {
            return Err(MathError::DivByZero);
        }
        if k == 1 {
            return Ok(Some(self));
        }
        match self {
            Self::Int(i) => {
                if i.is_neg() && (k & 1) == 0 {
                    return Err(MathError::Domain);
                }
                if let Some(r) = i.mag.iroot(k) {
                    if r.checked_pow(k) == Some(i.mag) {
                        return Ok(Some(Self::Int(I512::from_parts(i.neg, r))));
                    }
                }
                Ok(None)
            }
            Self::Rat(n, d) => {
                if n.is_neg() && (k & 1) == 0 {
                    return Err(MathError::Domain);
                }
                if let (Some(rn), Some(rd)) = (n.mag.iroot(k), d.iroot(k)) {
                    if rn.checked_pow(k) == Some(n.mag) && rd.checked_pow(k) == Some(d) {
                        return Ok(Some(Self::from_rat(I512::from_parts(n.neg, rn), rd)?));
                    }
                }
                Ok(None)
            }
            Self::Float(_) => Ok(None),
        }
    }

    pub fn sqrt(self) -> Result<Self, MathError> {
        if let Some(exact) = self.try_exact_root(2)? {
            return Ok(exact);
        }
        Ok(Self::from_f512(self.to_f512()?.sqrt()?))
    }

    pub fn cbrt(self) -> Result<Self, MathError> {
        if let Some(exact) = self.try_exact_root(3)? {
            return Ok(exact);
        }
        Ok(Self::from_f512(self.to_f512()?.cbrt()?))
    }

    pub fn floor(self) -> Result<Self, MathError> {
        match self {
            Self::Int(i) => Ok(Self::Int(i)),
            Self::Rat(n, d) => {
                let (q, r) = n.mag.div_rem(d).ok_or(MathError::DivByZero)?;
                if !n.neg {
                    Ok(Self::Int(I512::from_u512(q)))
                } else if r.is_zero() {
                    Ok(Self::Int(I512::from_parts(true, q)))
                } else {
                    let q1 = q.checked_add_u64(1).ok_or(MathError::Overflow)?;
                    Ok(Self::Int(I512::from_parts(true, q1)))
                }
            }
            Self::Float(f) => {
                let fl = f.floor()?;
                Ok(fl.to_exact_i512().map_or(Self::from_f512(fl), Self::Int))
            }
        }
    }

    pub fn ceil(self) -> Result<Self, MathError> {
        match self {
            Self::Int(i) => Ok(Self::Int(i)),
            Self::Rat(n, d) => {
                let (q, r) = n.mag.div_rem(d).ok_or(MathError::DivByZero)?;
                if n.neg {
                    Ok(Self::Int(I512::from_parts(true, q)))
                } else if r.is_zero() {
                    Ok(Self::Int(I512::from_u512(q)))
                } else {
                    let q1 = q.checked_add_u64(1).ok_or(MathError::Overflow)?;
                    Ok(Self::Int(I512::from_u512(q1)))
                }
            }
            Self::Float(f) => {
                let cl = f.ceil()?;
                Ok(cl.to_exact_i512().map_or(Self::from_f512(cl), Self::Int))
            }
        }
    }

    pub fn trunc(self) -> Result<Self, MathError> {
        match self {
            Self::Int(i) => Ok(Self::Int(i)),
            Self::Rat(n, d) => {
                let (q, _) = n.mag.div_rem(d).ok_or(MathError::DivByZero)?;
                Ok(Self::Int(I512::from_parts(n.neg, q)))
            }
            Self::Float(f) => {
                let tr = f.trunc();
                Ok(tr.to_exact_i512().map_or(Self::from_f512(tr), Self::Int))
            }
        }
    }

    pub fn round(self) -> Result<Self, MathError> {
        match self {
            Self::Int(i) => Ok(Self::Int(i)),
            Self::Rat(n, d) => {
                let (q, r) = n.mag.div_rem(d).ok_or(MathError::DivByZero)?;
                let bump = match r.checked_shl(1) {
                    Some(tr) => tr >= d,
                    None => true,
                };
                if bump {
                    let q1 = q.checked_add_u64(1).ok_or(MathError::Overflow)?;
                    Ok(Self::Int(I512::from_parts(n.neg, q1)))
                } else {
                    Ok(Self::Int(I512::from_parts(n.neg, q)))
                }
            }
            Self::Float(f) => {
                let rd = f.round()?;
                Ok(rd.to_exact_i512().map_or(Self::from_f512(rd), Self::Int))
            }
        }
    }

    pub fn cmp_num(self, rhs: Self) -> Ordering {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => a.cmp(&b),
            (Self::Int(a), Self::Rat(bn, bd)) => cmp_rat(a, U512::ONE, bn, bd),
            (Self::Rat(an, ad), Self::Int(b)) => cmp_rat(an, ad, b, U512::ONE),
            (Self::Rat(an, ad), Self::Rat(bn, bd)) => cmp_rat(an, ad, bn, bd),
            (a, b) => match (a.to_f512(), b.to_f512()) {
                (Ok(af), Ok(bf)) => af.cmp_val(bf),
                _ => Ordering::Equal,
            },
        }
    }

    pub fn eq_num(self, rhs: Self) -> bool {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Rat(an, ad), Self::Rat(bn, bd)) => an == bn && ad == bd,
            (Self::Int(_), Self::Rat(_, _)) | (Self::Rat(_, _), Self::Int(_)) => false,
            (a, b) => match (a.to_f512(), b.to_f512()) {
                (Ok(af), Ok(bf)) => af.cmp_val(bf) == Ordering::Equal,
                _ => false,
            },
        }
    }

    pub fn to_fraction_string(self) -> String {
        match self {
            Self::Int(i) => i.to_string(),
            Self::Rat(n, d) => format!("{}/{}", n, d),
            Self::Float(f) => {
                if let Some((p, q)) = f512_to_simple_rat(f) {
                    if q == 1 {
                        p.to_string()
                    } else {
                        format!("{}/{}", p, q)
                    }
                } else {
                    f.format_sig(DEFAULT_DEC_DIGITS)
                }
            }
        }
    }

    /// Format with explicit decimal precision (`N[expr, sig_digits]`, 1..=150).
    pub fn format_precision(self, sig_digits: usize) -> Result<String, MathError> {
        let sig = sig_digits.clamp(1, MAX_DISPLAY_DIGITS);
        let f = self.to_f512()?;
        Ok(f.format_sig(sig))
    }

    /// Wolfram-Alpha-style display: exact fraction alongside exact (`=`) or approximate (`≈`) decimal.
    pub fn format_wolfram(self) -> String {
        match self {
            Self::Int(i) => i.to_string(),
            Self::Rat(n, d) => format_rat_wolfram(n, d),
            Self::Float(f) => {
                if let Some((p, q)) = f512_to_simple_rat(f) {
                    if q == 1 {
                        p.to_string()
                    } else {
                        format_rat_wolfram(I512::from_i64(p), U512::from_u64(q))
                    }
                } else {
                    f.format_sig(DEFAULT_DEC_DIGITS)
                }
            }
        }
    }
}

impl fmt::Display for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Int(i) => fmt::Display::fmt(&i, f),
            Self::Rat(n, d) => write!(f, "{}/{}", n, d),
            Self::Float(v) => f.write_str(&v.format_sig(DEFAULT_DEC_DIGITS)),
        }
    }
}

fn rat_add(an: I512, ad: U512, bn: I512, bd: U512) -> Result<Num, MathError> {
    let g = U512::gcd(ad, bd);
    let (ad_g, _) = ad.div_rem(g).ok_or(MathError::DivByZero)?;
    let (bd_g, _) = bd.div_rem(g).ok_or(MathError::DivByZero)?;
    let exact = (|| -> Option<Num> {
        let t1 = an.checked_mul(I512::from_u512(bd_g))?;
        let t2 = bn.checked_mul(I512::from_u512(ad_g))?;
        let num = t1.checked_add(t2)?;
        let den = ad_g.checked_mul(bd)?;
        Num::from_rat(num, den).ok()
    })();
    match exact {
        Some(n) => Ok(n),
        None => {
            let af = F512::from_rat(an, ad)?;
            let bf = F512::from_rat(bn, bd)?;
            Ok(Num::from_f512(af.add(bf)?))
        }
    }
}

fn rat_mul(an: I512, ad: U512, bn: I512, bd: U512) -> Result<Num, MathError> {
    let g1 = U512::gcd(an.mag, bd);
    let g2 = U512::gcd(bn.mag, ad);
    let (a_mag, _) = an.mag.div_rem(g1).ok_or(MathError::DivByZero)?;
    let (d2, _) = bd.div_rem(g1).ok_or(MathError::DivByZero)?;
    let (b_mag, _) = bn.mag.div_rem(g2).ok_or(MathError::DivByZero)?;
    let (d1, _) = ad.div_rem(g2).ok_or(MathError::DivByZero)?;
    let exact = (|| -> Option<Num> {
        let num_mag = a_mag.checked_mul(b_mag)?;
        let den = d1.checked_mul(d2)?;
        let num = I512::from_parts(an.neg ^ bn.neg, num_mag);
        Num::from_rat(num, den).ok()
    })();
    match exact {
        Some(n) => Ok(n),
        None => {
            let af = F512::from_rat(an, ad)?;
            let bf = F512::from_rat(bn, bd)?;
            Ok(Num::from_f512(af.mul(bf)?))
        }
    }
}

fn cmp_rat(an: I512, ad: U512, bn: I512, bd: U512) -> Ordering {
    match (an.is_neg(), bn.is_neg()) {
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        _ => {}
    }
    let lhs = an.mag.checked_mul(bd);
    let rhs = bn.mag.checked_mul(ad);
    let mag_ord = match (lhs, rhs) {
        (Some(l), Some(r)) => l.cmp(&r),
        _ => match (F512::from_rat(an.abs(), ad), F512::from_rat(bn.abs(), bd)) {
            (Ok(af), Ok(bf)) => af.cmp_val(bf),
            _ => Ordering::Equal,
        },
    };
    if an.is_neg() {
        mag_ord.reverse()
    } else {
        mag_ord
    }
}

fn format_rat_wolfram(n: I512, d: U512) -> String {
    let (dec, is_exact) = format_rat_info(n, d);
    let sym = if is_exact { "=" } else { "≈" };
    format!("{}/{}\n{} {}", n, d, sym, dec)
}

/// Returns `(decimal_string, is_exact)`.
fn format_rat_info(n: I512, d: U512) -> (String, bool) {
    // Check if denominator is 2^a * 5^b (exact terminating decimal).
    let mut tmp = d;
    let c2 = tmp.trailing_zeros();
    tmp = tmp.shr(c2);
    let mut c5 = 0u32;
    while let Some((q, r)) = tmp.div_rem_u64(5) {
        if r == 0 {
            tmp = q;
            c5 += 1;
        } else {
            break;
        }
    }
    let exact_digits = if tmp.is_one() {
        Some(c2.max(c5))
    } else {
        None
    };

    const MAX_EXACT_DIGITS: u32 = 64;
    const REPEAT_DIGITS: u32 = DEFAULT_DEC_DIGITS as u32;

    let (mut int_part, mut rem) = n.mag.div_rem(d).unwrap();
    if int_part.is_zero() {
        if let Ok(f) = F512::from_rat(n, d) {
            // Very small magnitude: use scientific notation so we don't print "0".
            if !f.zero && f.exp < -40 && exact_digits.is_none_or(|k| k > 32) {
                return (f.format_sig(DEFAULT_DEC_DIGITS), false);
            }
        }
    }

    let (max_digits, is_exact) = match exact_digits {
        Some(k) if k <= MAX_EXACT_DIGITS => (k, true),
        _ => (REPEAT_DIGITS, false),
    };

    let mut digits = Vec::with_capacity(max_digits as usize + 1);
    for _ in 0..=max_digits {
        if rem.is_zero() {
            break;
        }
        let (q_digit, next_rem) = mul10_div_rem(rem, d);
        digits.push(q_digit);
        rem = next_rem;
    }

    if digits.len() > max_digits as usize {
        let guard = digits.pop().unwrap();
        if guard >= 5 {
            let mut carry = 1u8;
            for digit in digits.iter_mut().rev() {
                let s = *digit + carry;
                if s >= 10 {
                    *digit = s - 10;
                    carry = 1;
                } else {
                    *digit = s;
                    carry = 0;
                    break;
                }
            }
            if carry != 0 {
                int_part = int_part.checked_add_u64(1).unwrap_or(int_part);
            }
        }
    }

    while digits.last() == Some(&0) {
        digits.pop();
    }

    let mut out = String::new();
    if n.neg && (!int_part.is_zero() || !digits.is_empty()) {
        out.push('-');
    }
    out.push_str(&int_part.to_string());
    if !digits.is_empty() {
        out.push('.');
        for d in digits {
            out.push((b'0' + d) as char);
        }
    }
    (out, is_exact)
}

/// Continued-fraction recognizer for simple exact rationals (den <= 1000, rel err <= 1e-12)
/// verified directly in 512-bit precision.
fn f512_to_simple_rat(v: F512) -> Option<(i64, u64)> {
    if v.zero {
        return Some((0, 1));
    }
    // Only recognize values in [2^-30, 2^40] (~[1e-9, 1e12]).
    if v.exp < -30 || v.exp > 40 {
        return None;
    }
    let abs = v.to_f64().abs();
    if !abs.is_finite() || !(1e-9..=1e12).contains(&abs) {
        return None;
    }

    const MAX_DEN: i128 = 1000;
    let mut x = abs;
    let mut p0: i128 = 0;
    let mut q0: i128 = 1;
    let mut p1: i128 = 1;
    let mut q1: i128 = 0;

    for _ in 0..32 {
        let a = x.floor() as i128;
        let p2 = a.checked_mul(p1)?.checked_add(p0)?;
        let q2 = a.checked_mul(q1)?.checked_add(q0)?;
        if q2 > MAX_DEN {
            break;
        }
        p0 = p1;
        q0 = q1;
        p1 = p2;
        q1 = q2;

        // Verify candidate p1/q1 directly in 512-bit arithmetic (rel err < 2^-45 ≈ 2.8e-14).
        let p_signed = if v.neg { -p1 } else { p1 };
        let (Ok(p_i64), Ok(q_u64)) = (i64::try_from(p_signed), u64::try_from(q1)) else {
            break;
        };
        if let Ok(cand) = F512::from_i64(p_i64).div(F512::from_u64(q_u64)) {
            if let Ok(diff) = v.sub(cand) {
                if diff.zero || diff.exp < v.exp - 45 {
                    return Some((p_i64, q_u64));
                }
            }
        }
        let frac = x - (a as f64);
        if frac.abs() < 1e-15 {
            break;
        }
        x = 1.0 / frac;
        if !x.is_finite() || x > 1e15 {
            break;
        }
    }
    None
}

/// Computes `(rem * 10) / d` and `(rem * 10) % d` for `rem < d`, never overflowing.
fn mul10_div_rem(rem: U512, d: U512) -> (u8, U512) {
    if let Some(r10) = rem.checked_mul_u64(10) {
        let (q, r) = r10.div_rem(d).unwrap();
        return (q.0[0] as u8, r);
    }
    let mut acc = U512::ZERO;
    let mut q = 0u8;
    for _ in 0..10 {
        let mut s = [0u64; 9];
        let mut carry = 0u128;
        for (i, slot) in s.iter_mut().enumerate() {
            let v = acc.0[i] as u128 + rem.0[i] as u128 + carry;
            *slot = v as u64;
            carry = v >> 64;
        }
        let ge = carry != 0 || U512(s) >= d;
        if ge {
            let mut borrow = 0u128;
            for (i, slot) in s.iter_mut().enumerate() {
                let a = *slot as u128;
                let b = d.0[i] as u128 + borrow;
                if a >= b {
                    *slot = (a - b) as u64;
                    borrow = 0;
                } else {
                    *slot = ((1u128 << 64) + a - b) as u64;
                    borrow = 1;
                }
            }
            q += 1;
        }
        acc = U512(s);
    }
    (q, acc)
}
