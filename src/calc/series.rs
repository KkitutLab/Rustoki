//! Wolfram-Alpha-style Fourier series (`FourierTrigSeries`, `FourierCosSeries`,
//! `FourierSinSeries`), Taylor/Maclaurin `Series` / `Normal`, and symbolic
//! `LaplaceTransform` / `InverseLaplaceTransform` with automatic comparison plots.

use std::f64::consts::PI;

use super::eval::{eval_expr, Env, EvalError, Val};
use super::int512::I512;
use super::num::Num;
use super::parser::{BinOp, Expr, UnaryOp};
use super::plot::canvas::CURVE_PALETTE;
use super::plot::plot2d::{render_2d, Curve2D, PlotSpec2D};
use super::plot::sample::{sample_1d, sample_expr_f64};
use super::symbolic::{contains_var, diff_expr, expand_expr, format_expr, simplify_expr, subst_expr};

const MAX_SERIES_ORDER: usize = 32;

// 8-point Gauss-Legendre nodes and weights on [-1, 1]
const GL8_X: [f64; 8] = [
    -0.960_289_856_497_536_3,
    -0.796_666_477_413_626_7,
    -0.525_532_409_916_329,
    -0.183_434_642_495_649_8,
    0.183_434_642_495_649_8,
    0.525_532_409_916_329,
    0.796_666_477_413_626_7,
    0.960_289_856_497_536_3,
];
const GL8_W: [f64; 8] = [
    0.101_228_536_290_376_26,
    0.222_381_034_453_374_48,
    0.313_706_645_877_887_3,
    0.362_683_783_378_362,
    0.362_683_783_378_362,
    0.313_706_645_877_887_3,
    0.222_381_034_453_374_48,
    0.101_228_536_290_376_26,
];

fn gl8_integrate<F: Fn(f64) -> f64>(f: &F, a: f64, b: f64) -> f64 {
    let mid = 0.5 * (a + b);
    let half = 0.5 * (b - a);
    let mut sum = 0.0;
    for i in 0..8 {
        let v = f(mid + half * GL8_X[i]);
        if v.is_finite() {
            sum += GL8_W[i] * v;
        }
    }
    sum * half
}

/// Discontinuity-aware adaptive composite Gauss-Legendre integration over `[a, b]`.
/// Subdivides into 64 panels (always landing on 0 and quarter-points for symmetric
/// intervals like `[-pi, pi]`), and adaptively refines any panel with sharp jumps.
fn adaptive_quad<F: Fn(f64) -> f64>(f: &F, a: f64, b: f64) -> f64 {
    const PANELS: usize = 64;
    let step = (b - a) / (PANELS as f64);
    let mut total = 0.0;
    for i in 0..PANELS {
        let lo = a + step * (i as f64);
        let hi = a + step * ((i + 1) as f64);
        total += adaptive_refine(f, lo, hi, gl8_integrate(f, lo, hi), 7);
    }
    total
}

fn adaptive_refine<F: Fn(f64) -> f64>(f: &F, a: f64, b: f64, whole: f64, depth: u8) -> f64 {
    let mid = 0.5 * (a + b);
    let left = gl8_integrate(f, a, mid);
    let right = gl8_integrate(f, mid, b);
    let sum = left + right;
    if depth == 0 || (sum - whole).abs() <= 1e-12 * (1.0 + sum.abs()) {
        sum
    } else {
        adaptive_refine(f, a, mid, left, depth - 1) + adaptive_refine(f, mid, b, right, depth - 1)
    }
}

/// Continued-fraction best rational approximation `p / q` with `1 <= q <= max_den`.
fn approx_rational(x: f64, max_den: i64, tol: f64) -> Option<(i64, i64)> {
    if !x.is_finite() {
        return None;
    }
    let sign = if x < 0.0 { -1 } else { 1 };
    let ax = x.abs();
    if ax < tol {
        return Some((0, 1));
    }
    if ax > 1e9 {
        return None;
    }
    let mut p0: i64 = 0;
    let mut q0: i64 = 1;
    let mut p1: i64 = 1;
    let mut q1: i64 = 0;
    let mut rem = ax;
    for _ in 0..24 {
        let a = rem.floor() as i64;
        let p2 = a.checked_mul(p1)?.checked_add(p0)?;
        let q2 = a.checked_mul(q1)?.checked_add(q0)?;
        if q2 > max_den {
            break;
        }
        p0 = p1;
        q0 = q1;
        p1 = p2;
        q1 = q2;
        let approx = (p1 as f64) / (q1 as f64);
        if (ax - approx).abs() <= tol * (1.0 + ax) {
            return Some((sign * p1, q1));
        }
        let frac = rem - (a as f64);
        if frac < 1e-13 {
            break;
        }
        rem = 1.0 / frac;
    }
    if q1 >= 1 && q1 <= max_den {
        let approx = (p1 as f64) / (q1 as f64);
        if (ax - approx).abs() <= tol * (1.0 + ax) {
            return Some((sign * p1, q1));
        }
    }
    None
}

#[derive(Clone, Debug)]
enum SymCoeff {
    /// `p / q`
    Rat(i64, i64),
    /// `(p / q) / pi`
    OverPi(i64, i64),
    /// `(p / q) * pi`
    TimesPi(i64, i64),
    /// `(p / q) / pi^2`
    OverPi2(i64, i64),
    /// `(p / q) * pi^2`
    TimesPi2(i64, i64),
    /// Fallback floating value
    Float(f64),
}

impl SymCoeff {
    fn recognize(val: f64) -> Self {
        const TOL: f64 = 1e-8;
        const MAX_D: i64 = 360;
        if let Some((p, q)) = approx_rational(val, MAX_D, TOL) {
            return SymCoeff::Rat(p, q);
        }
        if let Some((p, q)) = approx_rational(val * PI, MAX_D, TOL) {
            return SymCoeff::OverPi(p, q);
        }
        if let Some((p, q)) = approx_rational(val / PI, MAX_D, TOL) {
            return SymCoeff::TimesPi(p, q);
        }
        if let Some((p, q)) = approx_rational(val * PI * PI, MAX_D, TOL) {
            return SymCoeff::OverPi2(p, q);
        }
        if let Some((p, q)) = approx_rational(val / (PI * PI), MAX_D, TOL) {
            return SymCoeff::TimesPi2(p, q);
        }
        SymCoeff::Float(val)
    }

    fn is_neg(&self) -> bool {
        match *self {
            SymCoeff::Rat(p, _)
            | SymCoeff::OverPi(p, _)
            | SymCoeff::TimesPi(p, _)
            | SymCoeff::OverPi2(p, _)
            | SymCoeff::TimesPi2(p, _) => p < 0,
            SymCoeff::Float(v) => v < 0.0,
        }
    }

