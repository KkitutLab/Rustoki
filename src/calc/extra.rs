//! Extended Wolfram-Alpha built-ins: special functions (Erf, Erfc, Zeta, Beta, Sinc,
//! HarmonicNumber, BernoulliB, ContinuedFraction, DivisorSigma, MoebiusMu), periodic/piecewise
//! waveforms, linear algebra (LinearSolve, RowReduce, MatrixRank, Eigenvalues, MatrixPower,
//! IdentityMatrix), statistics/sequence ops, 1D optimization (NMaximize/NMinimize), and
//! improper-interval numerical integration.

use std::cmp::Ordering;
use std::f64::consts::PI;

use super::eval::{
    collect_nums, eval_expr, eval_matrix_inverse, factorize_u512, parse_matrix, require_arity,
    Env, EvalError, Val,
};
use super::float512::F512;
use super::int512::{I512, U512};
use super::num::Num;
use super::parser::Expr;
use super::plot::canvas::{format_tick, CURVE_PALETTE};
use super::plot::plot2d::{render_2d, Curve2D, PlotMarker, PlotSpec2D};
use super::plot::sample::{sample_1d, sample_expr_f64};
use super::symbolic::format_expr;

pub fn is_extra_builtin_fn(name: &str) -> bool {
    matches!(
        name,
        "erf"
            | "erfc"
            | "zeta"
            | "beta"
            | "loggamma"
            | "sinc"
            | "logisticsigmoid"
            | "sigmoid"
            | "harmonicnumber"
            | "bernoullib"
            | "divisorsigma"
            | "moebiusmu"
            | "continuedfraction"
            | "fromcontinuedfraction"
            | "unitstep"
            | "heavisidetheta"
            | "unitbox"
            | "unittriangle"
            | "squarewave"
            | "sawtoothwave"
            | "trianglewave"
            | "diracdelta"
            | "linearsolve"
            | "rowreduce"
            | "rref"
            | "matrixrank"
            | "rank"
            | "eigenvalues"
            | "matrixpower"
            | "identitymatrix"
            | "geometricmean"
            | "harmonicmean"
            | "rootmeansquare"
            | "rms"
            | "covariance"
            | "correlation"
            | "accumulate"
            | "differences"
            | "flatten"
    )
}

