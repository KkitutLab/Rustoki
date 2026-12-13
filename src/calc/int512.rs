//! Fixed-width 512-bit exact integer arithmetic (zero-heap, stack-allocated).
//!
//! `U512` represents integers in `0 ..= 2^512` (inclusive of `2^512` so expressions
//! like `2^512 - 1` and `(1 << 512) - 1` evaluate with full 512-bit precision).
//! `I512` represents signed integers in `-2^512 ..= 2^512`.

use std::cmp::Ordering;
use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct U512(pub [u64; 9]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct I512 {
    pub neg: bool,
    pub mag: U512,
}

impl U512 {
    pub const ZERO: Self = Self([0; 9]);
    pub const ONE: Self = Self([1, 0, 0, 0, 0, 0, 0, 0, 0]);
    pub const TWO: Self = Self([2, 0, 0, 0, 0, 0, 0, 0, 0]);
    /// `2^512 - 1` (largest 512-bit unsigned integer).
    pub const BIT512_MAX: Self = Self([
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        0,
    ]);
    /// Exact boundary `2^512`.
    pub const TWO_POW_512: Self = Self([0, 0, 0, 0, 0, 0, 0, 0, 1]);

    #[inline]
    pub const fn from_u64(v: u64) -> Self {
        Self([v, 0, 0, 0, 0, 0, 0, 0, 0])
    }

    #[inline]
    pub fn in_range(self) -> bool {
        self.0[8] == 0
            || (self.0[8] == 1
                && self.0[0] == 0
                && self.0[1] == 0
                && self.0[2] == 0
                && self.0[3] == 0
                && self.0[4] == 0
                && self.0[5] == 0
                && self.0[6] == 0
                && self.0[7] == 0)
    }

    #[inline]
    pub fn is_zero(self) -> bool {
        self.0 == [0; 9]
    }

    #[inline]
    pub fn is_one(self) -> bool {
        self.0 == Self::ONE.0
    }

    #[inline]
    pub fn is_even(self) -> bool {
        (self.0[0] & 1) == 0
    }

    #[inline]
    pub fn to_u64(self) -> Option<u64> {
        if self.0[1..].iter().all(|&x| x == 0) {
            Some(self.0[0])
        } else {
            None
        }
    }

    pub fn bit_len(self) -> u32 {
        for i in (0..9).rev() {
            if self.0[i] != 0 {
                return (i as u32) * 64 + (64 - self.0[i].leading_zeros());
            }
        }
        0
    }

    pub fn trailing_zeros(self) -> u32 {
        for i in 0..9 {
            if self.0[i] != 0 {
                return (i as u32) * 64 + self.0[i].trailing_zeros();
            }
        }
        0
    }

    pub fn popcount(self) -> u32 {
        self.0.iter().map(|x| x.count_ones()).sum()
    }

    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        let mut out = [0u64; 9];
        let mut carry = 0u128;
        for (i, slot) in out.iter_mut().enumerate() {
            let sum = self.0[i] as u128 + rhs.0[i] as u128 + carry;
            *slot = sum as u64;
            carry = sum >> 64;
        }
        if carry != 0 {
            return None;
        }
        let res = Self(out);
        if res.in_range() {
            Some(res)
        } else {
            None
        }
    }

    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        let mut out = [0u64; 9];
        let mut borrow = 0u128;
        for (i, slot) in out.iter_mut().enumerate() {
            let a = self.0[i] as u128;
            let b = rhs.0[i] as u128 + borrow;
            if a >= b {
                *slot = (a - b) as u64;
                borrow = 0;
            } else {
                *slot = ((1u128 << 64) + a - b) as u64;
                borrow = 1;
            }
        }
        if borrow != 0 {
            None
        } else {
            Some(Self(out))
        }
    }

    pub fn checked_mul(self, rhs: Self) -> Option<Self> {
        let wide = mul_wide(&self.0, &rhs.0);
        if wide[9..].iter().any(|&x| x != 0) {
            return None;
        }
        let mut out = [0u64; 9];
        out.copy_from_slice(&wide[..9]);
        let res = Self(out);
        if res.in_range() {
            Some(res)
        } else {
            None
        }
    }

    pub fn checked_mul_u64(self, rhs: u64) -> Option<Self> {
        let mut out = [0u64; 9];
        let mut carry = 0u128;
        for (i, slot) in out.iter_mut().enumerate() {
            let prod = self.0[i] as u128 * rhs as u128 + carry;
            *slot = prod as u64;
            carry = prod >> 64;
        }
        if carry != 0 {
            return None;
        }
        let res = Self(out);
        if res.in_range() {
            Some(res)
        } else {
            None
        }
    }

    pub fn checked_add_u64(self, rhs: u64) -> Option<Self> {
        self.checked_add(Self::from_u64(rhs))
    }

    pub fn div_rem_u64(self, d: u64) -> Option<(Self, u64)> {
        if d == 0 {
            return None;
        }
        let mut q = [0u64; 9];
        let mut rem = 0u128;
        let d128 = d as u128;
        for i in (0..9).rev() {
            let cur = (rem << 64) | (self.0[i] as u128);
            q[i] = (cur / d128) as u64;
            rem = cur % d128;
        }
        Some((Self(q), rem as u64))
    }

    pub fn div_rem(self, rhs: Self) -> Option<(Self, Self)> {
        if rhs.is_zero() {
            return None;
        }
        if let Some(d) = rhs.to_u64() {
            let (q, r) = self.div_rem_u64(d)?;
            return Some((q, Self::from_u64(r)));
        }
        match self.cmp(&rhs) {
            Ordering::Less => return Some((Self::ZERO, self)),
            Ordering::Equal => return Some((Self::ONE, Self::ZERO)),
            Ordering::Greater => {}
        }
        let mut num = [0u64; 18];
        num[..9].copy_from_slice(&self.0);
        let (q_wide, r) = div_rem_wide(num, rhs.0);
        let mut q = [0u64; 9];
        q.copy_from_slice(&q_wide[..9]);
        Some((Self(q), Self(r)))
    }

    pub fn checked_shl(self, shift: u32) -> Option<Self> {
        if self.is_zero() || shift == 0 {
            return Some(self);
        }
        let bl = self.bit_len();
        if bl + shift > 513 {
            return None;
        }
        let word_shift = (shift / 64) as usize;
        let bit_shift = shift % 64;
        let mut out = [0u64; 9];
        for i in 0..9 {
            let v = self.0[i];
            if v == 0 {
                continue;
            }
            if i + word_shift < 9 {
                out[i + word_shift] |= v << bit_shift;
            } else {
                return None;
            }
            if bit_shift != 0 {
                let hi = v >> (64 - bit_shift);
                if hi != 0 {
                    if i + word_shift + 1 < 9 {
                        out[i + word_shift + 1] |= hi;
                    } else {
                        return None;
                    }
                }
            }
        }
        let res = Self(out);
        if res.in_range() {
            Some(res)
        } else {
            None
        }
    }

    pub fn shr(self, shift: u32) -> Self {
        if shift == 0 || self.is_zero() {
            return self;
        }
        if shift >= 576 {
            return Self::ZERO;
        }
        let word_shift = (shift / 64) as usize;
        let bit_shift = shift % 64;
        let mut out = [0u64; 9];
        for i in word_shift..9 {
            let mut v = self.0[i] >> bit_shift;
            if bit_shift != 0 && i + 1 < 9 {
                v |= self.0[i + 1] << (64 - bit_shift);
            }
            out[i - word_shift] = v;
        }
        Self(out)
    }

    pub fn checked_pow(self, mut exp: u32) -> Option<Self> {
        if exp == 0 {
            return Some(Self::ONE);
        }
        if self.is_zero() {
            return Some(Self::ZERO);
        }
        if self.is_one() {
            return Some(Self::ONE);
        }
        if self == Self::TWO {
            return if exp <= 512 {
                Self::ONE.checked_shl(exp)
            } else {
                None
            };
        }
        let mut base = self;
        let mut acc = Self::ONE;
        while exp > 0 {
            if (exp & 1) != 0 {
                acc = acc.checked_mul(base)?;
            }
            exp >>= 1;
            if exp > 0 {
                base = base.checked_mul(base)?;
            }
        }
        Some(acc)
    }

    /// Modular multiplication `(a * b) % m` using full 1024-bit widening intermediate.
    pub fn mul_mod(a: Self, b: Self, m: Self) -> Option<Self> {
        if m.is_zero() {
            return None;
        }
        if m.is_one() {
            return Some(Self::ZERO);
        }
        let wide = mul_wide(&a.0, &b.0);
        let (_, rem) = div_rem_wide(wide, m.0);
        Some(Self(rem))
    }

    /// Modular exponentiation `(base ^ exp) % m` up to full 512-bit operands.
    pub fn pow_mod(base: Self, mut exp: Self, m: Self) -> Option<Self> {
        if m.is_zero() {
            return None;
        }
        if m.is_one() {
            return Some(Self::ZERO);
        }
        let (_, mut b) = base.div_rem(m)?;
        let mut res = Self::ONE;
        while !exp.is_zero() {
            if !exp.is_even() {
                res = Self::mul_mod(res, b, m)?;
            }
            exp = exp.shr(1);
            if !exp.is_zero() {
                b = Self::mul_mod(b, b, m)?;
            }
        }
        Some(res)
    }

    /// Binary GCD (Stein's algorithm), exact up to 512 bits.
    pub fn gcd(mut a: Self, mut b: Self) -> Self {
        if a.is_zero() {
            return b;
        }
        if b.is_zero() {
            return a;
        }
        let shift = a.trailing_zeros().min(b.trailing_zeros());
        a = a.shr(a.trailing_zeros());
        loop {
            b = b.shr(b.trailing_zeros());
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            b = b.checked_sub(a).unwrap_or(Self::ZERO);
            if b.is_zero() {
                break;
            }
        }
        a.checked_shl(shift).unwrap_or(a)
    }

    pub fn lcm(a: Self, b: Self) -> Option<Self> {
        if a.is_zero() || b.is_zero() {
            return Some(Self::ZERO);
        }
        let g = Self::gcd(a, b);
        let (q, _) = a.div_rem(g)?;
        q.checked_mul(b)
    }

    /// Exact integer square root `floor(sqrt(self))` via Newton's method.
    pub fn isqrt(self) -> Self {
        if self.is_zero() || self.is_one() {
            return self;
        }
        let bl = self.bit_len();
        let mut x = Self::ONE
            .checked_shl(bl.div_ceil(2))
            .unwrap_or(Self::TWO_POW_512);
        loop {
            let (q, _) = self.div_rem(x).unwrap();
            let sum = add_unbounded(x.0, q.0);
            let next = shr1_unbounded(sum);
            if next >= x {
                return x;
            }
            x = next;
        }
    }

    /// Exact integer k-th root `floor(self^(1/k))` for `k >= 1`.
    pub fn iroot(self, k: u32) -> Option<Self> {
        if k == 0 {
            return None;
        }
        if k == 1 || self.is_zero() || self.is_one() {
            return Some(self);
        }
        if k == 2 {
            return Some(self.isqrt());
        }
        let bl = self.bit_len();
        if k >= bl {
            return Some(Self::ONE);
        }
        // Binary search on [1, 2^ceil(bl/k)]
        let hi_bits = bl.div_ceil(k);
        let mut lo = Self::ONE;
        let mut hi = Self::ONE.checked_shl(hi_bits).unwrap_or(Self::TWO_POW_512);
        while lo < hi {
            // mid = (lo + hi + 1) / 2
            let sum = add_unbounded(add_unbounded(lo.0, hi.0), Self::ONE.0);
            let mid = shr1_unbounded(sum);
            match mid.checked_pow(k) {
                Some(p) if p <= self => lo = mid,
                _ => hi = mid.checked_sub(Self::ONE).unwrap_or(Self::ZERO),
            }
        }
        Some(lo)
    }

    /// Miller-Rabin primality test (deterministic up to 2^81, < 4^-16 error up to 512-bit).
    pub fn is_prime(self) -> bool {
        if self < Self::TWO {
            return false;
        }
        const SMALL_PRIMES: &[u64] = &[
            2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83,
            89, 97, 101, 103, 107, 109, 113, 127,
        ];
        for &p in SMALL_PRIMES {
            let pu = Self::from_u64(p);
            if self == pu {
                return true;
            }
            if let Some((_, r)) = self.div_rem_u64(p) {
                if r == 0 {
                    return false;
                }
            }
        }
        if self.to_u64().is_some_and(|v| v < 127 * 127) {
            return true;
        }

        let n_minus_1 = self.checked_sub(Self::ONE).unwrap();
        let s = n_minus_1.trailing_zeros();
        let d = n_minus_1.shr(s);

        const BASES: &[u64] = &[2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53];
        'witness: for &a in BASES {
            let au = Self::from_u64(a);
            if au >= self {
                continue;
            }
            let Some(mut x) = Self::pow_mod(au, d, self) else {
                return false;
            };
            if x.is_one() || x == n_minus_1 {
                continue;
            }
            for _ in 1..s {
                let Some(next) = Self::mul_mod(x, x, self) else {
                    return false;
                };
                x = next;
                if x == n_minus_1 {
                    continue 'witness;
                }
            }
            return false;
        }
        true
    }

    /// Exact factorial `n!` if it fits in 512 bits (up to `98!`).
    pub fn factorial(n: u32) -> Option<Self> {
        if n > 98 {
            return None;
        }
        let mut acc = Self::ONE;
        for i in 2..=n as u64 {
            acc = acc.checked_mul_u64(i)?;
        }
        Some(acc)
    }

    /// Exact double factorial `n!!` if it fits in 512 bits.
    pub fn double_factorial(n: u32) -> Option<Self> {
        let mut acc = Self::ONE;
        let mut i = n as u64;
        while i > 1 {
            acc = acc.checked_mul_u64(i)?;
            i -= 2;
        }
        Some(acc)
    }

    /// Exact permutation `P(n, r)` if it fits in 512 bits.
    pub fn perm(n: u32, r: u32) -> Option<Self> {
        if r > n {
            return Some(Self::ZERO);
        }
        let mut acc = Self::ONE;
        for i in (n - r + 1)..=n {
            acc = acc.checked_mul_u64(i as u64)?;
        }
        Some(acc)
    }

    /// Exact combination `C(n, r)` if it fits in 512 bits.
    pub fn comb(n: u32, r: u32) -> Option<Self> {
        if r > n {
            return Some(Self::ZERO);
        }
        let k = r.min(n - r);
        let mut acc = Self::ONE;
        for i in 1..=k {
            let num = (n - k + i) as u64;
            let den = i as u64;
            let g = gcd_u64(num, den);
            let den_r = den / g;
            let num_r = num / g;
            let (q, rem) = acc.div_rem_u64(den_r)?;
            debug_assert_eq!(rem, 0);
            acc = q.checked_mul_u64(num_r)?;
        }
        Some(acc)
    }

    /// Exact Fibonacci `F(n)` via fast doubling (fits in 512 bits up to `F(738)`).
    pub fn fib(n: u32) -> Option<Self> {
        if n == 0 {
            return Some(Self::ZERO);
        }
        if n > 739 {
            return None;
        }
        // Returns (F(k), F(k+1))
        fn fib_pair(k: u32) -> Option<(U512, U512)> {
            if k == 0 {
                return Some((U512::ZERO, U512::ONE));
            }
            let (a, b) = fib_pair(k >> 1)?;
            // c = a * (2*b - a)
            let two_b = b.checked_shl(1)?;
            let factor = two_b.checked_sub(a)?;
            let c = a.checked_mul(factor)?;
            // d = a^2 + b^2
            let d = a.checked_mul(a)?.checked_add(b.checked_mul(b)?)?;
            if (k & 1) == 0 {
                Some((c, d))
            } else {
                Some((d, c.checked_add(d)?))
            }
        }
        Some(fib_pair(n)?.0)
    }

    pub fn parse_radix(s: &str, radix: u32) -> Option<Self> {
        if !(2..=36).contains(&radix) {
            return None;
        }
        let mut acc = Self::ZERO;
        let mut any = false;
        let r64 = radix as u64;
        for b in s.bytes() {
            if b == b'_' {
                continue;
            }
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u32,
                b'a'..=b'z' => (b - b'a' + 10) as u32,
                b'A'..=b'Z' => (b - b'A' + 10) as u32,
                _ => return None,
            };
            if d >= radix {
                return None;
            }
            any = true;
            acc = acc.checked_mul_u64(r64)?;
            acc = acc.checked_add_u64(d as u64)?;
        }
        if any {
            Some(acc)
        } else {
            None
        }
    }

    pub fn to_radix_string(self, radix: u32) -> Option<String> {
        if !(2..=36).contains(&radix) {
            return None;
        }
        if self.is_zero() {
            return Some("0".to_string());
        }
        if radix == 10 {
            return Some(self.to_string());
        }
        const DIGITS: &[u8] = b"0123456789abcdef";
        if radix == 16 || radix == 2 || radix == 8 {
            let mut cur = self;
            let mut out = Vec::new();
            let r64 = radix as u64;
            while !cur.is_zero() {
                let (q, r) = cur.div_rem_u64(r64)?;
                out.push(DIGITS[r as usize]);
                cur = q;
            }
            out.reverse();
            return String::from_utf8(out).ok();
        }
        let mut cur = self;
        let mut out = Vec::new();
        let r64 = radix as u64;
        while !cur.is_zero() {
            let (q, r) = cur.div_rem_u64(r64)?;
            let ch = if r < 10 {
                b'0' + r as u8
            } else {
                b'a' + (r as u8 - 10)
            };
            out.push(ch);
            cur = q;
        }
        out.reverse();
        String::from_utf8(out).ok()
    }
}

