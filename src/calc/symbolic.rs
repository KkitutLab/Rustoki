//! Symbolic differentiation, algebraic simplification, expression formatting,
//! and exact polynomial extraction (degree 1 & 2) for Wolfram-Alpha-style `D` and `Solve`.

use super::eval::{eval_expr, Env};
use super::int512::{I512, U512};
use super::num::Num;
use super::parser::{is_builtin_const, BinOp, Expr, UnaryOp};

/// Substitute `var -> replacement` throughout an expression AST.
pub fn subst_expr(expr: &Expr, var: &str, replacement: &Expr) -> Expr {
    match expr {
        Expr::Num(n) => Expr::Num(*n),
        Expr::Ident(s) => {
            if s == var {
                replacement.clone()
            } else {
                Expr::Ident(s.clone())
            }
        }
        Expr::Unary(op, inner) => Expr::Unary(*op, Box::new(subst_expr(inner, var, replacement))),
        Expr::Binary(op, l, r) => Expr::Binary(
            *op,
            Box::new(subst_expr(l, var, replacement)),
            Box::new(subst_expr(r, var, replacement)),
        ),
        Expr::Fact(e) => Expr::Fact(Box::new(subst_expr(e, var, replacement))),
        Expr::DoubleFact(e) => Expr::DoubleFact(Box::new(subst_expr(e, var, replacement))),
        Expr::Degree(e) => Expr::Degree(Box::new(subst_expr(e, var, replacement))),
        Expr::Ternary {
            cond,
            then_br,
            else_br,
        } => Expr::Ternary {
            cond: Box::new(subst_expr(cond, var, replacement)),
            then_br: Box::new(subst_expr(then_br, var, replacement)),
            else_br: Box::new(subst_expr(else_br, var, replacement)),
        },
        Expr::Call {
            name,
            args,
            bracket,
        } => {
            // Treat `x(expr)` as `x * expr` when `name == var` and parens were used.
            if name == var && !*bracket && args.len() == 1 {
                return Expr::Binary(
                    BinOp::Mul,
                    Box::new(replacement.clone()),
                    Box::new(subst_expr(&args[0], var, replacement)),
                );
            }
            Expr::Call {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|a| subst_expr(a, var, replacement))
                    .collect(),
                bracket: *bracket,
            }
        }
        Expr::List(items) => Expr::List(
            items
                .iter()
                .map(|e| subst_expr(e, var, replacement))
                .collect(),
        ),
        Expr::Index {
            target,
            index,
            one_based,
        } => Expr::Index {
            target: Box::new(subst_expr(target, var, replacement)),
            index: Box::new(subst_expr(index, var, replacement)),
            one_based: *one_based,
        },
        Expr::Rule(l, r) => Expr::Rule(
            Box::new(subst_expr(l, var, replacement)),
            Box::new(subst_expr(r, var, replacement)),
        ),
        Expr::ReplaceAll(l, r) => Expr::ReplaceAll(
            Box::new(subst_expr(l, var, replacement)),
            Box::new(subst_expr(r, var, replacement)),
        ),
    }
}

pub fn contains_var(expr: &Expr, var: &str) -> bool {
    match expr {
        Expr::Num(_) => false,
        Expr::Ident(s) => s == var,
        Expr::Unary(_, e) | Expr::Fact(e) | Expr::DoubleFact(e) | Expr::Degree(e) => {
            contains_var(e, var)
        }
        Expr::Binary(_, l, r) | Expr::Rule(l, r) | Expr::ReplaceAll(l, r) => {
            contains_var(l, var) || contains_var(r, var)
        }
        Expr::Ternary {
            cond,
            then_br,
            else_br,
        } => contains_var(cond, var) || contains_var(then_br, var) || contains_var(else_br, var),
        Expr::Call {
            name,
            args,
            bracket,
        } => (name == var && !*bracket && args.len() == 1) || args.iter().any(|a| contains_var(a, var)),
        Expr::List(items) => items.iter().any(|e| contains_var(e, var)),
        Expr::Index { target, index, .. } => contains_var(target, var) || contains_var(index, var),
    }
}

/// Symbolic derivative `d(expr) / d(var)`. Returns `None` for non-differentiable nodes.
pub fn diff_expr(expr: &Expr, var: &str) -> Option<Expr> {
    if !contains_var(expr, var) {
        return Some(Expr::Num(Num::ZERO));
    }
    match expr {
        Expr::Num(_) => Some(Expr::Num(Num::ZERO)),
        Expr::Ident(s) => Some(Expr::Num(if s == var { Num::ONE } else { Num::ZERO })),
        Expr::Unary(UnaryOp::Pos, u) => diff_expr(u, var),
        Expr::Unary(UnaryOp::Neg, u) => Some(Expr::Unary(UnaryOp::Neg, Box::new(diff_expr(u, var)?))),
        Expr::Unary(UnaryOp::Sqrt, u) => {
            // d/dx sqrt(u) = u' / (2 * sqrt(u))
            let du = diff_expr(u, var)?;
            let denom = bin(
                BinOp::Mul,
                Expr::Num(Num::from_i64(2)),
                call1("sqrt", u.as_ref().clone()),
            );
            Some(bin(BinOp::Div, du, denom))
        }
        Expr::Binary(BinOp::Add, u, v) => Some(bin(BinOp::Add, diff_expr(u, var)?, diff_expr(v, var)?)),
        Expr::Binary(BinOp::Sub, u, v) => Some(bin(BinOp::Sub, diff_expr(u, var)?, diff_expr(v, var)?)),
        Expr::Binary(BinOp::Mul, u, v) => {
            let du = diff_expr(u, var)?;
            let dv = diff_expr(v, var)?;
            Some(bin(
                BinOp::Add,
                bin(BinOp::Mul, du, v.as_ref().clone()),
                bin(BinOp::Mul, u.as_ref().clone(), dv),
            ))
        }
        Expr::Binary(BinOp::Div, u, v) => {
            let du = diff_expr(u, var)?;
            let dv = diff_expr(v, var)?;
            let num = bin(
                BinOp::Sub,
                bin(BinOp::Mul, du, v.as_ref().clone()),
                bin(BinOp::Mul, u.as_ref().clone(), dv),
            );
            let den = bin(BinOp::Pow, v.as_ref().clone(), Expr::Num(Num::from_i64(2)));
            Some(bin(BinOp::Div, num, den))
        }
        Expr::Binary(BinOp::Pow, u, v) => {
            let u_has = contains_var(u, var);
            let v_has = contains_var(v, var);
            match (u_has, v_has) {
                (true, false) => {
                    // Power rule: v * u^(v - 1) * u'
                    let du = diff_expr(u, var)?;
                    let v_minus_1 = bin(BinOp::Sub, v.as_ref().clone(), Expr::Num(Num::ONE));
                    let p = bin(BinOp::Pow, u.as_ref().clone(), v_minus_1);
                    Some(bin(BinOp::Mul, bin(BinOp::Mul, v.as_ref().clone(), p), du))
                }
                (false, true) => {
                    // Exponential rule: u^v * ln(u) * v'
                    let dv = diff_expr(v, var)?;
                    let base_ln = if matches!(u.as_ref(), Expr::Ident(s) if s == "e") {
                        Expr::Num(Num::ONE)
                    } else {
                        call1("ln", u.as_ref().clone())
                    };
                    Some(bin(
                        BinOp::Mul,
                        bin(BinOp::Mul, expr.clone(), base_ln),
                        dv,
                    ))
                }
                (true, true) => {
                    // General: u^v * (v' * ln(u) + v * u' / u)
                    let du = diff_expr(u, var)?;
                    let dv = diff_expr(v, var)?;
                    let t1 = bin(BinOp::Mul, dv, call1("ln", u.as_ref().clone()));
                    let t2 = bin(
                        BinOp::Div,
                        bin(BinOp::Mul, v.as_ref().clone(), du),
                        u.as_ref().clone(),
                    );
                    Some(bin(BinOp::Mul, expr.clone(), bin(BinOp::Add, t1, t2)))
                }
                (false, false) => Some(Expr::Num(Num::ZERO)),
            }
        }
        Expr::Call {
            name,
            args,
            bracket,
        } => {
            // Implicit multiplication `x(expr)` -> `x * expr`
            if name == var && !*bracket && args.len() == 1 {
                let prod = bin(BinOp::Mul, Expr::Ident(var.to_string()), args[0].clone());
                return diff_expr(&prod, var);
            }
            if args.len() != 1 {
                return None;
            }
            let u = &args[0];
            let du = diff_expr(u, var)?;
            let factor = match name.as_str() {
                "sin" => call1("cos", u.clone()),
                "cos" => Expr::Unary(UnaryOp::Neg, Box::new(call1("sin", u.clone()))),
                "tan" => bin(
                    BinOp::Div,
                    Expr::Num(Num::ONE),
                    bin(
                        BinOp::Pow,
                        call1("cos", u.clone()),
                        Expr::Num(Num::from_i64(2)),
                    ),
                ),
                "asin" | "arcsin" => bin(
                    BinOp::Div,
                    Expr::Num(Num::ONE),
                    call1(
                        "sqrt",
                        bin(
                            BinOp::Sub,
                            Expr::Num(Num::ONE),
                            bin(BinOp::Pow, u.clone(), Expr::Num(Num::from_i64(2))),
                        ),
                    ),
                ),
                "acos" | "arccos" => bin(
                    BinOp::Div,
                    Expr::Num(Num::from_i64(-1)),
                    call1(
                        "sqrt",
                        bin(
                            BinOp::Sub,
                            Expr::Num(Num::ONE),
                            bin(BinOp::Pow, u.clone(), Expr::Num(Num::from_i64(2))),
                        ),
                    ),
                ),
                "atan" | "arctan" => bin(
                    BinOp::Div,
                    Expr::Num(Num::ONE),
                    bin(
                        BinOp::Add,
                        Expr::Num(Num::ONE),
                        bin(BinOp::Pow, u.clone(), Expr::Num(Num::from_i64(2))),
                    ),
                ),
                "sinh" => call1("cosh", u.clone()),
                "cosh" => call1("sinh", u.clone()),
                "tanh" => bin(
                    BinOp::Div,
                    Expr::Num(Num::ONE),
                    bin(
                        BinOp::Pow,
                        call1("cosh", u.clone()),
                        Expr::Num(Num::from_i64(2)),
                    ),
                ),
                "exp" => call1("exp", u.clone()),
                "ln" | "log" => bin(BinOp::Div, Expr::Num(Num::ONE), u.clone()),
                "log2" => bin(
                    BinOp::Div,
                    Expr::Num(Num::ONE),
                    bin(BinOp::Mul, u.clone(), Expr::Ident("ln2".into())),
                ),
                "log10" => bin(
                    BinOp::Div,
                    Expr::Num(Num::ONE),
                    bin(BinOp::Mul, u.clone(), Expr::Ident("ln10".into())),
                ),
                "sqrt" => bin(
                    BinOp::Div,
                    Expr::Num(Num::ONE),
                    bin(
                        BinOp::Mul,
                        Expr::Num(Num::from_i64(2)),
                        call1("sqrt", u.clone()),
                    ),
                ),
                "cbrt" | "cuberoot" => bin(
                    BinOp::Div,
                    Expr::Num(Num::ONE),
                    bin(
                        BinOp::Mul,
                        Expr::Num(Num::from_i64(3)),
                        bin(
                            BinOp::Pow,
                            call1("cbrt", u.clone()),
                            Expr::Num(Num::from_i64(2)),
                        ),
                    ),
                ),
                _ => return None,
            };
            Some(bin(BinOp::Mul, factor, du))
        }
        _ => None,
    }
}