pub fn eval_extra_builtin(name: &str, args: &[Val], env: &mut Env) -> Result<Val, EvalError> {
    match name {
        // --- Special functions ---
        "erf" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?.to_f512()?.to_f64();
            Ok(Val::num(Num::from_f512(F512::from_f64(erf_f64(x))?)))
        }
        "erfc" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?.to_f512()?.to_f64();
            Ok(Val::num(Num::from_f512(F512::from_f64(erfc_f64(x))?)))
        }
        "zeta" => {
            require_arity(args, 1)?;
            let s = args[0].as_num()?;
            eval_zeta(s)
        }
        "beta" => {
            require_arity(args, 2)?;
            let a = args[0].as_num()?.to_f512()?;
            let b = args[1].as_num()?.to_f512()?;
            let ga = a.gamma()?;
            let gb = b.gamma()?;
            let gab = a.add(b)?.gamma()?;
            Ok(Val::num(Num::from_f512(ga.mul(gb)?.div(gab)?)))
        }
        "loggamma" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?.to_f512()?;
            if x.zero || x.neg {
                return Err(EvalError::Runtime("LogGamma 정의역 오류 (x > 0 필요)".into()));
            }
            Ok(Val::num(Num::from_f512(x.gamma()?.ln()?)))
        }
        "sinc" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?;
            if x.is_zero() {
                return Ok(Val::num(Num::ONE));
            }
            let xf = x.to_f512()?;
            Ok(Val::num(Num::from_f512(xf.sin()?.div(xf)?)))
        }
        "logisticsigmoid" | "sigmoid" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?.to_f512()?;
            let denom = F512::ONE.add(x.neg().exp()?)?;
            Ok(Val::num(Num::from_f512(F512::ONE.div(denom)?)))
        }
        "harmonicnumber" => {
            require_arity(args, 1)?;
            let n = args[0].as_num()?.as_i64()?;
            if !(0..=500).contains(&n) {
                return Err(EvalError::Runtime(
                    "HarmonicNumber 인자는 0..=500 범위만 지원해".into(),
                ));
            }
            let mut acc = Num::ZERO;
            for k in 1..=n {
                env.tick()?;
                acc = acc.add(Num::from_rat(I512::ONE, U512::from_u64(k as u64))?)?;
            }
            Ok(Val::num(acc))
        }
        "bernoullib" => {
            require_arity(args, 1)?;
            let n = args[0].as_num()?.as_i64()?;
            if !(0..=60).contains(&n) {
                return Err(EvalError::Runtime(
                    "BernoulliB 인자는 0..=60 범위만 지원해".into(),
                ));
            }
            Ok(Val::num(bernoulli_exact(n as usize)?))
        }
        "divisorsigma" => {
            require_arity(args, 2)?;
            let k = args[0].as_num()?.as_i64()?;
            let n = args[1].as_num()?.as_nonneg_u512()?;
            if n.is_zero() {
                return Err(EvalError::Runtime("DivisorSigma의 n은 양의 정수여야 해".into()));
            }
            if !(0..=12).contains(&k) {
                return Err(EvalError::Runtime("DivisorSigma의 k는 0..=12 범위만 지원해".into()));
            }
            let factors = group_factors(&factorize_u512(n, env)?);
            let mut prod = Num::ONE;
            for (p, exp) in factors {
                env.tick()?;
                if k == 0 {
                    prod = prod.mul(Num::from_i64(exp as i64 + 1))?;
                } else {
                    let pk = Num::Int(I512::from_u512(p)).pow(Num::from_i64(k))?;
                    let mut sum = Num::ONE;
                    let mut cur = Num::ONE;
                    for _ in 0..exp {
                        cur = cur.mul(pk)?;
                        sum = sum.add(cur)?;
                    }
                    prod = prod.mul(sum)?;
                }
            }
            Ok(Val::num(prod))
        }
        "moebiusmu" => {
            require_arity(args, 1)?;
            let n = args[0].as_num()?.as_nonneg_u512()?;
            if n.is_zero() {
                return Err(EvalError::Runtime("MoebiusMu의 n은 양의 정수여야 해".into()));
            }
            if n == U512::ONE {
                return Ok(Val::num(Num::ONE));
            }
            let factors = group_factors(&factorize_u512(n, env)?);
            for &(_, e) in &factors {
                if e >= 2 {
                    return Ok(Val::num(Num::ZERO));
                }
            }
            let mu = if factors.len().is_multiple_of(2) { 1 } else { -1 };
            Ok(Val::num(Num::from_i64(mu)))
        }
        "continuedfraction" => {
            if args.is_empty() || args.len() > 2 {
                return Err(EvalError::Runtime(
                    "ContinuedFraction[x] 또는 ContinuedFraction[x, n] 형식으로 입력해줘".into(),
                ));
            }
            let x = args[0].as_num()?;
            let max_terms = if args.len() == 2 {
                args[1].as_num()?.as_i64()?.clamp(1, 64) as usize
            } else {
                20
            };
            env.alloc_list_elems(max_terms)?;
            let mut terms = Vec::new();
            match x {
                Num::Int(i) => terms.push(Val::num(Num::Int(i))),
                Num::Rat(r_num, r_den) => {
                    let mut a = r_num;
                    let mut b = I512::from_u512(r_den);
                    for _ in 0..max_terms {
                        let (mut q, mut rem) =
                            a.div_rem_trunc(b).ok_or(super::num::MathError::DivByZero)?;
                        if rem.is_neg() {
                            q = q.checked_sub(I512::ONE).ok_or(super::num::MathError::Overflow)?;
                            rem = rem.checked_add(b).ok_or(super::num::MathError::Overflow)?;
                        }
                        terms.push(Val::num(Num::Int(q)));
                        if rem.is_zero() {
                            break;
                        }
                        a = b;
                        b = rem;
                    }
                }
                Num::Float(mut cur) => {
                    for _ in 0..max_terms {
                        let fl = cur.floor()?;
                        let Some(k) = fl.to_i64_checked() else {
                            break;
                        };
                        terms.push(Val::num(Num::from_i64(k)));
                        let frac = cur.sub(fl)?;
                        if frac.zero || frac.exp < -120 {
                            break;
                        }
                        cur = F512::ONE.div(frac)?;
                    }
                }
            }
            Ok(Val::List(terms))
        }
        "fromcontinuedfraction" => {
            require_arity(args, 1)?;
            let nums = collect_nums(args)?;
            if nums.is_empty() {
                return Err(EvalError::Runtime("빈 연분수 리스트야".into()));
            }
            let mut acc = *nums.last().unwrap();
            for &a in nums.iter().rev().skip(1) {
                if acc.is_zero() {
                    return Err(EvalError::Runtime("연분수 분모가 0이야".into()));
                }
                acc = a.add(Num::ONE.div(acc)?)?;
            }
            Ok(Val::num(acc))
        }

        // --- Waveforms & Piecewise ---
        "unitstep" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?;
            Ok(Val::num(if x.is_neg() { Num::ZERO } else { Num::ONE }))
        }
        "heavisidetheta" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?;
            if x.is_neg() {
                Ok(Val::num(Num::ZERO))
            } else if x.is_zero() {
                Ok(Val::num(Num::from_rat(I512::ONE, U512::TWO)?))
            } else {
                Ok(Val::num(Num::ONE))
            }
        }
        "unitbox" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?.abs();
            let half = Num::from_rat(I512::ONE, U512::TWO)?;
            Ok(Val::num(if x.cmp_num(half) != Ordering::Greater {
                Num::ONE
            } else {
                Num::ZERO
            }))
        }
        "unittriangle" => {
            require_arity(args, 1)?;
            let ax = args[0].as_num()?.abs();
            if ax.cmp_num(Num::ONE) != Ordering::Less {
                Ok(Val::num(Num::ZERO))
            } else {
                Ok(Val::num(Num::ONE.sub(ax)?))
            }
        }
        "squarewave" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?.to_f512()?.to_f64();
            Ok(Val::num(Num::from_i64(square_wave_f64(x) as i64)))
        }
        "sawtoothwave" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?.to_f512()?.to_f64();
            Ok(Val::num(Num::from_f512(F512::from_f64(sawtooth_wave_f64(x))?)))
        }
        "trianglewave" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?.to_f512()?.to_f64();
            Ok(Val::num(Num::from_f512(F512::from_f64(triangle_wave_f64(x))?)))
        }
        "diracdelta" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?;
            if x.is_zero() {
                Ok(Val::Str("Infinity".into()))
            } else {
                Ok(Val::num(Num::ZERO))
            }
        }

        // --- Linear Algebra ---
        "identitymatrix" => {
            require_arity(args, 1)?;
            let n = args[0].as_num()?.as_i64()?;
            if !(1..=16).contains(&n) {
                return Err(EvalError::Runtime("행렬 크기는 1~16 사이여야 해".into()));
            }
            let n = n as usize;
            env.alloc_list_elems(n * n)?;
            let rows = (0..n)
                .map(|i| {
                    Val::List(
                        (0..n)
                            .map(|j| Val::num(if i == j { Num::ONE } else { Num::ZERO }))
                            .collect(),
                    )
                })
                .collect();
            Ok(Val::List(rows))
        }
        "rowreduce" | "rref" => {
            require_arity(args, 1)?;
            let mut m = parse_matrix(&args[0], false)?;
            let (r, c) = (m.len(), m[0].len());
            env.alloc_list_elems(r * c)?;
            rref_in_place(&mut m)?;
            Ok(Val::List(
                m.into_iter()
                    .map(|row| Val::List(row.into_iter().map(Val::num).collect()))
                    .collect(),
            ))
        }
        "matrixrank" | "rank" => {
            require_arity(args, 1)?;
            let mut m = parse_matrix(&args[0], false)?;
            let rank = rref_in_place(&mut m)?;
            Ok(Val::num(Num::from_i64(rank as i64)))
        }
        "linearsolve" => {
            require_arity(args, 2)?;
            let a = parse_matrix(&args[0], true)?;
            let n = a.len();
            let Val::List(b_items) = &args[1] else {
                return Err(EvalError::Runtime("우변 벡터 리스트가 필요해".into()));
            };
            if b_items.len() != n {
                return Err(EvalError::Runtime("행렬과 벡터의 차원이 일치하지 않아".into()));
            }
            let mut aug: Vec<Vec<Num>> = Vec::with_capacity(n);
            for (i, row) in a.into_iter().enumerate() {
                let mut r = row;
                r.push(b_items[i].as_num()?);
                aug.push(r);
            }
            let rank = rref_in_place(&mut aug)?;
            if rank < n {
                return Err(EvalError::Runtime("유일한 해가 존재하지 않는 특이 행렬이야".into()));
            }
            env.alloc_list_elems(n)?;
            let sol = aug.into_iter().map(|row| Val::num(row[n])).collect();
            Ok(Val::List(sol))
        }
        "matrixpower" => {
            require_arity(args, 2)?;
            let mut base = parse_matrix(&args[0], true)?;
            let n = base.len();
            let k = args[1].as_num()?.as_i64()?;
            if k.abs() > 1000 {
                return Err(EvalError::Runtime("행렬 거듭제곱 지수는 -1000..=1000 범위만 지원해".into()));
            }
            env.alloc_list_elems(n * n)?;
            let mut exp = k;
            if exp < 0 {
                let inv_val = eval_matrix_inverse(&args[0], env)?;
                base = parse_matrix(&inv_val, true)?;
                exp = -exp;
            }
            let mut res: Vec<Vec<Num>> = (0..n)
                .map(|i| {
                    (0..n)
                        .map(|j| if i == j { Num::ONE } else { Num::ZERO })
                        .collect()
                })
                .collect();
            let mut e = exp as u64;
            while e > 0 {
                env.tick()?;
                if e & 1 == 1 {
                    res = mat_mul(&res, &base)?;
                }
                e >>= 1;
                if e > 0 {
                    base = mat_mul(&base, &base)?;
                }
            }
            Ok(Val::List(
                res.into_iter()
                    .map(|row| Val::List(row.into_iter().map(Val::num).collect()))
                    .collect(),
            ))
        }
        "eigenvalues" => {
            require_arity(args, 1)?;
            eval_eigenvalues(&args[0], env)
        }

        // --- Statistics & Sequence Ops ---
        "geometricmean" => {
            let nums = collect_nums(args)?;
            if nums.is_empty() {
                return Err(EvalError::Runtime("빈 리스트야".into()));
            }
            let mut prod = F512::ONE;
            for x in &nums {
                let xf = x.to_f512()?;
                if xf.neg || xf.zero {
                    return Err(EvalError::Runtime("GeometricMean은 양수 리스트만 지원해".into()));
                }
                prod = prod.mul(xf)?;
            }
            let inv_n = F512::ONE.div(F512::from_u64(nums.len() as u64))?;
            Ok(Val::num(Num::from_f512(prod.pow(inv_n)?)))
        }
        "harmonicmean" => {
            let nums = collect_nums(args)?;
            if nums.is_empty() {
                return Err(EvalError::Runtime("빈 리스트야".into()));
            }
            let mut inv_sum = Num::ZERO;
            for x in &nums {
                if x.is_zero() {
                    return Err(EvalError::Runtime("0이 포함되어 조화평균을 구할 수 없어".into()));
                }
                inv_sum = inv_sum.add(Num::ONE.div(*x)?)?;
            }
            Ok(Val::num(Num::from_i64(nums.len() as i64).div(inv_sum)?))
        }
        "rootmeansquare" | "rms" => {
            let nums = collect_nums(args)?;
            if nums.is_empty() {
                return Err(EvalError::Runtime("빈 리스트야".into()));
            }
            let mut sq_sum = Num::ZERO;
            for x in &nums {
                sq_sum = sq_sum.add(x.mul(*x)?)?;
            }
            let mean_sq = sq_sum.div(Num::from_i64(nums.len() as i64))?;
            Ok(Val::num(mean_sq.sqrt()?))
        }
        "covariance" | "correlation" => {
            require_arity(args, 2)?;
            let xs = collect_nums(&args[0..1])?;
            let ys = collect_nums(&args[1..2])?;
            if xs.len() != ys.len() || xs.len() < 2 {
                return Err(EvalError::Runtime("길이가 같은 2개 이상의 벡터가 필요해".into()));
            }
            let n = Num::from_i64(xs.len() as i64);
            let mx = xs
                .iter()
                .try_fold(Num::ZERO, |a, &b| a.add(b))?
                .div(n)?;
            let my = ys
                .iter()
                .try_fold(Num::ZERO, |a, &b| a.add(b))?
                .div(n)?;
            let mut sxy = Num::ZERO;
            let mut sxx = Num::ZERO;
            let mut syy = Num::ZERO;
            for (&x, &y) in xs.iter().zip(&ys) {
                let dx = x.sub(mx)?;
                let dy = y.sub(my)?;
                sxy = sxy.add(dx.mul(dy)?)?;
                sxx = sxx.add(dx.mul(dx)?)?;
                syy = syy.add(dy.mul(dy)?)?;
            }
            if name == "covariance" {
                let denom = Num::from_i64((xs.len() - 1) as i64);
                Ok(Val::num(sxy.div(denom)?))
            } else {
                let denom = sxx.mul(syy)?.sqrt()?;
                if denom.is_zero() {
                    return Err(EvalError::Runtime("분산이 0이라 상관계수를 구할 수 없어".into()));
                }
                Ok(Val::num(sxy.div(denom)?))
            }
        }
        "accumulate" => {
            let nums = collect_nums(args)?;
            env.alloc_list_elems(nums.len())?;
            let mut acc = Num::ZERO;
            let mut out = Vec::with_capacity(nums.len());
            for x in nums {
                acc = acc.add(x)?;
                out.push(Val::num(acc));
            }
            Ok(Val::List(out))
        }
        "differences" => {
            let nums = collect_nums(args)?;
            if nums.len() <= 1 {
                return Ok(Val::List(Vec::new()));
            }
            env.alloc_list_elems(nums.len() - 1)?;
            let mut out = Vec::with_capacity(nums.len() - 1);
            for w in nums.windows(2) {
                out.push(Val::num(w[1].sub(w[0])?));
            }
            Ok(Val::List(out))
        }
        "flatten" => {
            require_arity(args, 1)?;
            let mut out = Vec::new();
            flatten_val(&args[0], &mut out, env)?;
            Ok(Val::List(out))
        }
        _ => Err(EvalError::NotCalculable),
    }
}