impl Ord for U512 {
    fn cmp(&self, other: &Self) -> Ordering {
        for i in (0..9).rev() {
            match self.0[i].cmp(&other.0[i]) {
                Ordering::Equal => continue,
                ord => return ord,
            }
        }
        Ordering::Equal
    }
}

impl PartialOrd for U512 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for U512 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_zero() {
            return f.write_str("0");
        }
        // Extract 19 decimal digits at a time using 10^19 < 2^64.
        const BASE: u64 = 10_000_000_000_000_000_000;
        let mut chunks = [0u64; 10];
        let mut len = 0usize;
        let mut cur = *self;
        while !cur.is_zero() {
            let (q, r) = cur.div_rem_u64(BASE).unwrap();
            chunks[len] = r;
            len += 1;
            cur = q;
        }
        write!(f, "{}", chunks[len - 1])?;
        for i in (0..len - 1).rev() {
            write!(f, "{:019}", chunks[i])?;
        }
        Ok(())
    }
}

impl I512 {
    pub const ZERO: Self = Self {
        neg: false,
        mag: U512::ZERO,
    };
    pub const ONE: Self = Self {
        neg: false,
        mag: U512::ONE,
    };

    #[inline]
    pub fn from_parts(neg: bool, mag: U512) -> Self {
        if mag.is_zero() {
            Self::ZERO
        } else {
            Self { neg, mag }
        }
    }