/// Algebraic simplifier (constant folding + arithmetic identities).
pub fn simplify_expr(expr: Expr) -> Expr {
    match expr {
        Expr::Unary(UnaryOp::Pos, e) => simplify_expr(*e),
        Expr::Unary(UnaryOp::Neg, e) => match simplify_expr(*e) {
            Expr::Num(n) => Expr::Num(n.neg()),
            Expr::Unary(UnaryOp::Neg, inner) => *inner,
            Expr::Binary(BinOp::Mul, l, r) => {
                if let Expr::Num(n) = *l {
                    simplify_bin(BinOp::Mul, Expr::Num(n.neg()), *r)
                } else {
                    Expr::Unary(UnaryOp::Neg, Box::new(bin(BinOp::Mul, *l, *r)))
                }
            }
            other => Expr::Unary(UnaryOp::Neg, Box::new(other)),
        },
        Expr::Unary(op, e) => Expr::Unary(op, Box::new(simplify_expr(*e))),
        Expr::Binary(op, l, r) => {
            let ls = simplify_expr(*l);
            let rs = simplify_expr(*r);
            simplify_bin(op, ls, rs)
        }
        Expr::Call {
            name,
            args,
            bracket,
        } => Expr::Call {
            name,
            args: args.into_iter().map(simplify_expr).collect(),
            bracket,
        },
        other => other,
    }
}

fn simplify_bin(op: BinOp, l: Expr, r: Expr) -> Expr {
    // Pure constant folding
    if let (Expr::Num(a), Expr::Num(b)) = (&l, &r) {
        let folded = match op {
            BinOp::Add => a.add(*b).ok(),
            BinOp::Sub => a.sub(*b).ok(),
            BinOp::Mul => a.mul(*b).ok(),
            BinOp::Div => a.div(*b).ok(),
            BinOp::Pow => a.pow(*b).ok(),
            _ => None,
        };
        if let Some(n) = folded {
            return Expr::Num(n);
        }
    }

    match op {
        BinOp::Add => {
            if is_zero(&l) {
                return r;
            }
            if is_zero(&r) {
                return l;
            }
            if let Expr::Unary(UnaryOp::Neg, inner) = r {
                return simplify_bin(BinOp::Sub, l, *inner);
            }
            if let Expr::Num(n) = r {
                if n.is_neg() {
                    return simplify_bin(BinOp::Sub, l, Expr::Num(n.abs()));
                }
            }
            if let Expr::Binary(BinOp::Mul, ref c_box, ref rest) = r {
                if let Expr::Num(n) = c_box.as_ref() {
                    if n.is_neg() {
                        let pos = simplify_bin(BinOp::Mul, Expr::Num(n.abs()), rest.as_ref().clone());
                        return simplify_bin(BinOp::Sub, l, pos);
                    }
                }
            }
            bin(BinOp::Add, l, r)
        }
        BinOp::Sub => {
            if is_zero(&r) {
                return l;
            }
            if is_zero(&l) {
                return simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(r)));
            }
            bin(BinOp::Sub, l, r)
        }
        BinOp::Mul => {
            if is_zero(&l) || is_zero(&r) {
                return Expr::Num(Num::ZERO);
            }
            if is_one(&l) {
                return r;
            }
            if is_one(&r) {
                return l;
            }
            if is_neg_one(&l) {
                return simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(r)));
            }
            if is_neg_one(&r) {
                return simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(l)));
            }
            // Pull numeric constant to the left and combine nested numeric coefficients:
            // `(c1 * x) * c2 -> (c1 * c2) * x`, `x * c -> c * x`
            match (l, r) {
                (Expr::Num(a), Expr::Binary(BinOp::Div, num_box, den_box)) => {
                    if let Expr::Num(d) = *den_box {
                        if let Ok(q) = a.div(d) {
                            return simplify_bin(BinOp::Mul, Expr::Num(q), *num_box);
                        }
                    }
                    bin(BinOp::Mul, Expr::Num(a), bin(BinOp::Div, *num_box, *den_box))
                }
                (Expr::Num(a), Expr::Binary(BinOp::Mul, b_box, rest)) => {
                    if let Expr::Num(b) = *b_box {
                        if let Ok(c) = a.mul(b) {
                            return simplify_bin(BinOp::Mul, Expr::Num(c), *rest);
                        }
                    }
                    bin(BinOp::Mul, Expr::Num(a), bin(BinOp::Mul, *b_box, *rest))
                }
                (Expr::Binary(BinOp::Mul, a_box, rest), Expr::Num(b)) => {
                    if let Expr::Num(a) = *a_box {
                        if let Ok(c) = a.mul(b) {
                            return simplify_bin(BinOp::Mul, Expr::Num(c), *rest);
                        }
                    }
                    bin(BinOp::Mul, Expr::Num(b), bin(BinOp::Mul, *a_box, *rest))
                }
                (other, Expr::Num(c)) => simplify_bin(BinOp::Mul, Expr::Num(c), other),
                (Expr::Unary(UnaryOp::Neg, a), b) => {
                    simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(simplify_bin(BinOp::Mul, *a, b))))
                }
                (a, Expr::Unary(UnaryOp::Neg, b)) => {
                    simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(simplify_bin(BinOp::Mul, a, *b))))
                }
                (a, b) => bin(BinOp::Mul, a, b),
            }
        }
        BinOp::Div => {
            if is_zero(&l) {
                return Expr::Num(Num::ZERO);
            }
            if is_one(&r) {
                return l;
            }
            bin(BinOp::Div, l, r)
        }
        BinOp::Pow => {
            if is_zero(&r) || is_one(&l) {
                return Expr::Num(Num::ONE);
            }
            if is_one(&r) {
                return l;
            }
            bin(BinOp::Pow, l, r)
        }
        _ => bin(op, l, r),
    }
}