fn flatten_val(v: &Val, out: &mut Vec<Val>, env: &mut Env) -> Result<(), EvalError> {
    match v {
        Val::List(items) => {
            for item in items {
                flatten_val(item, out, env)?;
            }
        }
        other => {
            env.alloc_list_elems(1)?;
            out.push(other.clone());
        }
    }
    Ok(())
}

fn group_factors(sorted: &[U512]) -> Vec<(U512, u32)> {
    let mut out: Vec<(U512, u32)> = Vec::new();
    for &p in sorted {
        if let Some(last) = out.last_mut() {
            if last.0 == p {
                last.1 += 1;
                continue;
            }
        }
        out.push((p, 1));
    }
    out
}

// =========================================================================
// Special Function Math Helpers (shared with `plot::sample`)
// =========================================================================

/// High-precision `erf(x)` (error function) accurate to ~1e-15 across all real `x`.
pub fn erf_f64(x: f64) -> f64 {
    if !x.is_finite() {
        return if x.is_sign_positive() { 1.0 } else { -1.0 };
    }
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let ax = x.abs();
    if ax < 1e-15 {
        return 0.0;
    }
    if ax >= 6.0 {
        return sign;
    }
    if ax < 3.5 {
        // Convergent power series: erf(x) = (2/sqrt(pi)) * sum_{n>=0} (-1)^n x^(2n+1) / (n! (2n+1))
        let x2 = ax * ax;
        let mut term = ax;
        let mut sum = ax;
        for n in 1..100 {
            term *= -x2 / (n as f64);
            let add = term / ((2 * n + 1) as f64);
            sum += add;
            if add.abs() < 1e-16 * sum.abs() {
                break;
            }
        }
        sign * (2.0 / PI.sqrt()) * sum
    } else {
        sign * (1.0 - erfc_cf(ax))
    }
}

