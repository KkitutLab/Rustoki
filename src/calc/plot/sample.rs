//! Fast f64 AST sampler & Wolfram-Alpha-style plot builders (2D, 3D, Polar, Parametric,
//! shaded Integrate, root-marked Solve, f vs f' Derivative, and Analyze).

use crate::calc::parser::{BinOp, Expr, UnaryOp};
use crate::calc::symbolic::{diff_expr, format_expr, simplify_expr};

use super::canvas::{format_tick, CURVE_PALETTE};
use super::plot2d::{
    render_2d, render_parametric, render_polar, Curve2D, ParametricPlotSpec, PlotMarker,
    PlotSpec2D, PolarPlotSpec, ShadeRegion,
};
use super::plot3d::{render_3d, PlotSpec3D};

/// Ultra-fast stack-only `f64` AST evaluator for high-density 2D/3D curve & surface sampling.
pub fn sample_expr_f64(expr: &Expr, vars: &[(&str, f64)]) -> f64 {
    match expr {
        Expr::Num(n) => n.to_f512().map_or(f64::NAN, |f| f.to_f64()),
        Expr::Ident(s) => {
            for &(name, val) in vars {
                if name == s {
                    return val;
                }
            }
            const_f64(s).unwrap_or(f64::NAN)
        }
        Expr::Unary(op, inner) => {
            let v = sample_expr_f64(inner, vars);
            match op {
                UnaryOp::Neg => -v,
                UnaryOp::Pos => v,
                UnaryOp::LNot => if v == 0.0 { 1.0 } else { 0.0 },
                UnaryOp::BitNot => !(v as i64) as f64,
                UnaryOp::Sqrt => v.sqrt(),
            }
        }
        Expr::Binary(op, l, r) => {
            let a = sample_expr_f64(l, vars);
            let b = sample_expr_f64(r, vars);
            match op {
                BinOp::Add => a + b,
                BinOp::Sub => a - b,
                BinOp::Mul => a * b,
                BinOp::Div => a / b,
                BinOp::IDiv => (a / b).floor(),
                BinOp::Rem => a % b,
                BinOp::Pow => a.powf(b),
                BinOp::Eq => if (a - b).abs() < 1e-12 { 1.0 } else { 0.0 },
                BinOp::Ne => if (a - b).abs() >= 1e-12 { 1.0 } else { 0.0 },
                BinOp::Lt => if a < b { 1.0 } else { 0.0 },
                BinOp::Le => if a <= b { 1.0 } else { 0.0 },
                BinOp::Gt => if a > b { 1.0 } else { 0.0 },
                BinOp::Ge => if a >= b { 1.0 } else { 0.0 },
                BinOp::LAnd => if a != 0.0 && b != 0.0 { 1.0 } else { 0.0 },
                BinOp::LOr => if a != 0.0 || b != 0.0 { 1.0 } else { 0.0 },
                BinOp::BitAnd => ((a as i64) & (b as i64)) as f64,
                BinOp::BitOr => ((a as i64) | (b as i64)) as f64,
                BinOp::BitXor => ((a as i64) ^ (b as i64)) as f64,
                BinOp::Shl => ((a as i64).wrapping_shl(b as u32)) as f64,
                BinOp::Shr => ((a as i64).wrapping_shr(b as u32)) as f64,
            }
        }
        Expr::Fact(e) => gamma_f64(sample_expr_f64(e, vars) + 1.0),
        Expr::DoubleFact(e) => {
            let n = sample_expr_f64(e, vars).round() as i64;
            if !(0..=170).contains(&n) {
                return f64::NAN;
            }
            let mut acc = 1.0;
            let mut k = n;
            while k > 1 {
                acc *= k as f64;
                k -= 2;
            }
            acc
        }
        Expr::Degree(e) => sample_expr_f64(e, vars) * std::f64::consts::PI / 180.0,
        Expr::Ternary {
            cond,
            then_br,
            else_br,
        } => {
            if sample_expr_f64(cond, vars) != 0.0 {
                sample_expr_f64(then_br, vars)
            } else {
                sample_expr_f64(else_br, vars)
            }
        }
        Expr::Call {
            name,
            args,
            bracket,
        } => {
            if !*bracket && args.len() == 1 {
                for &(vn, vv) in vars {
                    if vn == name {
                        return vv * sample_expr_f64(&args[0], vars);
                    }
                }
            }
            eval_fn_f64(name, args, vars)
        }
        _ => f64::NAN,
    }
}