/// Human-readable Wolfram-style math expression formatter (e.g. `3x^2 + 4x`).
pub fn format_expr(expr: &Expr) -> String {
    fmt_prec(expr, 0)
}

fn fmt_prec(expr: &Expr, parent_prec: u8) -> String {
    match expr {
        Expr::Num(n) => format!("{n}"),
        Expr::Ident(s) => s.clone(),
        Expr::Unary(UnaryOp::Neg, inner) => {
            let s = fmt_prec(inner, 3);
            let out = format!("-{s}");
            if parent_prec > 2 {
                format!("({out})")
            } else {
                out
            }
        }
        Expr::Unary(UnaryOp::Sqrt, inner) => format!("sqrt({})", fmt_prec(inner, 0)),
        Expr::Unary(UnaryOp::Pos, inner) => fmt_prec(inner, parent_prec),
        Expr::Unary(UnaryOp::LNot, inner) => format!("!{}", fmt_prec(inner, 4)),
        Expr::Unary(UnaryOp::BitNot, inner) => format!("~{}", fmt_prec(inner, 4)),
        Expr::Binary(op, l, r) => {
            let prec = match op {
                BinOp::Add | BinOp::Sub => 1,
                BinOp::Mul | BinOp::Div => 2,
                BinOp::Pow => 4,
                _ => 0,
            };
            let s = match op {
                BinOp::Add => format!("{} + {}", fmt_prec(l, 1), fmt_prec(r, 1)),
                BinOp::Sub => format!("{} - {}", fmt_prec(l, 1), fmt_prec(r, 2)),
                BinOp::Mul => {
                    // Use clean juxtaposition `3x`, `3x^2`, `2sin(x)` when LHS is a number and RHS starts with ident/pow-of-ident.
                    let juxt = matches!(l.as_ref(), Expr::Num(Num::Int(_)))
                        && matches!(
                            r.as_ref(),
                            Expr::Ident(_) | Expr::Binary(BinOp::Pow, _, _) | Expr::Call { .. }
                        );
                    if juxt {
                        format!("{}{}", fmt_prec(l, 2), fmt_prec(r, 3))
                    } else {
                        format!("{} * {}", fmt_prec(l, 2), fmt_prec(r, 2))
                    }
                }
                BinOp::Div => format!("{} / {}", fmt_prec(l, 2), fmt_prec(r, 3)),
                BinOp::Pow => format!("{}^{}", fmt_prec(l, 5), fmt_prec(r, 4)),
                _ => format!("({} ? {})", fmt_prec(l, 0), fmt_prec(r, 0)),
            };
            if prec < parent_prec {
                format!("({s})")
            } else {
                s
            }
        }
        Expr::Call { name, args, .. } => {
            let joined = args
                .iter()
                .map(|a| fmt_prec(a, 0))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{name}({joined})")
        }
        Expr::Fact(e) => format!("{}!", fmt_prec(e, 5)),
        Expr::DoubleFact(e) => format!("{}!!", fmt_prec(e, 5)),
        Expr::Degree(e) => format!("{}°", fmt_prec(e, 5)),
        _ => "?".to_string(),
    }
}

/// Extracts exact polynomial coefficients `[c0, c1, c2]` (degree <= 2) in `var`.
/// Returns `None` if the expression is not a polynomial of degree <= 2 in `var`.
pub fn extract_quadratic<F>(expr: &Expr, var: &str, eval_const: &mut F) -> Option<[Num; 3]>
where
    F: FnMut(&Expr) -> Option<Num>,
{
    if !contains_var(expr, var) {
        let c = eval_const(expr)?;
        return Some([c, Num::ZERO, Num::ZERO]);
    }
    match expr {
        Expr::Ident(s) if s == var => Some([Num::ZERO, Num::ONE, Num::ZERO]),
        Expr::Unary(UnaryOp::Pos, e) => extract_quadratic(e, var, eval_const),
        Expr::Unary(UnaryOp::Neg, e) => {
            let p = extract_quadratic(e, var, eval_const)?;
            Some([p[0].neg(), p[1].neg(), p[2].neg()])
        }
        Expr::Binary(BinOp::Add, l, r) => {
            let a = extract_quadratic(l, var, eval_const)?;
            let b = extract_quadratic(r, var, eval_const)?;
            Some([
                a[0].add(b[0]).ok()?,
                a[1].add(b[1]).ok()?,
                a[2].add(b[2]).ok()?,
            ])
        }
        Expr::Binary(BinOp::Sub, l, r) => {
            let a = extract_quadratic(l, var, eval_const)?;
            let b = extract_quadratic(r, var, eval_const)?;
            Some([
                a[0].sub(b[0]).ok()?,
                a[1].sub(b[1]).ok()?,
                a[2].sub(b[2]).ok()?,
            ])
        }
        Expr::Binary(BinOp::Mul, l, r) => {
            let a = extract_quadratic(l, var, eval_const)?;
            let b = extract_quadratic(r, var, eval_const)?;
            poly_mul_deg2(a, b)
        }
        Expr::Binary(BinOp::Div, l, r) => {
            if contains_var(r, var) {
                return None;
            }
            let a = extract_quadratic(l, var, eval_const)?;
            let d = eval_const(r)?;
            if d.is_zero() {
                return None;
            }
            Some([a[0].div(d).ok()?, a[1].div(d).ok()?, a[2].div(d).ok()?])
        }
        Expr::Binary(BinOp::Pow, l, r) => {
            if contains_var(r, var) {
                return None;
            }
            let exp = eval_const(r)?.as_u32().ok()?;
            let base = extract_quadratic(l, var, eval_const)?;
            match exp {
                0 => Some([Num::ONE, Num::ZERO, Num::ZERO]),
                1 => Some(base),
                2 => poly_mul_deg2(base, base),
                _ => None,
            }
        }
        Expr::Call {
            name,
            args,
            bracket,
        } if name == var && !*bracket && args.len() == 1 => {
            let rhs = extract_quadratic(&args[0], var, eval_const)?;
            poly_mul_deg2([Num::ZERO, Num::ONE, Num::ZERO], rhs)
        }
        _ => None,
    }
}

fn poly_mul_deg2(a: [Num; 3], b: [Num; 3]) -> Option<[Num; 3]> {
    // Reject degree > 2
    if (!a[2].is_zero() && (!b[1].is_zero() || !b[2].is_zero()))
        || (!b[2].is_zero() && !a[1].is_zero())
    {
        return None;
    }
    let c0 = a[0].mul(b[0]).ok()?;
    let c1 = a[0].mul(b[1]).ok()?.add(a[1].mul(b[0]).ok()?).ok()?;
    let c2 = a[0]
        .mul(b[2])
        .ok()?
        .add(a[1].mul(b[1]).ok()?)
        .ok()?
        .add(a[2].mul(b[0]).ok()?)
        .ok()?;
    Some([c0, c1, c2])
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

fn is_zero(e: &Expr) -> bool {
    matches!(e, Expr::Num(n) if n.is_zero())
}

fn is_one(e: &Expr) -> bool {
    matches!(e, Expr::Num(n) if n.eq_num(Num::ONE))
}

fn is_neg_one(e: &Expr) -> bool {
    matches!(e, Expr::Num(n) if n.eq_num(Num::from_i64(-1)))
}

// =========================================================================
// Symbolic Algebra: Expand, Factor, Simplify, Indefinite Integrate, Poly
// =========================================================================

/// Finds the first free variable name in `expr` (ignoring built-in constants).
pub fn find_free_var(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Num(_) => None,
        Expr::Ident(s) => {
            if is_builtin_const(s) || s == "infinity" || s == "inf" {
                None
            } else {
                Some(s.clone())
            }
        }
        Expr::Unary(_, e) | Expr::Fact(e) | Expr::DoubleFact(e) | Expr::Degree(e) => {
            find_free_var(e)
        }
        Expr::Binary(_, l, r) | Expr::Rule(l, r) | Expr::ReplaceAll(l, r) => {
            find_free_var(l).or_else(|| find_free_var(r))
        }
        Expr::Ternary {
            cond,
            then_br,
            else_br,
        } => find_free_var(cond)
            .or_else(|| find_free_var(then_br))
            .or_else(|| find_free_var(else_br)),
        Expr::Call { args, .. } | Expr::List(args) => args.iter().find_map(find_free_var),
        Expr::Index { target, index, .. } => find_free_var(target).or_else(|| find_free_var(index)),
    }
}