pub fn erfc_f64(x: f64) -> f64 {
    if x < 0.0 {
        2.0 - erfc_f64(-x)
    } else if x < 3.5 {
        1.0 - erf_f64(x)
    } else {
        erfc_cf(x)
    }
}

/// Continued fraction for `erfc(x)` (`x >= 3.5`).
fn erfc_cf(x: f64) -> f64 {
    let mut b = x * x + 0.5;
    let mut c = 1e30;
    let mut d = 1.0 / b;
    let mut h = d;
    for i in 1..60 {
        let an = -(i as f64) * ((i as f64) - 0.5);
        b += 2.0;
        d = an * d + b;
        if d.abs() < 1e-30 {
            d = 1e-30;
        }
        c = b + an / c;
        if c.abs() < 1e-30 {
            c = 1e-30;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-15 {
            break;
        }
    }
    (x / PI.sqrt()) * (-x * x).exp() * h
}

pub fn square_wave_f64(x: f64) -> f64 {
    let f = x - x.floor();
    if f < 0.5 {
        1.0
    } else {
        -1.0
    }
}

pub fn sawtooth_wave_f64(x: f64) -> f64 {
    x - x.floor()
}

pub fn triangle_wave_f64(x: f64) -> f64 {
    let f = x - x.floor();
    if f < 0.25 {
        4.0 * f
    } else if f < 0.75 {
        2.0 - 4.0 * f
    } else {
        4.0 * f - 4.0
    }
}

/// Riemann zeta function `Zeta[s]` (exact rationals at non-positive integers,
/// Euler-Maclaurin for `s > 1`, reflection formula for `s < 0`).
pub fn zeta_f64(s: f64) -> f64 {
    if (s - 1.0).abs() < 1e-14 {
        return f64::NAN;
    }
    if s > 1.0 {
        // Euler-Maclaurin with N = 16
        let n = 16usize;
        let mut sum = 0.0;
        for k in 1..n {
            sum += (k as f64).powf(-s);
        }
        let nf = n as f64;
        let ns = nf.powf(-s);
        sum += nf.powf(1.0 - s) / (s - 1.0) + 0.5 * ns;
        let b_even: [f64; 6] = [
            1.0 / 6.0,
            -1.0 / 30.0,
            1.0 / 42.0,
            -1.0 / 30.0,
            5.0 / 66.0,
            -691.0 / 2730.0,
        ];
        let mut term = s / nf;
        let mut fact = 2.0;
        for (j, &b2k) in b_even.iter().enumerate() {
            let k = j + 1;
            if k > 1 {
                term *= (s + (2 * k - 3) as f64) * (s + (2 * k - 2) as f64) / (nf * nf);
                fact *= ((2 * k - 1) * (2 * k)) as f64;
            }
            sum += (b2k / fact) * term * ns;
        }
        sum
    } else if s >= 0.0 {
        // Alternating Dirichlet eta series with Euler acceleration for 0 <= s < 1
        let mut eta = 0.0;
        let mut sign = 1.0;
        let mut coeff = 1.0;
        // Borwein-style 32-term Euler transform
        const M: usize = 32;
        let mut d = vec![0.0; M + 1];
        for (i, slot) in d.iter_mut().enumerate() {
            *slot = ((i + 1) as f64).powf(-s) * if i % 2 == 0 { 1.0 } else { -1.0 };
        }
        for k in 0..M {
            eta += coeff * d[0];
            for i in 0..(M - k) {
                d[i] += d[i + 1];
            }
            coeff *= 0.5;
            sign = -sign;
        }
        let _ = sign;
        eta / (1.0 - 2.0_f64.powf(1.0 - s))
    } else {
        // Functional equation: zeta(s) = 2^s * pi^(s-1) * sin(pi*s/2) * Gamma(1-s) * zeta(1-s)
        let sin_part = (0.5 * PI * s).sin();
        if sin_part.abs() < 1e-14 {
            return 0.0;
        }
        let g = super::float512::F512::from_f64(1.0 - s)
            .and_then(|f| f.gamma())
            .map_or(f64::NAN, |f| f.to_f64());
        2.0_f64.powf(s) * PI.powf(s - 1.0) * sin_part * g * zeta_f64(1.0 - s)
    }
}

fn eval_zeta(s: Num) -> Result<Val, EvalError> {
    if s.eq_num(Num::ONE) {
        return Err(EvalError::Runtime("Zeta[1]은 발산해 (극점)".into()));
    }
    // Exact rational values at non-positive integers: Zeta[0] = -1/2, Zeta[-n] = -B_{n+1}/(n+1)
    if let Num::Int(i) = s {
        if let Some(k) = i.to_i64() {
            if k == 0 {
                return Ok(Val::num(Num::from_rat(I512::from_i64(-1), U512::TWO)?));
            }
            if (-59..0).contains(&k) {
                let m = (-k) as usize;
                let bm1 = bernoulli_exact(m + 1)?;
                let val = bm1.neg().div(Num::from_i64((m + 1) as i64))?;
                return Ok(Val::num(val));
            }
        }
    }
    let sf = s.to_f512()?.to_f64();
    let z = zeta_f64(sf);
    if !z.is_finite() {
        return Err(EvalError::Runtime("Zeta 값을 계산할 수 없어".into()));
    }
    Ok(Val::num(Num::from_f512(F512::from_f64(z)?)))
}

/// Exact rational Bernoulli number `B_n` (`B_1 = -1/2`, matching Wolfram `BernoulliB[n]`).
fn bernoulli_exact(n: usize) -> Result<Num, EvalError> {
    if n == 0 {
        return Ok(Num::ONE);
    }
    if n == 1 {
        return Ok(Num::from_rat(I512::from_i64(-1), U512::TWO)?);
    }
    if n % 2 == 1 {
        return Ok(Num::ZERO);
    }
    // Akiyama-Tanigawa algorithm (gives B_1 = +1/2, identical for all even n >= 2)
    let mut a = vec![Num::ZERO; n + 1];
    for m in 0..=n {
        a[m] = Num::from_rat(I512::ONE, U512::from_u64((m + 1) as u64))?;
        for j in (1..=m).rev() {
            let diff = a[j - 1].sub(a[j])?;
            a[j - 1] = Num::from_i64(j as i64).mul(diff)?;
        }
    }
    Ok(a[0])
}

// =========================================================================
// Exact Linear Algebra & Eigenvalues
// =========================================================================

fn rref_in_place(m: &mut [Vec<Num>]) -> Result<usize, EvalError> {
    let rows = m.len();
    let cols = m[0].len();
    let mut lead = 0usize;
    let mut rank = 0usize;
    for r in 0..rows {
        if lead >= cols {
            break;
        }
        let mut i = r;
        while m[i][lead].is_zero() {
            i += 1;
            if i == rows {
                i = r;
                lead += 1;
                if lead == cols {
                    return Ok(rank);
                }
            }
        }
        m.swap(i, r);
        let p = m[r][lead];
        for cell in m[r].iter_mut() {
            *cell = cell.div(p)?;
        }
        let pivot_row = m[r].clone();
        for (k, row) in m.iter_mut().enumerate() {
            if k == r || row[lead].is_zero() {
                continue;
            }
            let factor = row[lead];
            for (dst, &pv) in row.iter_mut().zip(&pivot_row) {
                *dst = dst.sub(factor.mul(pv)?)?;
            }
        }
        lead += 1;
        rank += 1;
    }
    Ok(rank)
}

fn mat_mul(a: &[Vec<Num>], b: &[Vec<Num>]) -> Result<Vec<Vec<Num>>, EvalError> {
    let n = a.len();
    let mut out = vec![vec![Num::ZERO; n]; n];
    for i in 0..n {
        for k in 0..n {
            let aik = a[i][k];
            if aik.is_zero() {
                continue;
            }
            for j in 0..n {
                out[i][j] = out[i][j].add(aik.mul(b[k][j])?)?;
            }
        }
    }
    Ok(out)
}

fn eval_eigenvalues(v: &Val, env: &mut Env) -> Result<Val, EvalError> {
    let m = parse_matrix(v, true)?;
    let n = m.len();
    env.alloc_list_elems(n)?;

    if n == 1 {
        return Ok(Val::List(vec![Val::num(m[0][0])]));
    }

    // Exact closed-form for 2x2 matrices (including complex conjugate pair formatting!)
    if n == 2 {
        let tr = m[0][0].add(m[1][1])?;
        let det = m[0][0].mul(m[1][1])?.sub(m[0][1].mul(m[1][0])?)?;
        let disc = tr.mul(tr)?.sub(Num::from_i64(4).mul(det)?)?;
        let two = Num::from_i64(2);
        return match disc.cmp_num(Num::ZERO) {
            Ordering::Greater => {
                let sd = disc.sqrt()?;
                let l1 = tr.add(sd)?.div(two)?;
                let l2 = tr.sub(sd)?.div(two)?;
                Ok(Val::List(vec![Val::num(l1), Val::num(l2)]))
            }
            Ordering::Equal => {
                let l = tr.div(two)?;
                Ok(Val::List(vec![Val::num(l), Val::num(l)]))
            }
            Ordering::Less => {
                let re = tr.div(two)?;
                let im = disc.neg().sqrt()?.div(two)?.abs();
                let im_s = if im.eq_num(Num::ONE) {
                    "i".to_string()
                } else {
                    format!("{}i", im.format_compact())
                };
                if re.is_zero() {
                    Ok(Val::Str(format!("{{{im_s}, -{im_s}}}")))
                } else {
                    let rs = re.format_compact();
                    Ok(Val::Str(format!("{{{rs} + {im_s}, {rs} - {im_s}}}")))
                }
            }
        };
    }

    // General n x n real matrix: shifted QR iteration (up to 16x16)
    let mut a: Vec<Vec<f64>> = m
        .iter()
        .map(|row| {
            row.iter()
                .map(|c| c.to_f512().map_or(0.0, |f| f.to_f64()))
                .collect()
        })
        .collect();

    for _iter in 0..250 {
        env.tick()?;
        // Simple Wilkinson-style shift using bottom-right entry
        let shift = a[n - 1][n - 1];
        for (i, row) in a.iter_mut().enumerate() {
            row[i] -= shift;
        }
        let (q, r) = qr_decompose(&a);
        a = mat_mul_f64(&r, &q);
        for (i, row) in a.iter_mut().enumerate() {
            row[i] += shift;
        }
        // Check subdiagonal convergence
        let mut max_sub = 0.0_f64;
        for (i, row) in a.iter().enumerate().skip(1) {
            for (j, &val) in row.iter().take(i).enumerate() {
                if i == j + 1 {
                    continue; // allow 2x2 real Schur blocks for complex pairs
                }
                max_sub = max_sub.max(val.abs());
            }
        }
        if max_sub < 1e-11 {
            // Check 2x2 blocks
            let mut sub1 = 0.0_f64;
            for (i, row) in a.iter().enumerate().skip(1) {
                sub1 = sub1.max(row[i - 1].abs());
            }
            if sub1 < 1e-11 {
                break;
            }
        }
    }

    // Extract eigenvalues from diagonal and 2x2 real Schur blocks
    let mut parts: Vec<String> = Vec::new();
    let mut all_real = true;
    let mut real_vals: Vec<Num> = Vec::new();
    let mut i = 0;
    while i < n {
        if i + 1 < n && a[i + 1][i].abs() > 1e-7 {
            let t = a[i][i] + a[i + 1][i + 1];
            let d = a[i][i] * a[i + 1][i + 1] - a[i][i + 1] * a[i + 1][i];
            let disc = t * t - 4.0 * d;
            if disc < 0.0 {
                all_real = false;
                let re = 0.5 * t;
                let im = 0.5 * (-disc).sqrt();
                parts.push(format_complex_f64(re, im));
                parts.push(format_complex_f64(re, -im));
            } else {
                let sd = disc.sqrt();
                let l1 = 0.5 * (t + sd);
                let l2 = 0.5 * (t - sd);
                real_vals.push(clean_f64_num(l1)?);
                real_vals.push(clean_f64_num(l2)?);
                parts.push(format_clean_f64(l1));
                parts.push(format_clean_f64(l2));
            }
            i += 2;
        } else {
            let l = a[i][i];
            real_vals.push(clean_f64_num(l)?);
            parts.push(format_clean_f64(l));
            i += 1;
        }
    }

    if all_real {
        Ok(Val::List(real_vals.into_iter().map(Val::num).collect()))
    } else {
        Ok(Val::Str(format!("{{{}}}", parts.join(", "))))
    }
}

fn qr_decompose(a: &[Vec<f64>]) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let n = a.len();
    let mut q = vec![vec![0.0; n]; n];
    let mut r = vec![vec![0.0; n]; n];
    let mut v: Vec<Vec<f64>> = (0..n)
        .map(|j| (0..n).map(|i| a[i][j]).collect())
        .collect();

    for j in 0..n {
        let mut norm = 0.0;
        for &val in &v[j] {
            norm += val * val;
        }
        norm = norm.sqrt();
        r[j][j] = norm;
        if norm > 1e-15 {
            for i in 0..n {
                q[i][j] = v[j][i] / norm;
            }
        }
        for k in (j + 1)..n {
            let mut dot = 0.0;
            for i in 0..n {
                dot += q[i][j] * v[k][i];
            }
            r[j][k] = dot;
            for i in 0..n {
                v[k][i] -= dot * q[i][j];
            }
        }
    }
    (q, r)
}