    fn abs(&self) -> Self {
        match *self {
            SymCoeff::Rat(p, q) => SymCoeff::Rat(p.abs(), q),
            SymCoeff::OverPi(p, q) => SymCoeff::OverPi(p.abs(), q),
            SymCoeff::TimesPi(p, q) => SymCoeff::TimesPi(p.abs(), q),
            SymCoeff::OverPi2(p, q) => SymCoeff::OverPi2(p.abs(), q),
            SymCoeff::TimesPi2(p, q) => SymCoeff::TimesPi2(p.abs(), q),
            SymCoeff::Float(v) => SymCoeff::Float(v.abs()),
        }
    }

    fn format_standalone(&self) -> String {
        match *self {
            SymCoeff::Rat(p, 1) => p.to_string(),
            SymCoeff::Rat(p, q) => format!("{p}/{q}"),
            SymCoeff::OverPi(p, 1) => format!("{p}/pi"),
            SymCoeff::OverPi(p, q) => format!("{p}/({q}pi)"),
            SymCoeff::TimesPi(1, 1) => "pi".to_string(),
            SymCoeff::TimesPi(-1, 1) => "-pi".to_string(),
            SymCoeff::TimesPi(p, 1) => format!("{p}pi"),
            SymCoeff::TimesPi(1, q) => format!("pi/{q}"),
            SymCoeff::TimesPi(-1, q) => format!("-pi/{q}"),
            SymCoeff::TimesPi(p, q) => format!("{p}pi/{q}"),
            SymCoeff::OverPi2(p, 1) => format!("{p}/pi^2"),
            SymCoeff::OverPi2(p, q) => format!("{p}/({q}pi^2)"),
            SymCoeff::TimesPi2(1, 1) => "pi^2".to_string(),
            SymCoeff::TimesPi2(-1, 1) => "-pi^2".to_string(),
            SymCoeff::TimesPi2(p, 1) => format!("{p}pi^2"),
            SymCoeff::TimesPi2(1, q) => format!("pi^2/{q}"),
            SymCoeff::TimesPi2(-1, q) => format!("-pi^2/{q}"),
            SymCoeff::TimesPi2(p, q) => format!("{p}pi^2/{q}"),
            SymCoeff::Float(v) => format_short_f64(v),
        }
    }

    /// Formats `|coeff| * basis` cleanly (Wolfram style: `4 sin(3x) / (3pi)` or `4/(3pi) * sin(3x)`).
    fn format_with_basis(&self, basis: &str) -> String {
        match *self {
            SymCoeff::Rat(1, 1) => basis.to_string(),
            SymCoeff::Rat(p, 1) => format!("{p} {basis}"),
            SymCoeff::Rat(1, q) => format!("{basis}/{q}"),
            SymCoeff::Rat(p, q) => format!("({p} {basis})/{q}"),
            SymCoeff::OverPi(1, 1) => format!("{basis}/pi"),
            SymCoeff::OverPi(p, 1) => format!("({p} {basis})/pi"),
            SymCoeff::OverPi(1, q) => format!("{basis}/({q}pi)"),
            SymCoeff::OverPi(p, q) => format!("({p} {basis})/({q}pi)"),
            SymCoeff::TimesPi(1, 1) => format!("pi {basis}"),
            SymCoeff::TimesPi(p, 1) => format!("{p}pi {basis}"),
            SymCoeff::TimesPi(1, q) => format!("(pi {basis})/{q}"),
            SymCoeff::TimesPi(p, q) => format!("({p}pi {basis})/{q}"),
            SymCoeff::OverPi2(1, 1) => format!("{basis}/pi^2"),
            SymCoeff::OverPi2(p, 1) => format!("({p} {basis})/pi^2"),
            SymCoeff::OverPi2(1, q) => format!("{basis}/({q}pi^2)"),
            SymCoeff::OverPi2(p, q) => format!("({p} {basis})/({q}pi^2)"),
            SymCoeff::TimesPi2(1, 1) => format!("pi^2 {basis}"),
            SymCoeff::TimesPi2(p, 1) => format!("{p}pi^2 {basis}"),
            SymCoeff::TimesPi2(1, q) => format!("(pi^2 {basis})/{q}"),
            SymCoeff::TimesPi2(p, q) => format!("({p}pi^2 {basis})/{q}"),
            SymCoeff::Float(v) => format!("{} {basis}", format_short_f64(v)),
        }
    }
}