    #[inline]
    pub const fn from_u512(mag: U512) -> Self {
        Self { neg: false, mag }
    }

    #[inline]
    pub const fn from_i64(v: i64) -> Self {
        if v < 0 {
            Self {
                neg: true,
                mag: U512::from_u64(v.unsigned_abs()),
            }
        } else {
            Self {
                neg: false,
                mag: U512::from_u64(v as u64),
            }
        }
    }

    #[inline]
    pub const fn from_u64(v: u64) -> Self {
        Self {
            neg: false,
            mag: U512::from_u64(v),
        }
    }

    #[inline]
    pub fn is_zero(self) -> bool {
        self.mag.is_zero()
    }

    #[inline]
    pub fn is_neg(self) -> bool {
        self.neg && !self.mag.is_zero()
    }

    #[inline]
    pub fn neg(self) -> Self {
        if self.mag.is_zero() {
            Self::ZERO
        } else {
            Self {
                neg: !self.neg,
                mag: self.mag,
            }
        }
    }

    #[inline]
    pub fn abs(self) -> Self {
        Self {
            neg: false,
            mag: self.mag,
        }
    }

    pub fn to_i64(self) -> Option<i64> {
        let m = self.mag.to_u64()?;
        if !self.neg {
            i64::try_from(m).ok()
        } else if m == (1u64 << 63) {
            Some(i64::MIN)
        } else {
            i64::try_from(m).ok().map(|v| -v)
        }
    }