fn mat_mul_f64(a: &[Vec<f64>], b: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let n = a.len();
    let mut out = vec![vec![0.0; n]; n];
    for i in 0..n {
        for k in 0..n {
            let aik = a[i][k];
            for j in 0..n {
                out[i][j] += aik * b[k][j];
            }
        }
    }
    out
}

fn clean_f64_num(x: f64) -> Result<Num, EvalError> {
    let rounded = x.round();
    if (x - rounded).abs() < 1e-9 && rounded.abs() < 1e12 {
        Ok(Num::from_i64(rounded as i64))
    } else {
        Ok(Num::from_f512(F512::from_f64(x)?))
    }
}

fn format_clean_f64(x: f64) -> String {
    let rounded = x.round();
    if (x - rounded).abs() < 1e-9 && rounded.abs() < 1e12 {
        (rounded as i64).to_string()
    } else {
        let s = format!("{x:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn format_complex_f64(re: f64, im: f64) -> String {
    let rs = format_clean_f64(re);
    let is_neg = im < 0.0;
    let ims = format_clean_f64(im.abs());
    let imag = if ims == "1" {
        "i".to_string()
    } else {
        format!("{ims}i")
    };
    if rs == "0" {
        if is_neg {
            format!("-{imag}")
        } else {
            imag
        }
    } else if is_neg {
        format!("{rs} - {imag}")
    } else {
        format!("{rs} + {imag}")
    }
}

// =========================================================================
// 1D Optimization (`NMaximize` / `NMinimize` / `FindMaximum` / `FindMinimum`)
// =========================================================================

pub fn eval_optimize_1d(args: &[Expr], env: &mut Env, maximize: bool) -> Result<Val, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::Runtime(
            "NMaximize[식, {x, a, b}] 또는 NMinimize[식, {x, a, b}] 형식으로 입력해줘".into(),
        ));
    }
    let expr = &args[0];
    let (var, x_min, x_max) = match &args[1] {
        Expr::Ident(v) => (v.as_str(), -10.0, 10.0),
        Expr::List(items) if items.len() == 3 => {
            let Expr::Ident(v) = &items[0] else {
                return Err(EvalError::Runtime("최적화 변수가 올바르지 않아".into()));
            };
            let lo = eval_expr(&items[1], env)?.as_num()?.to_f512()?.to_f64();
            let hi = eval_expr(&items[2], env)?.as_num()?.to_f512()?.to_f64();
            if !(lo < hi && lo.is_finite() && hi.is_finite()) {
                return Err(EvalError::Runtime("구간 [a, b]가 올바르지 않아 (a < b 필요)".into()));
            }
            (v.as_str(), lo, hi)
        }
        _ => {
            return Err(EvalError::Runtime(
                "NMaximize[식, {x, a, b}] 형식으로 입력해줘".into(),
            ));
        }
    };

    let f = |x: f64| sample_expr_f64(expr, &[(var, x)]);
    let score = |y: f64| if maximize { y } else { -y };

    // Coarse grid scan (1000 points) to locate global basin
    const N: usize = 1000;
    let step = (x_max - x_min) / (N as f64);
    let mut best_i = None;
    let mut best_s = f64::NEG_INFINITY;
    for i in 0..=N {
        let x = x_min + step * (i as f64);
        let y = f(x);
        if y.is_finite() {
            let s = score(y);
            if s > best_s {
                best_s = s;
                best_i = Some(i);
            }
        }
    }
    let Some(idx) = best_i else {
        return Err(EvalError::Runtime("해당 구간에서 함수 값을 찾을 수 없어".into()));
    };

    // Golden-section search refinement around best grid bracket
    let mut a = (x_min + step * (idx.saturating_sub(1) as f64)).max(x_min);
    let mut b = (x_min + step * ((idx + 1).min(N) as f64)).min(x_max);
    let inv_phi = (5.0_f64.sqrt() - 1.0) * 0.5;
    let mut c = b - (b - a) * inv_phi;
    let mut d = a + (b - a) * inv_phi;
    for _ in 0..70 {
        let fc = f(c);
        let fd = f(d);
        if !fc.is_finite() || !fd.is_finite() {
            break;
        }
        if score(fc) > score(fd) {
            b = d;
            d = c;
            c = b - (b - a) * inv_phi;
        } else {
            a = c;
            c = d;
            d = a + (b - a) * inv_phi;
        }
    }
    let best_x = 0.5 * (a + b);
    let best_y = f(best_x);

    // Check endpoints too
    let (opt_x, opt_y) = [(x_min, f(x_min)), (best_x, best_y), (x_max, f(x_max))]
        .into_iter()
        .filter(|p| p.1.is_finite())
        .max_by(|p, q| score(p.1).total_cmp(&score(q.1)))
        .unwrap_or((best_x, best_y));

    if env.render_plots {
        let pts = sample_1d(expr, var, x_min, x_max, 750);
        let tag = if maximize { "max" } else { "min" };
        if let Some(png) = render_2d(&PlotSpec2D {
            x_min,
            x_max,
            y_range: None,
            curves: vec![Curve2D {
                label: format_expr(expr),
                color: CURVE_PALETTE[0],
                points: pts,
            }],
            shade: None,
            markers: vec![PlotMarker {
                x: opt_x,
                y: opt_y,
                label: format!("{tag} ({}, {})", format_tick(opt_x, false), format_tick(opt_y, false)),
            }],
        }) {
            env.image = Some((png, "optimize.png"));
        }
    }

    let x_str = format_clean_f64(opt_x);
    let y_str = format_clean_f64(opt_y);
    Ok(Val::Str(format!("{{{y_str}, {{{var} -> {x_str}}}}}")))
}