fn format_short_f64(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".to_string()
    } else {
        s.to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FourierKind {
    Trig,
    Cos,
    Sin,
}

/// Evaluates `FourierTrigSeries[expr, x, n]`, `FourierCosSeries[expr, x, n]`,
/// and `FourierSinSeries[expr, x, n]` (with optional `FourierParameters -> {a, b}`).
pub fn eval_fourier_series(
    args: &[Expr],
    env: &mut Env,
    kind: FourierKind,
) -> Result<Val, EvalError> {
    if args.len() < 3 || args.len() > 4 {
        return Err(EvalError::Runtime(
            "FourierTrigSeries[식, 변수, 차수] 형식으로 입력해줘".into(),
        ));
    }
    let expr = &args[0];
    let var = match &args[1] {
        Expr::Ident(s) => s.as_str(),
        _ => return Err(EvalError::Runtime("변수는 문자 이름이어야 해".into())),
    };
    let n_i64 = eval_expr(&args[2], env)?.as_num()?.as_i64()?;
    if !(0..=MAX_SERIES_ORDER as i64).contains(&n_i64) {
        return Err(EvalError::Runtime(format!(
            "푸리에 급수 차수는 0..={MAX_SERIES_ORDER} 범위만 지원해"
        )));
    }
    let n = n_i64 as usize;

    // Optional 4th arg: `FourierParameters -> {a, b}` (default {1, 1} => period 2*pi, omega = 1)
    let mut b_param = 1.0_f64;
    if let Some(Expr::Rule(lhs, rhs)) = args.get(3) {
        if matches!(lhs.as_ref(), Expr::Ident(s) if s == "fourierparameters") {
            if let Val::List(items) = eval_expr(rhs, env)? {
                if items.len() == 2 {
                    let bv = items[1].as_num()?.to_f512()?.to_f64().abs();
                    if bv > 1e-9 && bv.is_finite() {
                        b_param = bv;
                    }
                }
            }
        }
    }

    // Half-period L = pi / b_param (default L = pi)
    let half_period = PI / b_param;
    let f = |x: f64| sample_expr_f64(expr, &[(var, x)]);

    // Validate that f is actually evaluable on the domain
    let mut valid_samples = 0;
    for i in 1..16 {
        let x = -half_period + 2.0 * half_period * (i as f64) / 16.0;
        if f(x).is_finite() {
            valid_samples += 1;
        }
    }
    if valid_samples == 0 {
        return Err(EvalError::Runtime("해당 구간에서 함수 값을 계산할 수 없어".into()));
    }

    let mut a0 = 0.0;
    let mut ak = vec![0.0; n + 1];
    let mut bk = vec![0.0; n + 1];

    match kind {
        FourierKind::Trig => {
            a0 = adaptive_quad(&f, -half_period, half_period) / (2.0 * half_period);
            for k in 1..=n {
                let w = (k as f64) * b_param;
                ak[k] = adaptive_quad(&|x| f(x) * (w * x).cos(), -half_period, half_period)
                    / half_period;
                bk[k] = adaptive_quad(&|x| f(x) * (w * x).sin(), -half_period, half_period)
                    / half_period;
            }
        }
        FourierKind::Cos => {
            a0 = adaptive_quad(&f, 0.0, half_period) / half_period;
            for (k, slot) in ak.iter_mut().enumerate().skip(1) {
                let w = (k as f64) * b_param;
                *slot = 2.0 * adaptive_quad(&|x| f(x) * (w * x).cos(), 0.0, half_period)
                    / half_period;
            }
        }
        FourierKind::Sin => {
            for (k, slot) in bk.iter_mut().enumerate().skip(1) {
                let w = (k as f64) * b_param;
                *slot = 2.0 * adaptive_quad(&|x| f(x) * (w * x).sin(), 0.0, half_period)
                    / half_period;
            }
        }
    }

    let eps = 1e-8;
    let mut terms: Vec<(bool, String)> = Vec::new();
    if a0.abs() > eps {
        let c = SymCoeff::recognize(a0);
        terms.push((c.is_neg(), c.abs().format_standalone()));
    }

    let fmt_arg = |k: usize| -> String {
        if (b_param - 1.0).abs() < 1e-12 {
            if k == 1 {
                var.to_string()
            } else {
                format!("{k}{var}")
            }
        } else {
            let wb = (k as f64) * b_param;
            let wc = SymCoeff::recognize(wb);
            wc.format_with_basis(var)
        }
    };

    for k in 1..=n {
        if ak[k].abs() > eps {
            let c = SymCoeff::recognize(ak[k]);
            let basis = format!("cos({})", fmt_arg(k));
            terms.push((c.is_neg(), c.abs().format_with_basis(&basis)));
        }
        if bk[k].abs() > eps {
            let c = SymCoeff::recognize(bk[k]);
            let basis = format!("sin({})", fmt_arg(k));
            terms.push((c.is_neg(), c.abs().format_with_basis(&basis)));
        }
    }

    let formatted = format_signed_terms(&terms);

    // Attach crisp 2D comparison PNG: original f(x) vs n-th order Fourier approximation
    if env.render_plots {
        let (x_min, x_max) = match kind {
            FourierKind::Trig => (-2.0 * half_period, 2.0 * half_period),
            FourierKind::Cos | FourierKind::Sin => (0.0, 2.0 * half_period),
        };
        let orig_pts = sample_1d(expr, var, x_min, x_max, 800);
        let approx_pts: Vec<(f64, f64)> = (0..=800)
            .map(|i| {
                let x = x_min + (x_max - x_min) * (i as f64) / 800.0;
                let mut y = a0;
                for k in 1..=n {
                    let w = (k as f64) * b_param * x;
                    if ak[k].abs() > eps {
                        y += ak[k] * w.cos();
                    }
                    if bk[k].abs() > eps {
                        y += bk[k] * w.sin();
                    }
                }
                (x, y)
            })
            .collect();
        if let Some(png) = render_2d(&PlotSpec2D {
            x_min,
            x_max,
            y_range: None,
            curves: vec![
                Curve2D {
                    label: format_expr(expr),
                    color: CURVE_PALETTE[0],
                    points: orig_pts,
                },
                Curve2D {
                    label: format!("Fourier n={n}"),
                    color: CURVE_PALETTE[1],
                    points: approx_pts,
                },
            ],
            shade: None,
            markers: Vec::new(),
        }) {
            env.image = Some((png, "fourier.png"));
        }
    }

    Ok(Val::Str(formatted))
}

/// Evaluates Taylor/Maclaurin `Series[expr, {x, x0, n}]` (and `Normal[Series[...]]` when `omit_big_o`).
pub fn eval_taylor_series(args: &[Expr], env: &mut Env, omit_big_o: bool) -> Result<Val, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::Runtime(
            "Series[식, {x, x0, n}] 형식으로 입력해줘".into(),
        ));
    }
    let expr = &args[0];
    let (var, x0_expr, n) = match &args[1] {
        Expr::List(items) if items.len() == 3 => {
            let v = match &items[0] {
                Expr::Ident(s) => s.clone(),
                _ => return Err(EvalError::Runtime("Series 변수는 문자 이름이어야 해".into())),
            };
            let n_val = eval_expr(&items[2], env)?.as_num()?.as_i64()?;
            if !(0..=16).contains(&n_val) {
                return Err(EvalError::Runtime("Series 차수는 0..=16 범위만 지원해".into()));
            }
            (v, &items[1], n_val as usize)
        }
        _ => {
            return Err(EvalError::Runtime(
                "Series[식, {x, x0, n}] 형식으로 입력해줘".into(),
            ));
        }
    };

    let x0_num = eval_expr(x0_expr, env)?.as_num()?;
    let x0_f64 = x0_num.to_f512()?.to_f64();

    // Compute exact Taylor coefficients c_k = f^(k)(x0) / k! via symbolic differentiation
    let mut coeffs: Vec<Num> = Vec::with_capacity(n + 1);
    let mut cur_expr = Some(simplify_expr(expr.clone()));
    let mut fact: i64 = 1;
    let mut symbolic_ok = true;

    for k in 0..=n {
        if k > 0 {
            fact = fact
                .checked_mul(k as i64)
                .ok_or_else(|| EvalError::Runtime("차수가 너무 커".into()))?;
            cur_expr = cur_expr.and_then(|e| diff_expr(&e, &var)).map(simplify_expr);
        }
        let Some(ref d_expr) = cur_expr else {
            symbolic_ok = false;
            break;
        };
        let mark = env.vars.len();
        env.vars.push((var.clone(), Val::num(x0_num)));
        let val_res = eval_expr(d_expr, env);
        env.pop_to(mark);
        match val_res.and_then(|v| v.as_num()) {
            Ok(v) => {
                // Promote exact integer floats (e.g. `Exp[0] == 1.0`) back to exact `Int`
                // so dividing by `k!` yields exact rational Taylor coefficients (`1/2`, `1/6`, ...).
                let exact_v = match v {
                    Num::Float(f) => f.to_exact_i512().map_or(v, Num::Int),
                    other => other,
                };
                let c = exact_v.div(Num::from_i64(fact))?;
                coeffs.push(c);
            }
            Err(_) => {
                symbolic_ok = false;
                break;
            }
        }
    }

    if !symbolic_ok {
        // Numerical fallback via Cauchy integral formula on a small circle / central differences
        coeffs.clear();
        let f = |x: f64| sample_expr_f64(expr, &[(&var, x)]);
        let h = 1e-3;
        let mut fact_f = 1.0_f64;
        for k in 0..=n {
            if k > 0 {
                fact_f *= k as f64;
            }
            let dk = if k == 0 {
                f(x0_f64)
            } else {
                // k-th central finite difference
                let mut acc = 0.0;
                for j in 0..=k {
                    let binom = binom_f64(k, j);
                    let sign = if j % 2 == 0 { 1.0 } else { -1.0 };
                    let pt = x0_f64 + ((k as f64) * 0.5 - (j as f64)) * h;
                    acc += sign * binom * f(pt);
                }
                acc / h.powi(k as i32)
            };
            let ck = dk / fact_f;
            if !ck.is_finite() {
                return Err(EvalError::Runtime("전개점에서 급수를 계산할 수 없어".into()));
            }
            if ck.abs() < 1e-9 {
                coeffs.push(Num::ZERO);
            } else if let Some((p, q)) = approx_rational(ck, 10000, 1e-6) {
                coeffs.push(Num::from_i64(p).div(Num::from_i64(q))?);
            } else {
                coeffs.push(Num::from_f512(super::float512::F512::from_f64(ck)?));
            }
        }
    }

    // Format polynomial cleanly
    let shifted = if x0_num.is_zero() {
        var.clone()
    } else if x0_num.is_neg() {
        format!("({var} + {})", x0_num.neg().format_compact())
    } else {
        format!("({var} - {})", x0_num.format_compact())
    };

    let mut terms: Vec<(bool, String)> = Vec::new();
    for (k, &c) in coeffs.iter().enumerate() {
        if c.is_zero() {
            continue;
        }
        let is_neg = c.is_neg();
        let ac = c.abs();
        let term = if k == 0 {
            ac.format_compact()
        } else {
            let pow_s = if k == 1 {
                shifted.clone()
            } else {
                format!("{shifted}^{k}")
            };
            if ac.eq_num(Num::ONE) {
                pow_s
            } else {
                match ac {
                    Num::Int(_) => format!("{}{pow_s}", ac.format_compact()),
                    Num::Rat(num, den) => {
                        if num == I512::ONE {
                            format!("{pow_s}/{den}")
                        } else {
                            format!("({num} {pow_s})/{den}")
                        }
                    }
                    Num::Float(_) => format!("{} {pow_s}", ac.format_compact()),
                }
            }
        };
        terms.push((is_neg, term));
    }

    if !omit_big_o {
        let order = n + 1;
        terms.push((false, format!("O({shifted}^{order})")));
    }

    let formatted = format_signed_terms(&terms);

    // Attach 2D comparison plot around x0
    if env.render_plots {
        let span = 3.5;
        let x_min = x0_f64 - span;
        let x_max = x0_f64 + span;
        let orig_pts = sample_1d(expr, &var, x_min, x_max, 700);
        let coeff_f64: Vec<f64> = coeffs
            .iter()
            .map(|c| c.to_f512().map_or(0.0, |f| f.to_f64()))
            .collect();
        let poly_pts: Vec<(f64, f64)> = (0..=700)
            .map(|i| {
                let x = x_min + (x_max - x_min) * (i as f64) / 700.0;
                let dx = x - x0_f64;
                let mut y = 0.0;
                let mut pw = 1.0;
                for &ck in &coeff_f64 {
                    y += ck * pw;
                    pw *= dx;
                }
                (x, y)
            })
            .collect();
        if let Some(png) = render_2d(&PlotSpec2D {
            x_min,
            x_max,
            y_range: None,
            curves: vec![
                Curve2D {
                    label: format_expr(expr),
                    color: CURVE_PALETTE[0],
                    points: orig_pts,
                },
                Curve2D {
                    label: format!("Taylor n={n}"),
                    color: CURVE_PALETTE[1],
                    points: poly_pts,
                },
            ],
            shade: None,
            markers: Vec::new(),
        }) {
            env.image = Some((png, "series.png"));
        }
    }

    Ok(Val::Str(formatted))
}