    pub fn to_u32(self) -> Option<u32> {
        if self.neg {
            return None;
        }
        self.mag.to_u64().and_then(|v| u32::try_from(v).ok())
    }

    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        if self.neg == rhs.neg {
            Some(Self::from_parts(self.neg, self.mag.checked_add(rhs.mag)?))
        } else {
            match self.mag.cmp(&rhs.mag) {
                Ordering::Greater => {
                    Some(Self::from_parts(self.neg, self.mag.checked_sub(rhs.mag)?))
                }
                Ordering::Less => Some(Self::from_parts(rhs.neg, rhs.mag.checked_sub(self.mag)?)),
                Ordering::Equal => Some(Self::ZERO),
            }
        }
    }

    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        self.checked_add(rhs.neg())
    }

    pub fn checked_mul(self, rhs: Self) -> Option<Self> {
        let mag = self.mag.checked_mul(rhs.mag)?;
        Some(Self::from_parts(self.neg ^ rhs.neg, mag))
    }

    pub fn div_rem_trunc(self, rhs: Self) -> Option<(Self, Self)> {
        let (q, r) = self.mag.div_rem(rhs.mag)?;
        Some((
            Self::from_parts(self.neg ^ rhs.neg, q),
            Self::from_parts(self.neg, r),
        ))
    }

    /// Floor division (matches Python `//`, rounds toward `-inf`).
    pub fn div_floor(self, rhs: Self) -> Option<Self> {
        let (q, r) = self.div_rem_trunc(rhs)?;
        if !r.is_zero() && (self.neg ^ rhs.neg) {
            q.checked_sub(Self::ONE)
        } else {
            Some(q)
        }
    }

    /// Truncating remainder (`a % b`, sign follows dividend as in Rust/C/O5Script).
    pub fn rem_trunc(self, rhs: Self) -> Option<Self> {
        Some(self.div_rem_trunc(rhs)?.1)
    }

    /// Two's complement bitwise NOT: `~x = -(x + 1)`.
    pub fn bit_not(self) -> Option<Self> {
        self.checked_add(Self::ONE).map(Self::neg)
    }

    /// Convert to infinite sign-extended two's complement representation `(sign_bit, limbs)`.
    fn to_twos_comp(self) -> (bool, [u64; 9]) {
        if !self.neg {
            return (false, self.mag.0);
        }
        let mut out = [0u64; 9];
        let mut carry = 1u128;
        for (i, slot) in out.iter_mut().enumerate() {
            let v = (!self.mag.0[i]) as u128 + carry;
            *slot = v as u64;
            carry = v >> 64;
        }
        (true, out)
    }

    fn from_twos_comp(sign: bool, limbs: [u64; 9]) -> Option<Self> {
        if !sign {
            let mag = U512(limbs);
            if mag.in_range() {
                Some(Self::from_parts(false, mag))
            } else {
                None
            }
        } else {
            let mut mag = [0u64; 9];
            let mut carry = 1u128;
            for i in 0..9 {
                let v = (!limbs[i]) as u128 + carry;
                mag[i] = v as u64;
                carry = v >> 64;
            }
            let u = U512(mag);
            if u.in_range() {
                Some(Self::from_parts(true, u))
            } else {
                None
            }
        }
    }

    pub fn bit_and(self, rhs: Self) -> Option<Self> {
        let (sa, la) = self.to_twos_comp();
        let (sb, lb) = rhs.to_twos_comp();
        let mut out = [0u64; 9];
        for i in 0..9 {
            out[i] = la[i] & lb[i];
        }
        Self::from_twos_comp(sa & sb, out)
    }

    pub fn bit_or(self, rhs: Self) -> Option<Self> {
        let (sa, la) = self.to_twos_comp();
        let (sb, lb) = rhs.to_twos_comp();
        let mut out = [0u64; 9];
        for i in 0..9 {
            out[i] = la[i] | lb[i];
        }
        Self::from_twos_comp(sa | sb, out)
    }

    pub fn bit_xor(self, rhs: Self) -> Option<Self> {
        let (sa, la) = self.to_twos_comp();
        let (sb, lb) = rhs.to_twos_comp();
        let mut out = [0u64; 9];
        for i in 0..9 {
            out[i] = la[i] ^ lb[i];
        }
        Self::from_twos_comp(sa ^ sb, out)
    }

    pub fn checked_shl(self, shift: u32) -> Option<Self> {
        Some(Self::from_parts(self.neg, self.mag.checked_shl(shift)?))
    }

    /// Arithmetic right shift (`floor(self / 2^shift)`).
    pub fn shr_arith(self, shift: u32) -> Self {
        if shift == 0 || self.is_zero() {
            return self;
        }
        if !self.neg {
            Self::from_parts(false, self.mag.shr(shift))
        } else {
            // For negative x, arithmetic >> k equals -(ceil(|x| / 2^k)) = -((|x| - 1) >> k) - 1.
            let m_minus_1 = self.mag.checked_sub(U512::ONE).unwrap_or(U512::ZERO);
            let q = m_minus_1.shr(shift);
            Self::from_parts(true, q.checked_add_u64(1).unwrap_or(U512::ONE))
        }
    }

    /// Modular inverse `a^-1 mod m` using Extended Euclidean Algorithm.
    pub fn mod_inv(a: Self, m: U512) -> Option<U512> {
        if m <= U512::ONE {
            return None;
        }
        let m_i = Self::from_u512(m);
        // Normalize a into [0, m)
        let (_, mut r_new) = a.div_rem_trunc(m_i)?;
        if r_new.is_neg() {
            r_new = r_new.checked_add(m_i)?;
        }
        let mut r = m_i;
        let mut t = Self::ZERO;
        let mut t_new = Self::ONE;
        while !r_new.is_zero() {
            let (q, rem) = r.div_rem_trunc(r_new)?;
            let next_t = t.checked_sub(q.checked_mul(t_new)?)?;
            t = t_new;
            t_new = next_t;
            r = r_new;
            r_new = rem;
        }
        if r != Self::ONE {
            return None;
        }
        if t.is_neg() {
            t = t.checked_add(m_i)?;
        }
        Some(t.mag)
    }
}