// =========================================================================
// Improper-Bound Numerical Integration (`-Infinity` / `Infinity`)
// =========================================================================

pub fn detect_infinity_bound(expr: &Expr) -> Option<i8> {
    match expr {
        Expr::Ident(s) if matches!(s.as_str(), "infinity" | "inf") => Some(1),
        Expr::Unary(super::parser::UnaryOp::Neg, inner)
            if matches!(inner.as_ref(), Expr::Ident(s) if matches!(s.as_str(), "infinity" | "inf")) =>
        {
            Some(-1)
        }
        _ => None,
    }
}

/// High-accuracy numerical integration for improper intervals (`[a, ∞)`, `(-∞, b]`, `(-∞, ∞)`)
/// using rational/tanh-sinh-style coordinate transformation + composite Gauss-Legendre.
pub fn integrate_improper_f64(
    expr: &Expr,
    var: &str,
    a: Option<f64>,
    b: Option<f64>,
) -> Result<Num, EvalError> {
    let f = |x: f64| sample_expr_f64(expr, &[(var, x)]);
    let val = match (a, b) {
        (Some(lo), None) => {
            // x = lo + t / (1 - t), dx = dt / (1 - t)^2, t in (0, 1)
            quad_gl8_unit(&|t| {
                let om = 1.0 - t;
                if om < 1e-12 {
                    return 0.0;
                }
                let x = lo + t / om;
                let y = f(x);
                if y.is_finite() {
                    y / (om * om)
                } else {
                    0.0
                }
            })
        }
        (None, Some(hi)) => {
            // x = hi - t / (1 - t), dx = dt / (1 - t)^2, t in (0, 1)
            quad_gl8_unit(&|t| {
                let om = 1.0 - t;
                if om < 1e-12 {
                    return 0.0;
                }
                let x = hi - t / om;
                let y = f(x);
                if y.is_finite() {
                    y / (om * om)
                } else {
                    0.0
                }
            })
        }
        (None, None) => {
            // Split (-inf, 0] + [0, inf)
            let neg = quad_gl8_unit(&|t| {
                let om = 1.0 - t;
                if om < 1e-12 {
                    return 0.0;
                }
                let x = -t / om;
                let y = f(x);
                if y.is_finite() {
                    y / (om * om)
                } else {
                    0.0
                }
            });
            let pos = quad_gl8_unit(&|t| {
                let om = 1.0 - t;
                if om < 1e-12 {
                    return 0.0;
                }
                let x = t / om;
                let y = f(x);
                if y.is_finite() {
                    y / (om * om)
                } else {
                    0.0
                }
            });
            neg + pos
        }
        (Some(_), Some(_)) => unreachable!(),
    };
    if !val.is_finite() || val.abs() > 1e100 {
        return Err(EvalError::Runtime("이상적분이 수렴하지 않아".into()));
    }
    Ok(Num::from_f512(F512::from_f64(val)?))
}