/// Expands products and small positive integer powers over sums/differences,
/// then collects like additive terms cleanly.
pub fn expand_expr(expr: &Expr) -> Expr {
    let raw = expand_raw(expr, 0);
    collect_like_terms(simplify_expr(raw))
}

fn expand_raw(expr: &Expr, depth: u8) -> Expr {
    if depth > 24 {
        return expr.clone();
    }
    match expr {
        Expr::Unary(UnaryOp::Pos, e) => expand_raw(e, depth + 1),
        Expr::Unary(UnaryOp::Neg, e) => {
            let inner = expand_raw(e, depth + 1);
            negate_sum(inner)
        }
        Expr::Unary(op, e) => Expr::Unary(*op, Box::new(expand_raw(e, depth + 1))),
        Expr::Binary(BinOp::Add, l, r) => bin(
            BinOp::Add,
            expand_raw(l, depth + 1),
            expand_raw(r, depth + 1),
        ),
        Expr::Binary(BinOp::Sub, l, r) => bin(
            BinOp::Add,
            expand_raw(l, depth + 1),
            negate_sum(expand_raw(r, depth + 1)),
        ),
        Expr::Binary(BinOp::Mul, l, r) => {
            let el = expand_raw(l, depth + 1);
            let er = expand_raw(r, depth + 1);
            distribute_mul(el, er)
        }
        Expr::Binary(BinOp::Div, l, r) => {
            let el = expand_raw(l, depth + 1);
            let er = expand_raw(r, depth + 1);
            // Distribute sum numerator over constant/monomial denominator
            if matches!(el, Expr::Binary(BinOp::Add | BinOp::Sub, _, _)) {
                let mut terms = Vec::new();
                flatten_sum(&el, &mut terms);
                let divided: Vec<Expr> = terms
                    .into_iter()
                    .map(|t| simplify_expr(bin(BinOp::Div, t, er.clone())))
                    .collect();
                sum_all(divided)
            } else {
                bin(BinOp::Div, el, er)
            }
        }
        Expr::Binary(BinOp::Pow, b, e) => {
            let eb = expand_raw(b, depth + 1);
            let ee = simplify_expr(expand_raw(e, depth + 1));
            if let Expr::Num(n) = ee {
                if let Ok(k) = n.as_u32() {
                    if k == 0 {
                        return Expr::Num(Num::ONE);
                    }
                    if k == 1 {
                        return eb;
                    }
                    if k <= 12 {
                        let mut acc = eb.clone();
                        for _ in 1..k {
                            acc = collect_like_terms(simplify_expr(distribute_mul(acc, eb.clone())));
                        }
                        return acc;
                    }
                }
            }
            bin(BinOp::Pow, eb, ee)
        }
        Expr::Call {
            name,
            args,
            bracket,
        } => {
            if !*bracket && args.len() == 1 && !is_known_call_name(name) {
                let prod = bin(BinOp::Mul, Expr::Ident(name.clone()), args[0].clone());
                return expand_raw(&prod, depth + 1);
            }
            Expr::Call {
                name: name.clone(),
                args: args.iter().map(|a| expand_raw(a, depth + 1)).collect(),
                bracket: *bracket,
            }
        }
        other => other.clone(),
    }
}

fn is_known_call_name(name: &str) -> bool {
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "csc"
            | "sec"
            | "cot"
            | "asin"
            | "acos"
            | "atan"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "asinh"
            | "acosh"
            | "atanh"
            | "arcsinh"
            | "arccosh"
            | "arctanh"
            | "exp"
            | "ln"
            | "log"
            | "log2"
            | "log10"
            | "sqrt"
            | "cbrt"
            | "abs"
            | "sign"
            | "erf"
            | "erfc"
            | "gamma"
            | "sinc"
            | "unitstep"
            | "heavisidetheta"
            | "diracdelta"
    )
}

fn negate_sum(e: Expr) -> Expr {
    let mut terms = Vec::new();
    flatten_sum(&e, &mut terms);
    let negated: Vec<Expr> = terms
        .into_iter()
        .map(|t| simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(t))))
        .collect();
    sum_all(negated)
}

fn distribute_mul(l: Expr, r: Expr) -> Expr {
    let mut lt = Vec::new();
    let mut rt = Vec::new();
    flatten_sum(&l, &mut lt);
    flatten_sum(&r, &mut rt);
    let mut out = Vec::with_capacity(lt.len() * rt.len());
    for a in &lt {
        for b in &rt {
            out.push(combine_monomial_mul(a, b));
        }
    }
    sum_all(out)
}

fn flatten_sum(e: &Expr, out: &mut Vec<Expr>) {
    match e {
        Expr::Binary(BinOp::Add, l, r) => {
            flatten_sum(l, out);
            flatten_sum(r, out);
        }
        Expr::Binary(BinOp::Sub, l, r) => {
            flatten_sum(l, out);
            let mut rterms = Vec::new();
            flatten_sum(r, &mut rterms);
            for t in rterms {
                out.push(simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(t))));
            }
        }
        other => out.push(other.clone()),
    }
}

fn sum_all(terms: Vec<Expr>) -> Expr {
    let mut it = terms.into_iter();
    let Some(first) = it.next() else {
        return Expr::Num(Num::ZERO);
    };
    it.fold(first, |acc, t| simplify_expr(bin(BinOp::Add, acc, t)))
}

/// Splits a multiplicative term into `(numeric_coeff, sorted_symbolic_factors)` where
/// identical symbolic bases combine their integer exponents (`x * x -> x^2`).
fn split_monomial(expr: &Expr) -> (Num, Vec<(String, i64, Expr)>) {
    let mut coeff = Num::ONE;
    let mut raw_factors: Vec<Expr> = Vec::new();
    collect_term_factors(expr, &mut coeff, &mut raw_factors);

    // Group identical bases with integer exponents
    let mut grouped: Vec<(String, i64, Expr)> = Vec::new();
    for f in raw_factors {
        let (base, pow) = match f {
            Expr::Binary(BinOp::Pow, b, e) => {
                if let Expr::Num(n) = *e {
                    if let Ok(k) = n.as_i64() {
                        (*b, k)
                    } else {
                        (bin(BinOp::Pow, *b, Expr::Num(n)), 1)
                    }
                } else {
                    (bin(BinOp::Pow, *b, *e), 1)
                }
            }
            other => (other, 1),
        };
        let key = format_expr(&base);
        if let Some(slot) = grouped.iter_mut().find(|g| g.0 == key) {
            slot.1 += pow;
        } else {
            grouped.push((key, pow, base));
        }
    }
    grouped.retain(|g| g.1 != 0);
    grouped.sort_by(|a, b| a.0.cmp(&b.0));
    (coeff, grouped)
}

fn collect_term_factors(expr: &Expr, coeff: &mut Num, out: &mut Vec<Expr>) {
    match expr {
        Expr::Num(n) => {
            if let Ok(c) = coeff.mul(*n) {
                *coeff = c;
            }
        }
        Expr::Unary(UnaryOp::Pos, e) => collect_term_factors(e, coeff, out),
        Expr::Unary(UnaryOp::Neg, e) => {
            *coeff = coeff.neg();
            collect_term_factors(e, coeff, out);
        }
        Expr::Binary(BinOp::Mul, l, r) => {
            collect_term_factors(l, coeff, out);
            collect_term_factors(r, coeff, out);
        }
        Expr::Binary(BinOp::Div, l, r) => {
            if let Expr::Num(d) = r.as_ref() {
                if !d.is_zero() {
                    if let Ok(c) = coeff.div(*d) {
                        *coeff = c;
                        collect_term_factors(l, coeff, out);
                        return;
                    }
                }
            }
            out.push(expr.clone());
        }
        other => out.push(other.clone()),
    }
}