fn binom_f64(n: usize, k: usize) -> f64 {
    let k = k.min(n - k);
    let mut r = 1.0;
    for i in 1..=k {
        r = r * ((n - k + i) as f64) / (i as f64);
    }
    r
}

fn format_signed_terms(terms: &[(bool, String)]) -> String {
    if terms.is_empty() {
        return "0".to_string();
    }
    let mut out = String::new();
    for (idx, (neg, body)) in terms.iter().enumerate() {
        if idx == 0 {
            if *neg {
                out.push('-');
            }
            out.push_str(body);
        } else if *neg {
            out.push_str(" - ");
            out.push_str(body);
        } else {
            out.push_str(" + ");
            out.push_str(body);
        }
    }
    out
}

// =========================================================================
// Symbolic LaplaceTransform[expr, t, s] & InverseLaplaceTransform[expr, s, t]
// =========================================================================

pub fn eval_laplace_transform(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.len() != 3 {
        return Err(EvalError::Runtime(
            "LaplaceTransform[식, t, s] 형식으로 입력해줘".into(),
        ));
    }
    let t_var = match &args[1] {
        Expr::Ident(v) => v.as_str(),
        _ => return Err(EvalError::Runtime("시간 변수는 문자 이름이어야 해".into())),
    };
    let s_var = match &args[2] {
        Expr::Ident(v) => v.as_str(),
        _ => return Err(EvalError::Runtime("변환 변수는 문자 이름이어야 해".into())),
    };

    let expanded = simplify_expr(expand_expr(&args[0]));
    let transformed = laplace_expr(&expanded, t_var, s_var, env).ok_or_else(|| {
        EvalError::Runtime("이 식의 기호 라플라스 변환을 구할 수 없어".into())
    })?;
    let clean = simplify_expr(transformed);
    let out = format_expr(&clean);

    // Attach 2D plot of F(s) when real-valued on a sensible s-interval
    if env.render_plots {
        let pts = sample_1d(&clean, s_var, -10.0, 10.0, 700);
        if pts.iter().any(|p| p.1.is_finite() && p.1.abs() < 1e6) {
            if let Some(png) = render_2d(&PlotSpec2D {
                x_min: -10.0,
                x_max: 10.0,
                y_range: None,
                curves: vec![Curve2D {
                    label: format!("F({s_var})"),
                    color: CURVE_PALETTE[0],
                    points: pts,
                }],
                shade: None,
                markers: Vec::new(),
            }) {
                env.image = Some((png, "laplace.png"));
            }
        }
    }

    Ok(Val::Str(out))
}