impl Ord for I512 {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.neg, other.neg) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => self.mag.cmp(&other.mag),
            (true, true) => other.mag.cmp(&self.mag),
        }
    }
}

impl PartialOrd for I512 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for I512 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.neg && !self.mag.is_zero() {
            f.write_str("-")?;
        }
        fmt::Display::fmt(&self.mag, f)
    }
}

// --- Internal stack-only wide helpers ---

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn add_unbounded(a: [u64; 9], b: [u64; 9]) -> [u64; 9] {
    let mut out = [0u64; 9];
    let mut carry = 0u128;
    for i in 0..9 {
        let s = a[i] as u128 + b[i] as u128 + carry;
        out[i] = s as u64;
        carry = s >> 64;
    }
    out
}

fn shr1_unbounded(a: [u64; 9]) -> U512 {
    let mut out = [0u64; 9];
    for (i, slot) in out.iter_mut().enumerate() {
        let mut v = a[i] >> 1;
        if i + 1 < 9 {
            v |= a[i + 1] << 63;
        }
        *slot = v;
    }
    U512(out)
}

fn mul_wide(a: &[u64; 9], b: &[u64; 9]) -> [u64; 18] {
    let mut out = [0u64; 18];
    for i in 0..9 {
        let ai = a[i] as u128;
        if ai == 0 {
            continue;
        }
        let mut carry = 0u128;
        for j in 0..9 {
            let prod = ai * (b[j] as u128) + (out[i + j] as u128) + carry;
            out[i + j] = prod as u64;
            carry = prod >> 64;
        }
        let mut k = i + 9;
        while carry != 0 && k < 18 {
            let s = (out[k] as u128) + carry;
            out[k] = s as u64;
            carry = s >> 64;
            k += 1;
        }
    }
    out
}