fn rebuild_monomial(coeff: Num, factors: &[(String, i64, Expr)]) -> Expr {
    if coeff.is_zero() {
        return Expr::Num(Num::ZERO);
    }
    if factors.is_empty() {
        return Expr::Num(coeff);
    }
    let mut parts: Vec<Expr> = Vec::with_capacity(factors.len());
    for (_, pow, base) in factors {
        if *pow == 1 {
            parts.push(base.clone());
        } else {
            parts.push(bin(BinOp::Pow, base.clone(), Expr::Num(Num::from_i64(*pow))));
        }
    }
    let sym = parts
        .into_iter()
        .reduce(|a, b| bin(BinOp::Mul, a, b))
        .unwrap_or(Expr::Num(Num::ONE));
    simplify_expr(bin(BinOp::Mul, Expr::Num(coeff), sym))
}

fn combine_monomial_mul(a: &Expr, b: &Expr) -> Expr {
    let prod = bin(BinOp::Mul, a.clone(), b.clone());
    let (c, facs) = split_monomial(&prod);
    rebuild_monomial(c, &facs)
}

type MonomialFactor = (String, i64, Expr);
type MonomialBucket = (String, i64, Num, Vec<MonomialFactor>);

/// Collects like additive terms (`2x + 3x -> 5x`, `sin(x)^2 + cos(x)^2 -> 1`, etc.)
/// and orders polynomial terms cleanly from highest degree to constant.
fn collect_like_terms(expr: Expr) -> Expr {
    if !matches!(expr, Expr::Binary(BinOp::Add | BinOp::Sub, _, _)) {
        return expr;
    }
    let mut terms = Vec::new();
    flatten_sum(&expr, &mut terms);

    // Accumulate by canonical monomial signature
    let mut buckets: Vec<MonomialBucket> = Vec::new();
    for t in terms {
        let (c, facs) = split_monomial(&t);
        if c.is_zero() {
            continue;
        }
        let sig = facs
            .iter()
            .map(|(k, p, _)| format!("{k}^{p}"))
            .collect::<Vec<_>>()
            .join("*");
        let total_deg: i64 = facs.iter().map(|(_, p, _)| *p).sum();
        if let Some(slot) = buckets.iter_mut().find(|b| b.0 == sig) {
            if let Ok(sum) = slot.2.add(c) {
                slot.2 = sum;
                continue;
            }
        }
        buckets.push((sig, total_deg, c, facs));
    }

    // Apply fundamental Pythagorean trig/hyperbolic identities among buckets:
    //   c*sin(u)^2 + c*cos(u)^2 -> c
    //   c*cosh(u)^2 - c*sinh(u)^2 -> c
    apply_pythagorean_identities(&mut buckets);

    buckets.retain(|b| !b.2.is_zero());
    // Sort: higher total degree first, then alphabetically by signature
    buckets.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    if buckets.is_empty() {
        return Expr::Num(Num::ZERO);
    }

    let rebuilt: Vec<Expr> = buckets
        .into_iter()
        .map(|(_, _, c, facs)| rebuild_monomial(c, &facs))
        .collect();
    sum_all(rebuilt)
}

fn apply_pythagorean_identities(buckets: &mut Vec<MonomialBucket>) {
    let mut const_delta = Num::ZERO;
    let n = buckets.len();
    for i in 0..n {
        if buckets[i].2.is_zero() || buckets[i].3.len() != 1 || buckets[i].3[0].1 != 2 {
            continue;
        }
        let (fname_i, arg_i) = match &buckets[i].3[0].2 {
            Expr::Call { name, args, .. } if args.len() == 1 => {
                (name.as_str(), format_expr(&args[0]))
            }
            _ => continue,
        };
        let partner = match fname_i {
            "sin" => ("cos", true),
            "cosh" => ("sinh", false),
            _ => continue,
        };
        for j in 0..n {
            if i == j || buckets[j].2.is_zero() || buckets[j].3.len() != 1 || buckets[j].3[0].1 != 2
            {
                continue;
            }
            let matched = matches!(
                &buckets[j].3[0].2,
                Expr::Call { name, args, .. }
                if args.len() == 1 && name == partner.0 && format_expr(&args[0]) == arg_i
            );
            if !matched {
                continue;
            }
            let ci = buckets[i].2;
            let cj = buckets[j].2;
            let ok = if partner.1 {
                ci.eq_num(cj)
            } else {
                ci.eq_num(cj.neg())
            };
            if ok {
                if let Ok(d) = const_delta.add(ci) {
                    const_delta = d;
                    buckets[i].2 = Num::ZERO;
                    buckets[j].2 = Num::ZERO;
                }
                break;
            }
        }
    }
    if !const_delta.is_zero() {
        if let Some(slot) = buckets.iter_mut().find(|b| b.3.is_empty()) {
            if let Ok(sum) = slot.2.add(const_delta) {
                slot.2 = sum;
            }
        } else {
            buckets.push((String::new(), 0, const_delta, Vec::new()));
        }
    }
}

/// Enhanced Wolfram-style `Simplify[expr]`:
/// applies log/exp/trig parity rules, Pythagorean identities, like-term collection,
/// and rational polynomial GCD cancellation.
pub fn simplify_full_expr(expr: Expr, env: &mut Env) -> Expr {
    let pass1 = simplify_identities(simplify_expr(expr));
    let pass2 = collect_like_terms(simplify_expr(pass1));

    // If it's a ratio of univariate polynomials P(x) / Q(x), try exact polynomial division
    if let Expr::Binary(BinOp::Div, ref num_e, ref den_e) = pass2 {
        if let Some(var) = find_free_var(&pass2) {
            if let (Some(p), Some(q)) = (
                extract_poly_coeffs(&expand_expr(num_e), &var, env),
                extract_poly_coeffs(&expand_expr(den_e), &var, env),
            ) {
                if let Some((quot, rem)) = poly_divmod(&p, &q) {
                    if rem.iter().all(|c| c.is_zero()) {
                        return build_poly_expr(&quot, &var);
                    }
                }
            }
        }
    }

    // If expanding makes the expression strictly shorter (e.g. (x+1)^2 - x^2 - 2x -> 1), keep it
    let expanded = collect_like_terms(simplify_identities(expand_expr(&pass2)));
    if format_expr(&expanded).len() <= format_expr(&pass2).len() {
        expanded
    } else {
        pass2
    }
}

fn simplify_identities(expr: Expr) -> Expr {
    match expr {
        Expr::Unary(op, e) => simplify_expr(Expr::Unary(op, Box::new(simplify_identities(*e)))),
        Expr::Binary(op, l, r) => {
            let ls = simplify_identities(*l);
            let rs = simplify_identities(*r);
            // e^(ln(u)) -> u
            if op == BinOp::Pow && matches!(&ls, Expr::Ident(s) if s == "e") {
                if let Expr::Call { name, args, .. } = &rs {
                    if matches!(name.as_str(), "ln" | "log") && args.len() == 1 {
                        return args[0].clone();
                    }
                }
            }
            simplify_expr(bin(op, ls, rs))
        }
        Expr::Call {
            name,
            args,
            bracket,
        } => {
            let sargs: Vec<Expr> = args.into_iter().map(simplify_identities).collect();
            if sargs.len() == 1 {
                let u = &sargs[0];
                match name.as_str() {
                    "ln" | "log" => {
                        if let Expr::Call {
                            name: n2,
                            args: a2,
                            ..
                        } = u
                        {
                            if n2 == "exp" && a2.len() == 1 {
                                return a2[0].clone();
                            }
                        }
                        if let Expr::Binary(BinOp::Pow, b, e) = u {
                            if matches!(b.as_ref(), Expr::Ident(s) if s == "e") {
                                return *e.clone();
                            }
                        }
                        if matches!(u, Expr::Ident(s) if s == "e") {
                            return Expr::Num(Num::ONE);
                        }
                        if is_one(u) {
                            return Expr::Num(Num::ZERO);
                        }
                    }
                    "exp" => {
                        if let Expr::Call {
                            name: n2,
                            args: a2,
                            ..
                        } = u
                        {
                            if matches!(n2.as_str(), "ln" | "log") && a2.len() == 1 {
                                return a2[0].clone();
                            }
                        }
                        if is_zero(u) {
                            return Expr::Num(Num::ONE);
                        }
                    }
                    "sin" | "tan" | "sinh" | "tanh" => {
                        if let Expr::Unary(UnaryOp::Neg, inner) = u {
                            return simplify_expr(Expr::Unary(
                                UnaryOp::Neg,
                                Box::new(call1(&name, *inner.clone())),
                            ));
                        }
                        if is_zero(u) {
                            return Expr::Num(Num::ZERO);
                        }
                    }
                    "cos" | "cosh" => {
                        if let Expr::Unary(UnaryOp::Neg, inner) = u {
                            return call1(&name, *inner.clone());
                        }
                        if is_zero(u) {
                            return Expr::Num(Num::ONE);
                        }
                    }
                    _ => {}
                }
            }
            Expr::Call {
                name,
                args: sargs,
                bracket,
            }
        }
        other => other,
    }
}