fn laplace_expr(expr: &Expr, t: &str, s: &str, env: &mut Env) -> Option<Expr> {
    let s_id = Expr::Ident(s.to_string());

    // Constant w.r.t. t -> c / s
    if !contains_var(expr, t) {
        return Some(bin(BinOp::Div, expr.clone(), s_id));
    }

    match expr {
        Expr::Unary(UnaryOp::Pos, e) => laplace_expr(e, t, s, env),
        Expr::Unary(UnaryOp::Neg, e) => Some(Expr::Unary(
            UnaryOp::Neg,
            Box::new(laplace_expr(e, t, s, env)?),
        )),
        Expr::Binary(BinOp::Add, l, r) => Some(bin(
            BinOp::Add,
            laplace_expr(l, t, s, env)?,
            laplace_expr(r, t, s, env)?,
        )),
        Expr::Binary(BinOp::Sub, l, r) => Some(bin(
            BinOp::Sub,
            laplace_expr(l, t, s, env)?,
            laplace_expr(r, t, s, env)?,
        )),
        Expr::Binary(BinOp::Div, l, r) if !contains_var(r, t) => Some(bin(
            BinOp::Div,
            laplace_expr(l, t, s, env)?,
            r.as_ref().clone(),
        )),
        Expr::Ident(v) if v == t => {
            // L{t} = 1 / s^2
            Some(bin(
                BinOp::Div,
                Expr::Num(Num::ONE),
                bin(BinOp::Pow, s_id, Expr::Num(Num::from_i64(2))),
            ))
        }
        Expr::Binary(BinOp::Pow, base, exp) => {
            // t^n -> n! / s^(n+1)
            if matches!(base.as_ref(), Expr::Ident(v) if v == t) && !contains_var(exp, t) {
                let n = eval_const_i64(exp, env)?;
                if (0..=20).contains(&n) {
                    let fact = (1..=n as u64).fold(1u64, |acc, k| acc.saturating_mul(k));
                    let num_f = Num::from_u64(fact);
                    return Some(bin(
                        BinOp::Div,
                        Expr::Num(num_f),
                        bin(BinOp::Pow, s_id, Expr::Num(Num::from_i64(n + 1))),
                    ));
                }
            }
            // e^(a*t + b) -> e^b / (s - a)
            if matches!(base.as_ref(), Expr::Ident(v) if v == "e") {
                if let Some((a, b)) = extract_linear(exp, t) {
                    let denom = simplify_expr(bin(BinOp::Sub, s_id, a));
                    let num = if is_expr_zero(&b) {
                        Expr::Num(Num::ONE)
                    } else {
                        bin(BinOp::Pow, Expr::Ident("e".into()), b)
                    };
                    return Some(bin(BinOp::Div, num, denom));
                }
            }
            None
        }
        Expr::Call { name, args, .. } if args.len() == 1 => {
            let arg = &args[0];
            match name.as_str() {
                "exp" => {
                    let (a, b) = extract_linear(arg, t)?;
                    let denom = simplify_expr(bin(BinOp::Sub, s_id, a));
                    let num = if is_expr_zero(&b) {
                        Expr::Num(Num::ONE)
                    } else {
                        call1("exp", b)
                    };
                    Some(bin(BinOp::Div, num, denom))
                }
                "sin" => {
                    let (a, b) = extract_linear(arg, t)?;
                    // L{sin(at + b)} = (a cos(b) + s sin(b)) / (s^2 + a^2)
                    let a2 = simplify_expr(bin(BinOp::Pow, a.clone(), Expr::Num(Num::from_i64(2))));
                    let denom = simplify_expr(bin(
                        BinOp::Add,
                        bin(BinOp::Pow, s_id.clone(), Expr::Num(Num::from_i64(2))),
                        a2,
                    ));
                    let num = if is_expr_zero(&b) {
                        a
                    } else {
                        bin(
                            BinOp::Add,
                            bin(BinOp::Mul, a, call1("cos", b.clone())),
                            bin(BinOp::Mul, s_id, call1("sin", b)),
                        )
                    };
                    Some(bin(BinOp::Div, simplify_expr(num), denom))
                }
                "cos" => {
                    let (a, b) = extract_linear(arg, t)?;
                    // L{cos(at + b)} = (s cos(b) - a sin(b)) / (s^2 + a^2)
                    let a2 = simplify_expr(bin(BinOp::Pow, a.clone(), Expr::Num(Num::from_i64(2))));
                    let denom = simplify_expr(bin(
                        BinOp::Add,
                        bin(BinOp::Pow, s_id.clone(), Expr::Num(Num::from_i64(2))),
                        a2,
                    ));
                    let num = if is_expr_zero(&b) {
                        s_id
                    } else {
                        bin(
                            BinOp::Sub,
                            bin(BinOp::Mul, s_id, call1("cos", b.clone())),
                            bin(BinOp::Mul, a, call1("sin", b)),
                        )
                    };
                    Some(bin(BinOp::Div, simplify_expr(num), denom))
                }
                "sinh" => {
                    let (a, b) = extract_linear(arg, t)?;
                    // L{sinh(at + b)} = (a cosh(b) + s sinh(b)) / (s^2 - a^2)
                    let a2 = simplify_expr(bin(BinOp::Pow, a.clone(), Expr::Num(Num::from_i64(2))));
                    let denom = simplify_expr(bin(
                        BinOp::Sub,
                        bin(BinOp::Pow, s_id.clone(), Expr::Num(Num::from_i64(2))),
                        a2,
                    ));
                    let num = if is_expr_zero(&b) {
                        a
                    } else {
                        bin(
                            BinOp::Add,
                            bin(BinOp::Mul, a, call1("cosh", b.clone())),
                            bin(BinOp::Mul, s_id, call1("sinh", b)),
                        )
                    };
                    Some(bin(BinOp::Div, simplify_expr(num), denom))
                }
                "cosh" => {
                    let (a, b) = extract_linear(arg, t)?;
                    // L{cosh(at + b)} = (s cosh(b) + a sinh(b)) / (s^2 - a^2)
                    let a2 = simplify_expr(bin(BinOp::Pow, a.clone(), Expr::Num(Num::from_i64(2))));
                    let denom = simplify_expr(bin(
                        BinOp::Sub,
                        bin(BinOp::Pow, s_id.clone(), Expr::Num(Num::from_i64(2))),
                        a2,
                    ));
                    let num = if is_expr_zero(&b) {
                        s_id
                    } else {
                        bin(
                            BinOp::Add,
                            bin(BinOp::Mul, s_id, call1("cosh", b.clone())),
                            bin(BinOp::Mul, a, call1("sinh", b)),
                        )
                    };
                    Some(bin(BinOp::Div, simplify_expr(num), denom))
                }
                "unitstep" | "heavisidetheta" => {
                    // L{u(t - a)} = e^(-a s) / s (for a >= 0)
                    let (slope, offset) = extract_linear(arg, t)?;
                    if !is_expr_one(&slope) {
                        return None;
                    }
                    let delay = simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(offset)));
                    if is_expr_zero(&delay) {
                        Some(bin(BinOp::Div, Expr::Num(Num::ONE), s_id))
                    } else {
                        let exp_shift = bin(
                            BinOp::Pow,
                            Expr::Ident("e".into()),
                            simplify_expr(Expr::Unary(
                                UnaryOp::Neg,
                                Box::new(bin(BinOp::Mul, delay, s_id.clone())),
                            )),
                        );
                        Some(bin(BinOp::Div, exp_shift, s_id))
                    }
                }
                "diracdelta" => {
                    // L{delta(t - a)} = e^(-a s)
                    let (slope, offset) = extract_linear(arg, t)?;
                    if !is_expr_one(&slope) {
                        return None;
                    }
                    let delay = simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(offset)));
                    if is_expr_zero(&delay) {
                        Some(Expr::Num(Num::ONE))
                    } else {
                        Some(bin(
                            BinOp::Pow,
                            Expr::Ident("e".into()),
                            simplify_expr(Expr::Unary(
                                UnaryOp::Neg,
                                Box::new(bin(BinOp::Mul, delay, s_id)),
                            )),
                        ))
                    }
                }
                _ => None,
            }
        }
        Expr::Binary(BinOp::Mul, _, _) => {
            // Flatten multiplicative factors
            let mut factors = Vec::new();
            collect_mul_factors(expr, &mut factors);

            let mut const_factors = Vec::new();
            let mut exp_a = Expr::Num(Num::ZERO);
            let mut exp_b = Expr::Num(Num::ZERO);
            let mut t_power: i64 = 0;
            let mut step_delay: Option<Expr> = None;
            let mut rest = Vec::new();

            for fac in factors {
                if !contains_var(&fac, t) {
                    const_factors.push(fac);
                } else if let Some((a, b)) = match_exp_linear(&fac, t) {
                    exp_a = simplify_expr(bin(BinOp::Add, exp_a, a));
                    exp_b = simplify_expr(bin(BinOp::Add, exp_b, b));
                } else if let Some(n) = match_t_power(&fac, t, env) {
                    t_power += n;
                } else if step_delay.is_none() {
                    if let Some(d) = match_unit_step_delay(&fac, t) {
                        step_delay = Some(d);
                    } else {
                        rest.push(fac);
                    }
                } else {
                    rest.push(fac);
                }
            }

            // Time-shift property: u(t - d) * g(t) -> e^(-d s) * L{g(t + d)}
            if let Some(delay) = step_delay {
                let mut g_parts = rest;
                if !is_expr_zero(&exp_a) || !is_expr_zero(&exp_b) {
                    let arg = simplify_expr(bin(
                        BinOp::Add,
                        bin(BinOp::Mul, exp_a, Expr::Ident(t.to_string())),
                        exp_b,
                    ));
                    g_parts.push(bin(BinOp::Pow, Expr::Ident("e".into()), arg));
                }
                if t_power > 0 {
                    g_parts.push(bin(
                        BinOp::Pow,
                        Expr::Ident(t.to_string()),
                        Expr::Num(Num::from_i64(t_power)),
                    ));
                }
                let g = multiply_all(g_parts);
                let shifted_g = simplify_expr(expand_expr(&subst_expr(
                    &g,
                    t,
                    &bin(BinOp::Add, Expr::Ident(t.to_string()), delay.clone()),
                )));
                let mut res = laplace_expr(&shifted_g, t, s, env)?;
                if !is_expr_zero(&delay) {
                    let factor = bin(
                        BinOp::Pow,
                        Expr::Ident("e".into()),
                        simplify_expr(Expr::Unary(
                            UnaryOp::Neg,
                            Box::new(bin(BinOp::Mul, delay, s_id)),
                        )),
                    );
                    res = bin(BinOp::Mul, factor, res);
                }
                if !const_factors.is_empty() {
                    res = bin(BinOp::Mul, multiply_all(const_factors), res);
                }
                return Some(simplify_expr(res));
            }

            // Base transform of `rest` (or 1 if empty)
            let mut base_s = if rest.is_empty() {
                if t_power > 0 {
                    let t_expr = bin(
                        BinOp::Pow,
                        Expr::Ident(t.to_string()),
                        Expr::Num(Num::from_i64(t_power)),
                    );
                    t_power = 0;
                    laplace_expr(&t_expr, t, s, env)?
                } else {
                    bin(BinOp::Div, Expr::Num(Num::ONE), s_id.clone())
                }
            } else if rest.len() == 1 {
                laplace_expr(&rest[0], t, s, env)?
            } else {
                return None;
            };

            // Multiplication by t^n -> (-1)^n d^n/ds^n F(s)
            if t_power > 0 {
                if t_power > 8 {
                    return None;
                }
                for _ in 0..t_power {
                    base_s = simplify_expr(diff_expr(&base_s, s)?);
                }
                if t_power % 2 == 1 {
                    base_s = simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(base_s)));
                }
            }

            // Frequency shift: e^(a*t + b) * f(t) -> e^b * F(s - a)
            if !is_expr_zero(&exp_a) {
                let shifted_s = simplify_expr(bin(BinOp::Sub, s_id, exp_a));
                base_s = simplify_expr(subst_expr(&base_s, s, &shifted_s));
            }
            if !is_expr_zero(&exp_b) {
                base_s = bin(
                    BinOp::Mul,
                    bin(BinOp::Pow, Expr::Ident("e".into()), exp_b),
                    base_s,
                );
            }
            if !const_factors.is_empty() {
                base_s = bin(BinOp::Mul, multiply_all(const_factors), base_s);
            }
            Some(simplify_expr(base_s))
        }
        _ => None,
    }
}