fn wide_bit_len(a: &[u64]) -> u32 {
    for i in (0..a.len()).rev() {
        if a[i] != 0 {
            return (i as u32) * 64 + (64 - a[i].leading_zeros());
        }
    }
    0
}

fn wide_cmp(a: &[u64], b: &[u64]) -> Ordering {
    let len = a.len().max(b.len());
    for i in (0..len).rev() {
        let av = if i < a.len() { a[i] } else { 0 };
        let bv = if i < b.len() { b[i] } else { 0 };
        match av.cmp(&bv) {
            Ordering::Equal => continue,
            ord => return ord,
        }
    }
    Ordering::Equal
}

fn wide_sub_shifted(rem: &mut [u64; 18], den: &[u64; 9], shift: u32) {
    let ws = (shift / 64) as usize;
    let bs = shift % 64;
    let mut borrow = 0u128;
    for i in 0..=9 {
        let dst = i + ws;
        if dst >= 18 {
            break;
        }
        let mut d_limb = if i < 9 { den[i] << bs } else { 0 };
        if bs != 0 && i > 0 {
            d_limb |= den[i - 1] >> (64 - bs);
        }
        let r = rem[dst] as u128;
        let sub = d_limb as u128 + borrow;
        if r >= sub {
            rem[dst] = (r - sub) as u64;
            borrow = 0;
        } else {
            rem[dst] = ((1u128 << 64) + r - sub) as u64;
            borrow = 1;
        }
    }
    let mut k = ws + 10;
    while borrow != 0 && k < 18 {
        if rem[k] > 0 {
            rem[k] -= 1;
            borrow = 0;
        } else {
            rem[k] = u64::MAX;
            k += 1;
        }
    }
}