fn const_f64(name: &str) -> Option<f64> {
    Some(match name {
        "pi" => std::f64::consts::PI,
        "e" => std::f64::consts::E,
        "tau" => std::f64::consts::TAU,
        "phi" | "goldenratio" => (1.0 + 5.0_f64.sqrt()) * 0.5,
        "eulergamma" => std::f64::consts::EULER_GAMMA,
        "ln2" => std::f64::consts::LN_2,
        "ln10" => std::f64::consts::LN_10,
        "sqrt2" => std::f64::consts::SQRT_2,
        "degree" => std::f64::consts::PI / 180.0,
        "true" => 1.0,
        "false" => 0.0,
        _ => return None,
    })
}

fn eval_fn_f64(name: &str, args: &[Expr], vars: &[(&str, f64)]) -> f64 {
    let a0 = || args.first().map_or(f64::NAN, |e| sample_expr_f64(e, vars));
    let a1 = || args.get(1).map_or(f64::NAN, |e| sample_expr_f64(e, vars));
    match name {
        "if" if args.len() == 3 => {
            if sample_expr_f64(&args[0], vars) != 0.0 {
                sample_expr_f64(&args[1], vars)
            } else {
                sample_expr_f64(&args[2], vars)
            }
        }
        "abs" => a0().abs(),
        "sign" | "sgn" => {
            let v = a0();
            if v > 0.0 {
                1.0
            } else if v < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        "floor" => a0().floor(),
        "ceiling" | "ceil" => a0().ceil(),
        "round" => a0().round(),
        "integerpart" | "trunc" => a0().trunc(),
        "fractionalpart" | "frac" => a0().fract(),
        "sqrt" => a0().sqrt(),
        "cuberoot" | "cbrt" => a0().cbrt(),
        "surd" | "nroot" => {
            let x = a0();
            let n = a1();
            if x < 0.0 && (n.round() as i64) % 2 != 0 {
                -(-x).powf(1.0 / n)
            } else {
                x.powf(1.0 / n)
            }
        }
        "root" => a1().powf(1.0 / a0()),
        "power" | "pow" => a0().powf(a1()),
        "exp" => a0().exp(),
        "exp2" => a0().exp2(),
        "ln" => a0().ln(),
        "log" => {
            if args.len() == 2 {
                a1().log(a0())
            } else {
                a0().ln()
            }
        }
        "log2" => a0().log2(),
        "log10" => a0().log10(),
        "hypot" => a0().hypot(a1()),
        "min" => a0().min(a1()),
        "max" => a0().max(a1()),
        "sin" => a0().sin(),
        "cos" => a0().cos(),
        "tan" => a0().tan(),
        "arcsin" | "asin" => a0().asin(),
        "arccos" | "acos" => a0().acos(),
        "arctan" | "atan" => {
            if args.len() == 2 {
                a1().atan2(a0())
            } else {
                a0().atan()
            }
        }
        "atan2" => a0().atan2(a1()),
        "csc" => 1.0 / a0().sin(),
        "sec" => 1.0 / a0().cos(),
        "cot" => 1.0 / a0().tan(),
        "sinh" => a0().sinh(),
        "cosh" => a0().cosh(),
        "tanh" => a0().tanh(),
        "arcsinh" | "asinh" => a0().asinh(),
        "arccosh" | "acosh" => a0().acosh(),
        "arctanh" | "atanh" => a0().atanh(),
        "mod" => {
            let a = a0();
            let b = a1();
            ((a % b) + b) % b
        }
        "gamma" => gamma_f64(a0()),
        "factorial" | "fact" => gamma_f64(a0() + 1.0),
        "erf" => crate::calc::extra::erf_f64(a0()),
        "erfc" => crate::calc::extra::erfc_f64(a0()),
        "zeta" => crate::calc::extra::zeta_f64(a0()),
        "sinc" => {
            let x = a0();
            if x.abs() < 1e-12 {
                1.0
            } else {
                x.sin() / x
            }
        }
        "logisticsigmoid" | "sigmoid" => 1.0 / (1.0 + (-a0()).exp()),
        "unitstep" => if a0() < 0.0 { 0.0 } else { 1.0 },
        "heavisidetheta" => {
            let x = a0();
            if x < 0.0 {
                0.0
            } else if x > 0.0 {
                1.0
            } else {
                0.5
            }
        }
        "unitbox" => if a0().abs() <= 0.5 { 1.0 } else { 0.0 },
        "unittriangle" => (1.0 - a0().abs()).max(0.0),
        "squarewave" => crate::calc::extra::square_wave_f64(a0()),
        "sawtoothwave" => crate::calc::extra::sawtooth_wave_f64(a0()),
        "trianglewave" => crate::calc::extra::triangle_wave_f64(a0()),
        _ => f64::NAN,
    }
}

/// Fast Lanczos approximation of Γ(z) for plotting `Gamma[x]` and `x!`.
fn gamma_f64(z: f64) -> f64 {
    if !z.is_finite() {
        return f64::NAN;
    }
    if z < 0.5 {
        let s = (std::f64::consts::PI * z).sin();
        if s.abs() < 1e-14 {
            return f64::NAN;
        }
        return std::f64::consts::PI / (s * gamma_f64(1.0 - z));
    }
    const COEFFS: &[f64] = &[
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let z = z - 1.0;
    let mut x = COEFFS[0];
    for (i, &c) in COEFFS.iter().enumerate().skip(1) {
        x += c / (z + i as f64);
    }
    let t = z + 7.5;
    (2.0 * std::f64::consts::PI).sqrt() * t.powf(z + 0.5) * (-t).exp() * x
}

pub fn sample_1d(expr: &Expr, var: &str, x_min: f64, x_max: f64, samples: usize) -> Vec<(f64, f64)> {
    let n = samples.max(16);
    let mut pts = Vec::with_capacity(n + 1);
    let span = x_max - x_min;
    for i in 0..=n {
        let x = x_min + span * (i as f64) / (n as f64);
        let y = sample_expr_f64(expr, &[(var, x)]);
        pts.push((x, y));
    }
    pts
}

pub fn find_sampled_roots(expr: &Expr, var: &str, pts: &[(f64, f64)], max_roots: usize) -> Vec<f64> {
    let mut roots = Vec::new();
    for pair in pts.windows(2) {
        if roots.len() >= max_roots {
            break;
        }
        let (x0, y0) = pair[0];
        let (x1, y1) = pair[1];
        if !y0.is_finite() || !y1.is_finite() {
            continue;
        }
        // Skip sign flips caused by vertical asymptotes (huge values)
        if y0.abs() > 1e3 || y1.abs() > 1e3 {
            continue;
        }
        if y0.abs() < 1e-9 {
            push_unique_root(&mut roots, x0);
        } else if y0 * y1 < 0.0 {
            let mut a = x0;
            let mut b = x1;
            let mut fa = y0;
            for _ in 0..28 {
                let m = (a + b) * 0.5;
                let fm = sample_expr_f64(expr, &[(var, m)]);
                if !fm.is_finite() {
                    break;
                }
                if fa * fm <= 0.0 {
                    b = m;
                } else {
                    a = m;
                    fa = fm;
                }
            }
            let r = (a + b) * 0.5;
            if sample_expr_f64(expr, &[(var, r)]).abs() < 1e-3 {
                push_unique_root(&mut roots, r);
            }
        }
    }
    roots
}

fn push_unique_root(roots: &mut Vec<f64>, r: f64) {
    let r = if r.abs() < 1e-8 { 0.0 } else { r };
    if !roots.iter().any(|&p| (p - r).abs() < 1e-4) {
        roots.push(r);
    }
}

pub fn build_plot_2d(
    exprs: &[Expr],
    var: &str,
    x_min: f64,
    x_max: f64,
) -> Option<(String, Vec<u8>)> {
    let mut curves = Vec::with_capacity(exprs.len());
    let mut all_min = f64::INFINITY;
    let mut all_max = f64::NEG_INFINITY;

    for (idx, e) in exprs.iter().enumerate() {
        let pts = sample_1d(e, var, x_min, x_max, 800);
        for &(_, y) in &pts {
            if y.is_finite() && y.abs() < 1e12 {
                all_min = all_min.min(y);
                all_max = all_max.max(y);
            }
        }
        curves.push(Curve2D {
            label: format_expr(e),
            color: CURVE_PALETTE[idx % CURVE_PALETTE.len()],
            points: pts,
        });
    }
    if !all_min.is_finite() {
        return None;
    }

    let title = if exprs.len() == 1 {
        format!("y = {}", format_expr(&exprs[0]))
    } else {
        exprs
            .iter()
            .map(format_expr)
            .collect::<Vec<_>>()
            .join(",  ")
    };

    let roots = if exprs.len() == 1 {
        find_sampled_roots(&exprs[0], var, &curves[0].points, 6)
    } else {
        Vec::new()
    };

    let domain_s = format!("{} in [{}, {}]", var, format_tick(x_min, false), format_tick(x_max, false));
    let range_s = format!("y in [{}, {}]", format_tick(all_min, false), format_tick(all_max, false));

    let png = render_2d(&PlotSpec2D {
        x_min,
        x_max,
        y_range: None,
        curves,
        shade: None,
        markers: Vec::new(),
    })?;

    let mut summary = format!("{title}\nDomain: {domain_s}\nRange:  {range_s}");
    if !roots.is_empty() {
        let rlist = roots
            .iter()
            .map(|&r| format_tick(r, false))
            .collect::<Vec<_>>()
            .join(", ");
        summary.push_str(&format!("\nZeros:  {var} ≈ {rlist}"));
    }
    Some((summary, png))
}

pub fn build_plot_3d(
    expr: &Expr,
    x_var: &str,
    x_min: f64,
    x_max: f64,
    y_var: &str,
    y_min: f64,
    y_max: f64,
) -> Option<(String, Vec<u8>)> {
    const N: usize = 68;
    let mut grid = Vec::with_capacity(N);
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    let mut peak = (0.0, 0.0, f64::NEG_INFINITY);
    let mut valley = (0.0, 0.0, f64::INFINITY);

    for iy in 0..N {
        let y = y_min + (y_max - y_min) * (iy as f64) / ((N - 1) as f64);
        let mut row = Vec::with_capacity(N);
        for ix in 0..N {
            let x = x_min + (x_max - x_min) * (ix as f64) / ((N - 1) as f64);
            let z = sample_expr_f64(expr, &[(x_var, x), (y_var, y)]);
            if z.is_finite() && z.abs() < 1e12 {
                if z < z_min {
                    z_min = z;
                    valley = (x, y, z);
                }
                if z > z_max {
                    z_max = z;
                    peak = (x, y, z);
                }
            }
            row.push(z);
        }
        grid.push(row);
    }
    if !z_min.is_finite() {
        return None;
    }

    let title = format!("z = {}", format_expr(expr));

    let png = render_3d(&PlotSpec3D {
        x_var: x_var.to_string(),
        y_var: y_var.to_string(),
        x_min,
        x_max,
        y_min,
        y_max,
        grid,
    })?;

    let summary = format!(
        "{title}\nDomain: {x_var} in [{}, {}], {y_var} in [{}, {}]\nRange:  z in [{}, {}]\nPeak:   ({}, {}, {})  |  Min: ({}, {}, {})",
        format_tick(x_min, false),
        format_tick(x_max, false),
        format_tick(y_min, false),
        format_tick(y_max, false),
        format_tick(z_min, false),
        format_tick(z_max, false),
        format_tick(peak.0, false),
        format_tick(peak.1, false),
        format_tick(peak.2, false),
        format_tick(valley.0, false),
        format_tick(valley.1, false),
        format_tick(valley.2, false),
    );
    Some((summary, png))
}

pub fn build_polar_plot(expr: &Expr, var: &str, t_min: f64, t_max: f64) -> Option<(String, Vec<u8>)> {
    const N: usize = 900;
    let mut pts = Vec::with_capacity(N + 1);
    let mut r_max = 0.0_f64;
    for i in 0..=N {
        let t = t_min + (t_max - t_min) * (i as f64) / (N as f64);
        let r = sample_expr_f64(expr, &[(var, t)]);
        if r.is_finite() && r.abs() < 1e9 {
            r_max = r_max.max(r.abs());
            pts.push((r * t.cos(), r * t.sin()));
        } else {
            pts.push((f64::NAN, f64::NAN));
        }
    }
    if r_max <= 0.0 {
        return None;
    }

    let title = format!("r({var}) = {}", format_expr(expr));
    let footer = format!(
        "{var} in [{}, {}]   ·   r_max = {}",
        format_tick(t_min, false),
        format_tick(t_max, false),
        format_tick(r_max, false),
    );
    let png = render_polar(&PolarPlotSpec {
        points: pts,
        r_max,
    })?;
    let summary = format!("{title}\nRange: {footer}");
    Some((summary, png))
}

pub fn build_parametric_plot(
    x_expr: &Expr,
    y_expr: &Expr,
    var: &str,
    t_min: f64,
    t_max: f64,
) -> Option<(String, Vec<u8>)> {
    const N: usize = 900;
    let mut pts = Vec::with_capacity(N + 1);
    let mut xmin = f64::INFINITY;
    let mut xmax = f64::NEG_INFINITY;
    let mut ymin = f64::INFINITY;
    let mut ymax = f64::NEG_INFINITY;
    for i in 0..=N {
        let t = t_min + (t_max - t_min) * (i as f64) / (N as f64);
        let x = sample_expr_f64(x_expr, &[(var, t)]);
        let y = sample_expr_f64(y_expr, &[(var, t)]);
        if x.is_finite() && y.is_finite() && x.abs() < 1e9 && y.abs() < 1e9 {
            xmin = xmin.min(x);
            xmax = xmax.max(x);
            ymin = ymin.min(y);
            ymax = ymax.max(y);
            pts.push((x, y));
        } else {
            pts.push((f64::NAN, f64::NAN));
        }
    }
    if !xmin.is_finite() {
        return None;
    }
    let title = format!("({}, {})", format_expr(x_expr), format_expr(y_expr));
    let footer = format!(
        "{var} in [{}, {}]   ·   x in [{}, {}]   ·   y in [{}, {}]",
        format_tick(t_min, false),
        format_tick(t_max, false),
        format_tick(xmin, false),
        format_tick(xmax, false),
        format_tick(ymin, false),
        format_tick(ymax, false),
    );
    let png = render_parametric(&ParametricPlotSpec {
        points: pts,
    })?;
    let summary = format!("Parametric {title}\n{footer}");
    Some((summary, png))
}

pub fn build_integral_plot(expr: &Expr, var: &str, a: f64, b: f64) -> Option<Vec<u8>> {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let span = (hi - lo).max(1e-6);
    let x_min = lo - span * 0.22;
    let x_max = hi + span * 0.22;
    let pts = sample_1d(expr, var, x_min, x_max, 800);
    render_2d(&PlotSpec2D {
        x_min,
        x_max,
        y_range: None,
        curves: vec![Curve2D {
            label: format_expr(expr),
            color: CURVE_PALETTE[0],
            points: pts,
        }],
        shade: Some(ShadeRegion {
            curve_idx: 0,
            x_min: a,
            x_max: b,
        }),
        markers: Vec::new(),
    })
}

pub fn build_solve_plot(f_expr: &Expr, var: &str, real_roots: &[f64]) -> Option<Vec<u8>> {
    let (x_min, x_max) = if real_roots.is_empty() {
        (-6.0, 6.0)
    } else {
        let rmin = real_roots.iter().copied().fold(f64::INFINITY, f64::min);
        let rmax = real_roots.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let span = (rmax - rmin).max(2.0);
        (rmin - span * 0.65, rmax + span * 0.65)
    };
    let pts = sample_1d(f_expr, var, x_min, x_max, 800);
    let markers = real_roots
        .iter()
        .take(8)
        .map(|&r| PlotMarker {
            x: r,
            y: 0.0,
            label: format!("{var} = {}", format_tick(r, false)),
        })
        .collect();
    render_2d(&PlotSpec2D {
        x_min,
        x_max,
        y_range: None,
        curves: vec![Curve2D {
            label: format_expr(f_expr),
            color: CURVE_PALETTE[0],
            points: pts,
        }],
        shade: None,
        markers,
    })
}

pub fn build_deriv_plot(orig: &Expr, deriv: &Expr, var: &str) -> Option<Vec<u8>> {
    let x_min = -6.0;
    let x_max = 6.0;
    let pts_f = sample_1d(orig, var, x_min, x_max, 700);
    let pts_d = sample_1d(deriv, var, x_min, x_max, 700);
    let has_valid = pts_f.iter().any(|p| p.1.is_finite()) && pts_d.iter().any(|p| p.1.is_finite());
    if !has_valid {
        return None;
    }
    render_2d(&PlotSpec2D {
        x_min,
        x_max,
        y_range: None,
        curves: vec![
            Curve2D {
                label: format!("f({var})"),
                color: CURVE_PALETTE[0],
                points: pts_f,
            },
            Curve2D {
                label: format!("f'({var})"),
                color: CURVE_PALETTE[1],
                points: pts_d,
            },
        ],
        shade: None,
        markers: Vec::new(),
    })
}

/// Wolfram-Alpha-style comprehensive function analysis (`Analyze[expr]`).
pub fn build_analyze_func(expr: &Expr, var: &str) -> Option<(String, Vec<u8>)> {
    let f_str = format_expr(expr);
    let d1 = diff_expr(expr, var).map(simplify_expr);
    let d2 = d1.as_ref().and_then(|e| diff_expr(e, var)).map(simplify_expr);

    let scan_pts = sample_1d(expr, var, -6.0, 6.0, 800);
    if !scan_pts.iter().any(|p| p.1.is_finite()) {
        return None;
    }

    let roots = find_sampled_roots(expr, var, &scan_pts, 6);
    let mut extrema = Vec::new();
    if let Some(ref d1e) = d1 {
        let pts_d1 = sample_1d(d1e, var, -6.0, 6.0, 600);
        for cx in find_sampled_roots(d1e, var, &pts_d1, 4) {
            let cy = sample_expr_f64(expr, &[(var, cx)]);
            if cy.is_finite() && cy.abs() < 1e6 {
                extrema.push((cx, cy));
            }
        }
    }

    // Smart framing around detected roots & extrema so local features stand out clearly
    let mut feat_xs: Vec<f64> = roots.clone();
    feat_xs.extend(extrema.iter().map(|&(x, _)| x));
    let (x_min, x_max) = if !feat_xs.is_empty() {
        let lo = feat_xs.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = feat_xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let span = (hi - lo).max(2.0);
        ((lo - span * 0.45).max(-8.0), (hi + span * 0.45).min(8.0))
    } else {
        (-6.0, 6.0)
    };
    let pts = sample_1d(expr, var, x_min, x_max, 800);

    let mut markers: Vec<PlotMarker> = roots
        .iter()
        .map(|&r| PlotMarker {
            x: r,
            y: 0.0,
            label: format!("root {}", format_tick(r, false)),
        })
        .collect();
    for &(cx, cy) in &extrema {
        if !roots.iter().any(|&r| (r - cx).abs() < 1e-3) {
            let kind = if let Some(ref d2e) = d2 {
                let c2 = sample_expr_f64(d2e, &[(var, cx)]);
                if c2 < -1e-4 {
                    "max "
                } else if c2 > 1e-4 {
                    "min "
                } else {
                    ""
                }
            } else {
                ""
            };
            markers.push(PlotMarker {
                x: cx,
                y: cy,
                label: format!("{}({}, {})", kind, format_tick(cx, false), format_tick(cy, false)),
            });
        }
    }

    let mut lines = vec![format!("Function:  f({var}) = {f_str}")];
    if let Some(ref e) = d1 {
        lines.push(format!("f'({var}):    {}", format_expr(e)));
    }
    if let Some(ref e) = d2 {
        lines.push(format!("f''({var}):   {}", format_expr(e)));
    }
    if !roots.is_empty() {
        let rs = roots
            .iter()
            .map(|&r| format_tick(r, false))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!("Roots:     {var} ≈ {rs}"));
    }
    if !extrema.is_empty() {
        let es = extrema
            .iter()
            .map(|&(x, y)| format!("({}, {})", format_tick(x, false), format_tick(y, false)))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!("Extrema:   {es}"));
    }

    let mut curves = vec![Curve2D {
        label: format!("f({var})"),
        color: CURVE_PALETTE[0],
        points: pts,
    }];
    if let Some(ref d1e) = d1 {
        curves.push(Curve2D {
            label: format!("f'({var})"),
            color: CURVE_PALETTE[1],
            points: sample_1d(d1e, var, x_min, x_max, 700),
        });
    }

    let png = render_2d(&PlotSpec2D {
        x_min,
        x_max,
        y_range: None,
        curves,
        shade: None,
        markers,
    })?;

    Some((lines.join("\n"), png))
}