pub fn eval_inverse_laplace(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.len() != 3 {
        return Err(EvalError::Runtime(
            "InverseLaplaceTransform[식, s, t] 형식으로 입력해줘".into(),
        ));
    }
    let s_var = match &args[1] {
        Expr::Ident(v) => v.as_str(),
        _ => return Err(EvalError::Runtime("변환 변수는 문자 이름이어야 해".into())),
    };
    let t_var = match &args[2] {
        Expr::Ident(v) => v.as_str(),
        _ => return Err(EvalError::Runtime("시간 변수는 문자 이름이어야 해".into())),
    };

    let clean_in = simplify_expr(args[0].clone());
    let inv = inv_laplace_expr(&clean_in, s_var, t_var, env).ok_or_else(|| {
        EvalError::Runtime("이 식의 역라플라스 변환을 구할 수 없어".into())
    })?;
    let clean = simplify_expr(inv);
    let out = format_expr(&clean);

    if env.render_plots {
        let pts = sample_1d(&clean, t_var, 0.0, 6.0, 700);
        if pts.iter().any(|p| p.1.is_finite() && p.1.abs() < 1e6) {
            if let Some(png) = render_2d(&PlotSpec2D {
                x_min: 0.0,
                x_max: 6.0,
                y_range: None,
                curves: vec![Curve2D {
                    label: format!("f({t_var})"),
                    color: CURVE_PALETTE[0],
                    points: pts,
                }],
                shade: None,
                markers: Vec::new(),
            }) {
                env.image = Some((png, "inv_laplace.png"));
            }
        }
    }

    Ok(Val::Str(out))
}