// =========================================================================
// Arbitrary-Degree Exact Univariate Polynomial Toolkit (over exact `Num`)
// =========================================================================

const MAX_POLY_DEG: usize = 24;

/// Extracts exact polynomial coefficients `[c0, c1, ..., cd]` in `var` (degree <= 24).
pub fn extract_poly_coeffs(expr: &Expr, var: &str, env: &mut Env) -> Option<Vec<Num>> {
    if !contains_var(expr, var) {
        let c = eval_expr(expr, env).ok()?.as_num().ok()?;
        return Some(vec![c]);
    }
    match expr {
        Expr::Ident(s) if s == var => Some(vec![Num::ZERO, Num::ONE]),
        Expr::Unary(UnaryOp::Pos, e) => extract_poly_coeffs(e, var, env),
        Expr::Unary(UnaryOp::Neg, e) => {
            let mut p = extract_poly_coeffs(e, var, env)?;
            for c in &mut p {
                *c = c.neg();
            }
            Some(trim_poly(p))
        }
        Expr::Binary(BinOp::Add, l, r) => {
            let a = extract_poly_coeffs(l, var, env)?;
            let b = extract_poly_coeffs(r, var, env)?;
            poly_add(&a, &b)
        }
        Expr::Binary(BinOp::Sub, l, r) => {
            let a = extract_poly_coeffs(l, var, env)?;
            let b = extract_poly_coeffs(r, var, env)?;
            let neg_b: Vec<Num> = b.into_iter().map(Num::neg).collect();
            poly_add(&a, &neg_b)
        }
        Expr::Binary(BinOp::Mul, l, r) => {
            let a = extract_poly_coeffs(l, var, env)?;
            let b = extract_poly_coeffs(r, var, env)?;
            poly_mul(&a, &b)
        }
        Expr::Binary(BinOp::Div, l, r) => {
            if contains_var(r, var) {
                return None;
            }
            let mut a = extract_poly_coeffs(l, var, env)?;
            let d = eval_expr(r, env).ok()?.as_num().ok()?;
            if d.is_zero() {
                return None;
            }
            for c in &mut a {
                *c = c.div(d).ok()?;
            }
            Some(trim_poly(a))
        }
        Expr::Binary(BinOp::Pow, l, r) => {
            if contains_var(r, var) {
                return None;
            }
            let exp = eval_expr(r, env).ok()?.as_num().ok()?.as_u32().ok()? as usize;
            if exp > MAX_POLY_DEG {
                return None;
            }
            let base = extract_poly_coeffs(l, var, env)?;
            let mut acc = vec![Num::ONE];
            for _ in 0..exp {
                acc = poly_mul(&acc, &base)?;
            }
            Some(acc)
        }
        Expr::Call {
            name,
            args,
            bracket,
        } if name == var && !*bracket && args.len() == 1 => {
            let rhs = extract_poly_coeffs(&args[0], var, env)?;
            poly_mul(&[Num::ZERO, Num::ONE], &rhs)
        }
        _ => None,
    }
}

fn trim_poly(mut p: Vec<Num>) -> Vec<Num> {
    while p.len() > 1 && p.last().is_some_and(|c| c.is_zero()) {
        p.pop();
    }
    if p.is_empty() {
        p.push(Num::ZERO);
    }
    p
}

fn poly_add(a: &[Num], b: &[Num]) -> Option<Vec<Num>> {
    let n = a.len().max(b.len());
    let mut out = vec![Num::ZERO; n];
    for (i, slot) in out.iter_mut().enumerate() {
        let av = a.get(i).copied().unwrap_or(Num::ZERO);
        let bv = b.get(i).copied().unwrap_or(Num::ZERO);
        *slot = av.add(bv).ok()?;
    }
    Some(trim_poly(out))
}

fn poly_mul(a: &[Num], b: &[Num]) -> Option<Vec<Num>> {
    let deg = a.len() + b.len() - 2;
    if deg > MAX_POLY_DEG {
        return None;
    }
    let mut out = vec![Num::ZERO; deg + 1];
    for (i, &ai) in a.iter().enumerate() {
        if ai.is_zero() {
            continue;
        }
        for (j, &bj) in b.iter().enumerate() {
            if bj.is_zero() {
                continue;
            }
            out[i + j] = out[i + j].add(ai.mul(bj).ok()?).ok()?;
        }
    }
    Some(trim_poly(out))
}

fn poly_divmod(num: &[Num], den: &[Num]) -> Option<(Vec<Num>, Vec<Num>)> {
    let mut rem = trim_poly(num.to_vec());
    let d = trim_poly(den.to_vec());
    let d_deg = d.len() - 1;
    let d_lead = d[d_deg];
    if d_lead.is_zero() {
        return None;
    }
    if rem.len() < d.len() {
        return Some((vec![Num::ZERO], rem));
    }
    let mut quot = vec![Num::ZERO; rem.len() - d_deg];
    for k in (d_deg..rem.len()).rev() {
        let qk = rem[k].div(d_lead).ok()?;
        quot[k - d_deg] = qk;
        if !qk.is_zero() {
            for j in 0..=d_deg {
                rem[k - d_deg + j] = rem[k - d_deg + j].sub(qk.mul(d[j]).ok()?).ok()?;
            }
        }
    }
    Some((trim_poly(quot), trim_poly(rem)))
}

fn poly_eval_num(p: &[Num], x: Num) -> Option<Num> {
    let mut acc = Num::ZERO;
    for &c in p.iter().rev() {
        acc = acc.mul(x).ok()?.add(c).ok()?;
    }
    Some(acc)
}

fn poly_synthetic_div(p: &[Num], r: Num) -> Option<Vec<Num>> {
    if p.len() <= 1 {
        return None;
    }
    let deg = p.len() - 1;
    let mut q = vec![Num::ZERO; deg];
    q[deg - 1] = p[deg];
    for i in (0..deg - 1).rev() {
        q[i] = p[i + 1].add(q[i + 1].mul(r).ok()?).ok()?;
    }
    Some(trim_poly(q))
}

/// Finds all distinct rational roots of a polynomial (including 0) via the Rational Root Theorem.
pub fn find_rational_roots(coeffs: &[Num]) -> Vec<Num> {
    let (roots_with_mult, _) = factor_out_rational_roots(coeffs);
    let mut unique = Vec::new();
    for r in roots_with_mult {
        if !unique.iter().any(|&u: &Num| u.eq_num(r)) {
            unique.push(r);
        }
    }
    unique
}