fn wide_ge_shifted(rem: &[u64; 18], den: &[u64; 9], shift: u32) -> bool {
    let ws = (shift / 64) as usize;
    let bs = shift % 64;
    for dst in (0..18).rev() {
        let d_limb = if dst < ws {
            0
        } else {
            let i = dst - ws;
            let lo = if i < 9 { den[i] << bs } else { 0 };
            let hi = if bs != 0 && i > 0 && i <= 9 {
                den[i - 1] >> (64 - bs)
            } else {
                0
            };
            lo | hi
        };
        match rem[dst].cmp(&d_limb) {
            Ordering::Greater => return true,
            Ordering::Less => return false,
            Ordering::Equal => continue,
        }
    }
    true
}

/// Exact division of an 18-limb numerator by a non-zero 9-limb denominator.
fn div_rem_wide(mut rem: [u64; 18], den: [u64; 9]) -> ([u64; 18], [u64; 9]) {
    let n_bits = wide_bit_len(&rem);
    let d_bits = wide_bit_len(&den);
    if n_bits < d_bits || wide_cmp(&rem, &den) == Ordering::Less {
        let mut r9 = [0u64; 9];
        r9.copy_from_slice(&rem[..9]);
        return ([0u64; 18], r9);
    }
    let mut q = [0u64; 18];
    let mut shift = n_bits - d_bits;
    loop {
        if wide_ge_shifted(&rem, &den, shift) {
            wide_sub_shifted(&mut rem, &den, shift);
            q[(shift / 64) as usize] |= 1u64 << (shift % 64);
        }
        if shift == 0 {
            break;
        }
        shift -= 1;
    }
    let mut r9 = [0u64; 9];
    r9.copy_from_slice(&rem[..9]);
    (q, r9)
}