fn inv_laplace_expr(expr: &Expr, s: &str, t: &str, env: &mut Env) -> Option<Expr> {
    match expr {
        Expr::Unary(UnaryOp::Pos, e) => inv_laplace_expr(e, s, t, env),
        Expr::Unary(UnaryOp::Neg, e) => Some(Expr::Unary(
            UnaryOp::Neg,
            Box::new(inv_laplace_expr(e, s, t, env)?),
        )),
        Expr::Binary(BinOp::Add, l, r) => Some(bin(
            BinOp::Add,
            inv_laplace_expr(l, s, t, env)?,
            inv_laplace_expr(r, s, t, env)?,
        )),
        Expr::Binary(BinOp::Sub, l, r) => Some(bin(
            BinOp::Sub,
            inv_laplace_expr(l, s, t, env)?,
            inv_laplace_expr(r, s, t, env)?,
        )),
        Expr::Binary(BinOp::Mul, l, r) if !contains_var(l, s) => Some(bin(
            BinOp::Mul,
            l.as_ref().clone(),
            inv_laplace_expr(r, s, t, env)?,
        )),
        Expr::Binary(BinOp::Mul, l, r) if !contains_var(r, s) => Some(bin(
            BinOp::Mul,
            r.as_ref().clone(),
            inv_laplace_expr(l, s, t, env)?,
        )),
        Expr::Binary(BinOp::Div, num_e, den_e) => inv_laplace_rational(num_e, den_e, s, t, env),
        _ => None,
    }
}

fn inv_laplace_rational(
    num_e: &Expr,
    den_e: &Expr,
    s: &str,
    t: &str,
    env: &mut Env,
) -> Option<Expr> {
    let t_id = Expr::Ident(t.to_string());
    // Constant / (a*s + b)^k
    let num_poly = super::symbolic::extract_poly_coeffs(&expand_expr(num_e), s, env)?;
    let den_poly = super::symbolic::extract_poly_coeffs(&expand_expr(den_e), s, env)?;

    let den_deg = poly_degree(&den_poly);
    let num_deg = poly_degree(&num_poly);
    if den_deg == 0 || num_deg >= den_deg {
        return None;
    }

    // Normalize denominator to monic
    let lead = den_poly[den_deg];
    if lead.is_zero() {
        return None;
    }
    let n: Vec<Num> = num_poly
        .iter()
        .map(|c| c.div(lead).ok())
        .collect::<Option<Vec<_>>>()?;
    let d: Vec<Num> = den_poly
        .iter()
        .map(|c| c.div(lead).ok())
        .collect::<Option<Vec<_>>>()?;

    // Case 1: Pure power s^k -> sum c_j * t^(k-1-j) / (k-1-j)!
    if d[..den_deg].iter().all(|c| c.is_zero()) {
        let mut acc: Option<Expr> = None;
        for (j, &cj) in n.iter().enumerate() {
            if cj.is_zero() {
                continue;
            }
            let power = (den_deg - 1 - j) as u64;
            let fact = (1..=power).fold(1u64, |a, b| a.saturating_mul(b));
            let coeff = cj.div(Num::from_u64(fact)).ok()?;
            let term = if power == 0 {
                Expr::Num(coeff)
            } else {
                bin(
                    BinOp::Mul,
                    Expr::Num(coeff),
                    bin(BinOp::Pow, t_id.clone(), Expr::Num(Num::from_u64(power))),
                )
            };
            acc = Some(match acc {
                None => term,
                Some(prev) => bin(BinOp::Add, prev, term),
            });
        }
        return acc.map(simplify_expr);
    }

    // Case 2: Linear denominator s + d0 => c0 * e^(-d0 * t)
    if den_deg == 1 {
        let c0 = n[0];
        let r = d[0].neg();
        return Some(simplify_expr(exp_term(c0, r, t)));
    }

    // Case 3: Quadratic denominator s^2 + b*s + c, numerator A*s + B
    if den_deg == 2 {
        let a_num = n.get(1).copied().unwrap_or(Num::ZERO);
        let b_num = n[0];
        let b_den = d[1];
        let c_den = d[0];
        return inv_laplace_quadratic(a_num, b_num, b_den, c_den, t);
    }

    // Case 4: Distinct rational roots via Heaviside cover-up partial fractions
    let roots = super::symbolic::find_rational_roots(&d);
    if roots.len() == den_deg {
        let mut acc: Option<Expr> = None;
        for &r in &roots {
            let num_val = eval_poly_num(&n, r)?;
            let mut den_val = Num::ONE;
            for &other in &roots {
                if !other.eq_num(r) {
                    den_val = den_val.mul(r.sub(other).ok()?).ok()?;
                }
            }
            let res_c = num_val.div(den_val).ok()?;
            if !res_c.is_zero() {
                let term = exp_term(res_c, r, t);
                acc = Some(match acc {
                    None => term,
                    Some(prev) => bin(BinOp::Add, prev, term),
                });
            }
        }
        return acc.map(simplify_expr);
    }

    None
}

fn inv_laplace_quadratic(a: Num, b_num: Num, b_den: Num, c_den: Num, t: &str) -> Option<Expr> {
    let t_id = Expr::Ident(t.to_string());
    // s^2 + b_den*s + c_den = (s + p)^2 + q, where p = b_den/2, q = c_den - p^2
    let p = b_den.div(Num::from_i64(2)).ok()?;
    let q = c_den.sub(p.mul(p).ok()?).ok()?;
    // Numerator: a*(s + p) + (b_num - a*p)
    let k_cos = a;
    let k_sin_num = b_num.sub(a.mul(p).ok()?).ok()?;

    let inner = if q.is_zero() {
        // Repeated root: k_cos + k_sin_num * t
        let t1 = Expr::Num(k_cos);
        let t2 = bin(BinOp::Mul, Expr::Num(k_sin_num), t_id);
        simplify_expr(bin(BinOp::Add, t1, t2))
    } else if !q.is_neg() {
        // Trig: k_cos * cos(w*t) + (k_sin_num / w) * sin(w*t)
        let w = q.sqrt().ok()?;
        let wt = simplify_expr(bin(BinOp::Mul, Expr::Num(w), t_id));
        let t1 = bin(BinOp::Mul, Expr::Num(k_cos), call1("cos", wt.clone()));
        let t2 = bin(
            BinOp::Mul,
            Expr::Num(k_sin_num.div(w).ok()?),
            call1("sin", wt),
        );
        simplify_expr(bin(BinOp::Add, t1, t2))
    } else {
        // Hyperbolic: k_cos * cosh(w*t) + (k_sin_num / w) * sinh(w*t)
        let w = q.neg().sqrt().ok()?;
        let wt = simplify_expr(bin(BinOp::Mul, Expr::Num(w), t_id));
        let t1 = bin(BinOp::Mul, Expr::Num(k_cos), call1("cosh", wt.clone()));
        let t2 = bin(
            BinOp::Mul,
            Expr::Num(k_sin_num.div(w).ok()?),
            call1("sinh", wt),
        );
        simplify_expr(bin(BinOp::Add, t1, t2))
    };

    if p.is_zero() {
        Some(inner)
    } else {
        let shift = exp_term(Num::ONE, p.neg(), t);
        Some(simplify_expr(bin(BinOp::Mul, shift, inner)))
    }
}

