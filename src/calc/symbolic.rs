//! Symbolic differentiation, algebraic simplification, expression formatting,
//! and exact polynomial extraction (degree 1 & 2) for Wolfram-Alpha-style `D` and `Solve`.

use super::num::Num;
use super::parser::{BinOp, Expr, UnaryOp};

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