/// Extracts all rational roots (with multiplicity) and returns `(roots, remaining_poly)`.
pub fn factor_out_rational_roots(coeffs: &[Num]) -> (Vec<Num>, Vec<Num>) {
    let mut p = trim_poly(coeffs.to_vec());
    let mut roots = Vec::new();

    // Factor out x = 0 roots first
    while p.len() > 1 && p[0].is_zero() {
        roots.push(Num::ZERO);
        p.remove(0);
    }

    loop {
        if p.len() <= 1 {
            break;
        }
        // Clear denominators to integer coefficients (if small enough for i64 divisor scan)
        let Some(int_p) = clear_denominators_i64(&p) else {
            break;
        };
        let a0 = int_p[0].unsigned_abs();
        let an = int_p[int_p.len() - 1].unsigned_abs();
        if a0 == 0 || an == 0 || a0 > 1_000_000 || an > 1_000_000 {
            break;
        }
        let p_divs = small_divisors(a0);
        let q_divs = small_divisors(an);
        let mut found: Option<Num> = None;
        'outer: for &pd in &p_divs {
            for &qd in &q_divs {
                if gcd_u64(pd, qd) != 1 {
                    continue;
                }
                for sign in [1_i64, -1_i64] {
                    let cand = if qd == 1 {
                        Num::from_i64(sign * pd as i64)
                    } else if let Ok(r) = Num::from_i64(sign * pd as i64).div(Num::from_i64(qd as i64)) {
                        r
                    } else {
                        continue;
                    };
                    if poly_eval_num(&p, cand).is_some_and(|v| v.is_zero()) {
                        found = Some(cand);
                        break 'outer;
                    }
                }
            }
        }
        let Some(r) = found else {
            break;
        };
        roots.push(r);
        if let Some(deflated) = poly_synthetic_div(&p, r) {
            p = deflated;
        } else {
            break;
        }
    }
    (roots, p)
}