fn exp_term(coeff: Num, rate: Num, t: &str) -> Expr {
    if rate.is_zero() {
        return Expr::Num(coeff);
    }
    let exp_part = bin(
        BinOp::Pow,
        Expr::Ident("e".into()),
        simplify_expr(bin(BinOp::Mul, Expr::Num(rate), Expr::Ident(t.to_string()))),
    );
    simplify_expr(bin(BinOp::Mul, Expr::Num(coeff), exp_part))
}

fn poly_degree(coeffs: &[Num]) -> usize {
    for i in (0..coeffs.len()).rev() {
        if !coeffs[i].is_zero() {
            return i;
        }
    }
    0
}

fn eval_poly_num(coeffs: &[Num], x: Num) -> Option<Num> {
    let mut acc = Num::ZERO;
    for &c in coeffs.iter().rev() {
        acc = acc.mul(x).ok()?.add(c).ok()?;
    }
    Some(acc)
}

/// Extracts `(a, b)` such that `expr == a * var + b` where `a, b` do not contain `var`.
fn extract_linear(expr: &Expr, var: &str) -> Option<(Expr, Expr)> {
    let e = simplify_expr(expand_expr(expr));
    if !contains_var(&e, var) {
        return Some((Expr::Num(Num::ZERO), e));
    }
    match e {
        Expr::Ident(v) if v == var => Some((Expr::Num(Num::ONE), Expr::Num(Num::ZERO))),
        Expr::Unary(UnaryOp::Neg, inner) => {
            let (a, b) = extract_linear(&inner, var)?;
            Some((
                simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(a))),
                simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(b))),
            ))
        }
        Expr::Binary(BinOp::Add, l, r) => {
            let (a1, b1) = extract_linear(&l, var)?;
            let (a2, b2) = extract_linear(&r, var)?;
            Some((
                simplify_expr(bin(BinOp::Add, a1, a2)),
                simplify_expr(bin(BinOp::Add, b1, b2)),
            ))
        }
        Expr::Binary(BinOp::Sub, l, r) => {
            let (a1, b1) = extract_linear(&l, var)?;
            let (a2, b2) = extract_linear(&r, var)?;
            Some((
                simplify_expr(bin(BinOp::Sub, a1, a2)),
                simplify_expr(bin(BinOp::Sub, b1, b2)),
            ))
        }
        Expr::Binary(BinOp::Mul, l, r) => {
            if !contains_var(&l, var) {
                let (a, b) = extract_linear(&r, var)?;
                Some((
                    simplify_expr(bin(BinOp::Mul, *l.clone(), a)),
                    simplify_expr(bin(BinOp::Mul, *l, b)),
                ))
            } else if !contains_var(&r, var) {
                let (a, b) = extract_linear(&l, var)?;
                Some((
                    simplify_expr(bin(BinOp::Mul, a, *r.clone())),
                    simplify_expr(bin(BinOp::Mul, b, *r)),
                ))
            } else {
                None
            }
        }
        Expr::Binary(BinOp::Div, l, r) if !contains_var(&r, var) => {
            let (a, b) = extract_linear(&l, var)?;
            Some((
                simplify_expr(bin(BinOp::Div, a, *r.clone())),
                simplify_expr(bin(BinOp::Div, b, *r)),
            ))
        }
        _ => None,
    }
}

fn match_exp_linear(expr: &Expr, var: &str) -> Option<(Expr, Expr)> {
    match expr {
        Expr::Binary(BinOp::Pow, b, e) if matches!(b.as_ref(), Expr::Ident(v) if v == "e") => {
            extract_linear(e, var)
        }
        Expr::Call { name, args, .. } if name == "exp" && args.len() == 1 => {
            extract_linear(&args[0], var)
        }
        _ => None,
    }
}

fn match_t_power(expr: &Expr, var: &str, env: &mut Env) -> Option<i64> {
    match expr {
        Expr::Ident(v) if v == var => Some(1),
        Expr::Binary(BinOp::Pow, b, e)
            if matches!(b.as_ref(), Expr::Ident(v) if v == var) && !contains_var(e, var) =>
        {
            let n = eval_const_i64(e, env)?;
            if n >= 0 {
                Some(n)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn match_unit_step_delay(expr: &Expr, var: &str) -> Option<Expr> {
    if let Expr::Call { name, args, .. } = expr {
        if matches!(name.as_str(), "unitstep" | "heavisidetheta") && args.len() == 1 {
            let (slope, offset) = extract_linear(&args[0], var)?;
            if is_expr_one(&slope) {
                return Some(simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(offset))));
            }
        }
    }
    None
}

fn collect_mul_factors(expr: &Expr, out: &mut Vec<Expr>) {
    match expr {
        Expr::Binary(BinOp::Mul, l, r) => {
            collect_mul_factors(l, out);
            collect_mul_factors(r, out);
        }
        other => out.push(other.clone()),
    }
}

fn multiply_all(mut items: Vec<Expr>) -> Expr {
    if items.is_empty() {
        return Expr::Num(Num::ONE);
    }
    let first = items.remove(0);
    items
        .into_iter()
        .fold(first, |acc, e| bin(BinOp::Mul, acc, e))
}

fn eval_const_i64(expr: &Expr, env: &mut Env) -> Option<i64> {
    eval_expr(expr, env).ok()?.as_num().ok()?.as_i64().ok()
}

fn is_expr_zero(e: &Expr) -> bool {
    matches!(e, Expr::Num(n) if n.is_zero())
}

fn is_expr_one(e: &Expr) -> bool {
    matches!(e, Expr::Num(n) if n.eq_num(Num::ONE))
}

fn bin(op: BinOp, l: Expr, r: Expr) -> Expr {
    Expr::Binary(op, Box::new(l), Box::new(r))
}

fn call1(name: &str, arg: Expr) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args: vec![arg],
        bracket: false,
    }
}