fn quad_gl8_unit<F: Fn(f64) -> f64>(f: &F) -> f64 {
    const GL_X: [f64; 8] = [
        -0.960_289_856_497_536_3,
        -0.796_666_477_413_626_7,
        -0.525_532_409_916_329,
        -0.183_434_642_495_649_8,
        0.183_434_642_495_649_8,
        0.525_532_409_916_329,
        0.796_666_477_413_626_7,
        0.960_289_856_497_536_3,
    ];
    const GL_W: [f64; 8] = [
        0.101_228_536_290_376_26,
        0.222_381_034_453_374_48,
        0.313_706_645_877_887_3,
        0.362_683_783_378_362,
        0.362_683_783_378_362,
        0.313_706_645_877_887_3,
        0.222_381_034_453_374_48,
        0.101_228_536_290_376_26,
    ];
    const PANELS: usize = 128;
    let step = 1.0 / (PANELS as f64);
    let mut total = 0.0;
    for i in 0..PANELS {
        let a = step * (i as f64);
        let b = step * ((i + 1) as f64);
        let mid = 0.5 * (a + b);
        let half = 0.5 * (b - a);
        let mut s = 0.0;
        for j in 0..8 {
            s += GL_W[j] * f(mid + half * GL_X[j]);
        }
        total += s * half;
    }
    total
}