fn clear_denominators_i64(p: &[Num]) -> Option<Vec<i64>> {
    let mut lcm_d: u64 = 1;
    for &c in p {
        match c {
            Num::Int(_) => {}
            Num::Rat(_, den) => {
                let d = den.to_u64()?;
                lcm_d = lcm_d.checked_div(gcd_u64(lcm_d, d))?.checked_mul(d)?;
                if lcm_d > 1_000_000 {
                    return None;
                }
            }
            Num::Float(_) => return None,
        }
    }
    let scale = Num::from_i64(lcm_d as i64);
    let mut out = Vec::with_capacity(p.len());
    for &c in p {
        let v = c.mul(scale).ok()?.as_i64().ok()?;
        out.push(v);
    }
    Some(out)
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn small_divisors(n: u64) -> Vec<u64> {
    let mut divs = Vec::new();
    let mut d = 1;
    while d * d <= n {
        if n.is_multiple_of(d) {
            divs.push(d);
            if d != n / d {
                divs.push(n / d);
            }
        }
        d += 1;
    }
    divs.sort_unstable();
    divs
}

/// Builds a clean AST from polynomial coefficients `[c0, c1, ..., cd]` in descending order.
pub fn build_poly_expr(coeffs: &[Num], var: &str) -> Expr {
    let mut acc: Option<Expr> = None;
    for (deg, &c) in coeffs.iter().enumerate().rev() {
        if c.is_zero() {
            continue;
        }
        let term = if deg == 0 {
            Expr::Num(c)
        } else if deg == 1 {
            simplify_expr(bin(BinOp::Mul, Expr::Num(c), Expr::Ident(var.to_string())))
        } else {
            simplify_expr(bin(
                BinOp::Mul,
                Expr::Num(c),
                bin(
                    BinOp::Pow,
                    Expr::Ident(var.to_string()),
                    Expr::Num(Num::from_i64(deg as i64)),
                ),
            ))
        };
        acc = Some(match acc {
            None => term,
            Some(prev) => simplify_expr(bin(BinOp::Add, prev, term)),
        });
    }
    acc.unwrap_or(Expr::Num(Num::ZERO))
}

/// Factors a univariate polynomial over the rationals (e.g. `x^3 - 1 -> (x - 1) * (x^2 + x + 1)`).
pub fn factor_poly_expr(expr: &Expr, var: &str, env: &mut Env) -> Option<Expr> {
    let coeffs = extract_poly_coeffs(&expand_expr(expr), var, env)?;
    let deg = coeffs.len() - 1;
    if deg == 0 {
        return Some(Expr::Num(coeffs[0]));
    }
    let lead = coeffs[deg];
    if lead.is_zero() {
        return None;
    }
    let monic: Vec<Num> = coeffs
        .iter()
        .map(|c| c.div(lead).ok())
        .collect::<Option<Vec<_>>>()?;

    let (mut roots, rem) = factor_out_rational_roots(&monic);
    roots.sort_by(|a, b| a.cmp_num(*b));

    let mut factors: Vec<Expr> = Vec::new();
    let mut overall_lead = lead;

    // Group repeated roots into `(q*x - p)^mult` with integer coefficients when rational
    let mut i = 0;
    while i < roots.len() {
        let r = roots[i];
        let mut mult = 1_i64;
        while i + (mult as usize) < roots.len() && roots[i + (mult as usize)].eq_num(r) {
            mult += 1;
        }
        i += mult as usize;
        let lin = match r {
            Num::Rat(r_num, r_den) => {
                // (x - p/q) -> (q*x - p) / q
                let q = Num::Int(I512::from_u512(r_den));
                let p = Num::Int(r_num);
                for _ in 0..mult {
                    overall_lead = overall_lead.div(q).ok()?;
                }
                build_poly_expr(&[p.neg(), q], var)
            }
            _ => build_poly_expr(&[r.neg(), Num::ONE], var),
        };
        if mult == 1 {
            factors.push(lin);
        } else {
            factors.push(bin(BinOp::Pow, lin, Expr::Num(Num::from_i64(mult))));
        }
    }

    // Remaining nonlinear irreducible factor (if degree >= 1)
    if rem.len() > 1 {
        // Check clean biquadratic difference of squares: x^4 - a^2 -> (x^2 - a)(x^2 + a)
        if rem.len() == 5
            && rem[1].is_zero()
            && rem[2].is_zero()
            && rem[3].is_zero()
            && rem[0].is_neg()
        {
            if let Ok(sq) = rem[0].neg().sqrt() {
                if !matches!(sq, Num::Float(_)) {
                    factors.push(build_poly_expr(&[sq.neg(), Num::ZERO, Num::ONE], var));
                    factors.push(build_poly_expr(&[sq, Num::ZERO, Num::ONE], var));
                } else {
                    factors.push(build_poly_expr(&rem, var));
                }
            } else {
                factors.push(build_poly_expr(&rem, var));
            }
        } else {
            factors.push(build_poly_expr(&rem, var));
        }
    }

    if factors.is_empty() {
        return Some(Expr::Num(overall_lead));
    }

    let mut prod = factors
        .into_iter()
        .reduce(|a, b| bin(BinOp::Mul, a, b))
        .unwrap();
    if !overall_lead.eq_num(Num::ONE) {
        prod = simplify_expr(bin(BinOp::Mul, Expr::Num(overall_lead), prod));
    }
    Some(prod)
}

/// Symbolic indefinite integration `Integrate[expr, var]` (without arbitrary constant `+ C`,
/// matching Wolfram Alpha's `Integrate[f, x]` convention).
pub fn indefinite_integrate(expr: &Expr, var: &str) -> Option<Expr> {
    let e = simplify_expr(expand_expr(expr));
    let res = integ_inner(&e, var)?;
    Some(simplify_expr(res))
}

fn integ_inner(expr: &Expr, var: &str) -> Option<Expr> {
    let x = Expr::Ident(var.to_string());
    if !contains_var(expr, var) {
        return Some(bin(BinOp::Mul, expr.clone(), x));
    }
    match expr {
        Expr::Ident(v) if v == var => Some(bin(
            BinOp::Div,
            bin(BinOp::Pow, x, Expr::Num(Num::from_i64(2))),
            Expr::Num(Num::from_i64(2)),
        )),
        Expr::Unary(UnaryOp::Pos, e) => integ_inner(e, var),
        Expr::Unary(UnaryOp::Neg, e) => {
            Some(Expr::Unary(UnaryOp::Neg, Box::new(integ_inner(e, var)?)))
        }
        Expr::Binary(BinOp::Add, l, r) => {
            Some(bin(BinOp::Add, integ_inner(l, var)?, integ_inner(r, var)?))
        }
        Expr::Binary(BinOp::Sub, l, r) => {
            Some(bin(BinOp::Sub, integ_inner(l, var)?, integ_inner(r, var)?))
        }
        Expr::Binary(BinOp::Mul, l, r) if !contains_var(l, var) => {
            Some(bin(BinOp::Mul, l.as_ref().clone(), integ_inner(r, var)?))
        }
        Expr::Binary(BinOp::Mul, l, r) if !contains_var(r, var) => {
            Some(bin(BinOp::Mul, r.as_ref().clone(), integ_inner(l, var)?))
        }
        Expr::Binary(BinOp::Div, l, r) => {
            if !contains_var(r, var) {
                return Some(bin(BinOp::Div, integ_inner(l, var)?, r.as_ref().clone()));
            }
            if !contains_var(l, var) {
                // c / x -> c * ln(x)
                if matches!(r.as_ref(), Expr::Ident(v) if v == var) {
                    return Some(bin(BinOp::Mul, l.as_ref().clone(), call1("ln", x)));
                }
                // c / (a*x + b) -> (c / a) * ln(a*x + b)
                if let Some((a, _b)) = extract_linear_simple(r, var) {
                    if !is_zero(&a) {
                        return Some(bin(
                            BinOp::Mul,
                            bin(BinOp::Div, l.as_ref().clone(), a),
                            call1("ln", r.as_ref().clone()),
                        ));
                    }
                }
                // c / x^n -> c * x^(1-n) / (1-n)
                if let Expr::Binary(BinOp::Pow, b, e) = r.as_ref() {
                    if matches!(b.as_ref(), Expr::Ident(v) if v == var) && !contains_var(e, var) {
                        let neg_e = simplify_expr(Expr::Unary(UnaryOp::Neg, e.clone()));
                        let pow_expr = bin(BinOp::Pow, x, neg_e);
                        return Some(bin(
                            BinOp::Mul,
                            l.as_ref().clone(),
                            integ_inner(&pow_expr, var)?,
                        ));
                    }
                }
                // c / (1 + x^2) or c / (a^2 + x^2) -> c * atan(x/a) / a
                if let Expr::Binary(BinOp::Add, p1, p2) = r.as_ref() {
                    let (const_part, x2_part) = if !contains_var(p1, var) {
                        (p1.as_ref(), p2.as_ref())
                    } else if !contains_var(p2, var) {
                        (p2.as_ref(), p1.as_ref())
                    } else {
                        return None;
                    };
                    if matches!(
                        x2_part,
                        Expr::Binary(BinOp::Pow, b, e)
                        if matches!(b.as_ref(), Expr::Ident(v) if v == var)
                            && matches!(e.as_ref(), Expr::Num(n) if n.eq_num(Num::from_i64(2)))
                    ) {
                        if let Expr::Num(a2) = const_part {
                            if !a2.is_neg() && !a2.is_zero() {
                                if let Ok(a) = a2.sqrt() {
                                    let arg = simplify_expr(bin(BinOp::Div, x, Expr::Num(a)));
                                    return Some(bin(
                                        BinOp::Div,
                                        bin(BinOp::Mul, l.as_ref().clone(), call1("atan", arg)),
                                        Expr::Num(a),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            None
        }
        Expr::Binary(BinOp::Pow, b, e) => {
            // x^p -> x^(p+1)/(p+1) (or ln(x) for p == -1)
            if matches!(b.as_ref(), Expr::Ident(v) if v == var) && !contains_var(e, var) {
                if is_neg_one(e) {
                    return Some(call1("ln", x));
                }
                let p1 = simplify_expr(bin(BinOp::Add, e.as_ref().clone(), Expr::Num(Num::ONE)));
                return Some(bin(BinOp::Div, bin(BinOp::Pow, x, p1.clone()), p1));
            }
            // e^(a*x + b) -> e^(a*x + b) / a
            if matches!(b.as_ref(), Expr::Ident(v) if v == "e") {
                if let Some((a, _)) = extract_linear_simple(e, var) {
                    if !is_zero(&a) {
                        return Some(bin(BinOp::Div, expr.clone(), a));
                    }
                }
            }
            // c^x -> c^x / ln(c)
            if !contains_var(b, var) {
                if let Some((a, _)) = extract_linear_simple(e, var) {
                    if !is_zero(&a) {
                        return Some(bin(
                            BinOp::Div,
                            expr.clone(),
                            bin(BinOp::Mul, a, call1("ln", b.as_ref().clone())),
                        ));
                    }
                }
            }
            None
        }
        Expr::Call { name, args, .. } if args.len() == 1 => {
            let arg = &args[0];
            let (a, _b) = extract_linear_simple(arg, var)?;
            if is_zero(&a) {
                return None;
            }
            let prim = match name.as_str() {
                "sin" => Expr::Unary(UnaryOp::Neg, Box::new(call1("cos", arg.clone()))),
                "cos" => call1("sin", arg.clone()),
                "sinh" => call1("cosh", arg.clone()),
                "cosh" => call1("sinh", arg.clone()),
                "exp" => call1("exp", arg.clone()),
                "ln" | "log" if matches!(arg, Expr::Ident(v) if v == var) => {
                    // ∫ ln(x) dx = x ln(x) - x
                    return Some(bin(
                        BinOp::Sub,
                        bin(BinOp::Mul, x.clone(), call1("ln", x.clone())),
                        x,
                    ));
                }
                "sqrt" => {
                    // ∫ sqrt(ax + b) dx = (2/3) * (ax + b)^(3/2) / a
                    let three_halves = Num::from_i64(3).div(Num::from_i64(2)).ok()?;
                    let two_thirds = Num::from_i64(2).div(Num::from_i64(3)).ok()?;
                    bin(
                        BinOp::Mul,
                        Expr::Num(two_thirds),
                        bin(BinOp::Pow, arg.clone(), Expr::Num(three_halves)),
                    )
                }
                _ => return None,
            };
            Some(bin(BinOp::Div, prim, a))
        }
        _ => None,
    }
}

fn extract_linear_simple(expr: &Expr, var: &str) -> Option<(Expr, Expr)> {
    if !contains_var(expr, var) {
        return Some((Expr::Num(Num::ZERO), expr.clone()));
    }
    match expr {
        Expr::Ident(v) if v == var => Some((Expr::Num(Num::ONE), Expr::Num(Num::ZERO))),
        Expr::Unary(UnaryOp::Pos, e) => extract_linear_simple(e, var),
        Expr::Unary(UnaryOp::Neg, e) => {
            let (a, b) = extract_linear_simple(e, var)?;
            Some((
                simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(a))),
                simplify_expr(Expr::Unary(UnaryOp::Neg, Box::new(b))),
            ))
        }
        Expr::Binary(BinOp::Add, l, r) => {
            let (a1, b1) = extract_linear_simple(l, var)?;
            let (a2, b2) = extract_linear_simple(r, var)?;
            Some((
                simplify_expr(bin(BinOp::Add, a1, a2)),
                simplify_expr(bin(BinOp::Add, b1, b2)),
            ))
        }
        Expr::Binary(BinOp::Sub, l, r) => {
            let (a1, b1) = extract_linear_simple(l, var)?;
            let (a2, b2) = extract_linear_simple(r, var)?;
            Some((
                simplify_expr(bin(BinOp::Sub, a1, a2)),
                simplify_expr(bin(BinOp::Sub, b1, b2)),
            ))
        }
        Expr::Binary(BinOp::Mul, l, r) if !contains_var(l, var) => {
            let (a, b) = extract_linear_simple(r, var)?;
            Some((
                simplify_expr(bin(BinOp::Mul, l.as_ref().clone(), a)),
                simplify_expr(bin(BinOp::Mul, l.as_ref().clone(), b)),
            ))
        }
        Expr::Binary(BinOp::Mul, l, r) if !contains_var(r, var) => {
            let (a, b) = extract_linear_simple(l, var)?;
            Some((
                simplify_expr(bin(BinOp::Mul, a, r.as_ref().clone())),
                simplify_expr(bin(BinOp::Mul, b, r.as_ref().clone())),
            ))
        }
        Expr::Binary(BinOp::Div, l, r) if !contains_var(r, var) => {
            let (a, b) = extract_linear_simple(l, var)?;
            Some((
                simplify_expr(bin(BinOp::Div, a, r.as_ref().clone())),
                simplify_expr(bin(BinOp::Div, b, r.as_ref().clone())),
            ))
        }
        _ => None,
    }
}

/// Ensures unused imports don't warn if U512 is only used via I512::from_u512.
const _: fn(U512) -> I512 = I512::from_u512;
