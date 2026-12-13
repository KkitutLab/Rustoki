//! Wolfram-Alpha-compatible evaluator powered by exact 512-bit Int/Rat + custom 512-bit F512,
//! symbolic differentiation, exact equation solving, Romberg integration, and 512-bit limits.

use std::cmp::Ordering;
use std::fmt;

use super::extra::{
    detect_infinity_bound, eval_extra_builtin, eval_optimize_1d, integrate_improper_f64,
    is_extra_builtin_fn,
};
use super::float512::{F512, MAX_DISPLAY_DIGITS};
use super::int512::{I512, U512};
use super::num::{MathError, Num, DEFAULT_DEC_DIGITS};
use super::parser::{BinOp, Expr, Stmt, UnaryOp};
use super::plot::sample::{
    build_analyze_func, build_deriv_plot, build_integral_plot, build_parametric_plot,
    build_plot_2d, build_plot_3d, build_polar_plot, build_solve_plot,
};
use super::series::{
    eval_fourier_series, eval_inverse_laplace, eval_laplace_transform, eval_taylor_series,
    FourierKind,
};
use super::symbolic::{
    contains_var, diff_expr, expand_expr, extract_poly_coeffs, extract_quadratic,
    factor_out_rational_roots, factor_poly_expr, find_free_var, format_expr, indefinite_integrate,
    simplify_expr, simplify_full_expr, subst_expr,
};

const MAX_STEPS: usize = 100_000;
const MAX_CALL_DEPTH: usize = 64;
const MAX_LIST_ELEMS: usize = 1024;
const MAX_OUTPUT_LEN: usize = 1900;

#[derive(Clone, Debug)]
pub enum Val {
    Num(Box<Num>),
    Bool(bool),
    List(Vec<Val>),
    Sym(Box<Expr>),
    Str(String),
    Void,
}

impl Val {
    #[inline]
    pub(crate) fn num(n: Num) -> Self {
        Self::Num(Box::new(n))
    }

    pub(crate) fn as_num(&self) -> Result<Num, EvalError> {
        match self {
            Self::Num(n) => Ok(**n),
            Self::Bool(b) => Ok(if *b { Num::ONE } else { Num::ZERO }),
            _ => Err(EvalError::Runtime(
                "숫자 값이 필요한 위치야".into(),
            )),
        }
    }

    fn is_truthy(&self) -> bool {
        match self {
            Self::Num(n) => n.is_truthy(),
            Self::Bool(b) => *b,
            Self::List(a) => !a.is_empty(),
            Self::Str(s) => !s.is_empty(),
            Self::Sym(_) => true,
            Self::Void => false,
        }
    }
}

impl fmt::Display for Val {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Num(n) => fmt::Display::fmt(n, f),
            Self::Bool(b) => f.write_str(if *b { "True" } else { "False" }),
            Self::Str(s) => f.write_str(s),
            Self::Sym(e) => f.write_str(&format_expr(e)),
            Self::List(items) => {
                f.write_str("{")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    fmt::Display::fmt(item, f)?;
                }
                f.write_str("}")
            }
            Self::Void => Ok(()),
        }
    }
}

#[derive(Debug)]
pub enum EvalError {
    NotCalculable,
    Runtime(String),
}

impl From<MathError> for EvalError {
    fn from(e: MathError) -> Self {
        Self::Runtime(e.message().to_string())
    }
}

#[derive(Clone)]
struct UserFun {
    name: String,
    params: Vec<String>,
    body: Expr,
}

pub struct EvalOutput {
    pub text: String,
    pub image: Option<Vec<u8>>,
    pub filename: &'static str,
}

/// Zero-overhead environment (uses small flat Vecs — zero HashMap allocation for pure math).
pub(crate) struct Env {
    pub(crate) vars: Vec<(String, Val)>,
    funs: Vec<UserFun>,
    steps: usize,
    call_depth: usize,
    list_budget: usize,
    pub(crate) render_plots: bool,
    pub(crate) image: Option<(Vec<u8>, &'static str)>,
}

impl Env {
    fn new(render_plots: bool) -> Self {
        Self {
            vars: Vec::new(),
            funs: Vec::new(),
            steps: 0,
            call_depth: 0,
            list_budget: 0,
            render_plots,
            image: None,
        }
    }

    #[inline]
    pub(crate) fn tick(&mut self) -> Result<(), EvalError> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(EvalError::Runtime(
                "실행 단계 한도를 초과했어".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn alloc_list_elems(&mut self, count: usize) -> Result<(), EvalError> {
        self.list_budget = self.list_budget.saturating_add(count);
        if self.list_budget > MAX_LIST_ELEMS {
            return Err(EvalError::Runtime(
                "리스트 크기 한도를 초과했어".into(),
            ));
        }
        Ok(())
    }

    fn get_var(&self, name: &str) -> Option<&Val> {
        for (k, v) in self.vars.iter().rev() {
            if k == name {
                return Some(v);
            }
        }
        None
    }

    fn set_var(&mut self, name: String, val: Val) {
        for (k, v) in self.vars.iter_mut().rev() {
            if k == &name {
                *v = val;
                return;
            }
        }
        self.vars.push((name, val));
    }

    fn push_bind(&mut self, name: String, val: Val) -> usize {
        let mark = self.vars.len();
        self.vars.push((name, val));
        mark
    }

    pub(crate) fn pop_to(&mut self, mark: usize) {
        self.vars.truncate(mark);
    }

    fn get_fun(&self, name: &str) -> Option<UserFun> {
        for f in self.funs.iter().rev() {
            if f.name == name {
                return Some(f.clone());
            }
        }
        None
    }

    fn set_fun(&mut self, fun: UserFun) {
        for f in self.funs.iter_mut() {
            if f.name == fun.name {
                *f = fun;
                return;
            }
        }
        self.funs.push(fun);
    }
}

pub fn eval_program(stmts: &[Stmt]) -> Result<Option<String>, EvalError> {
    Ok(eval_program_inner(stmts, false)?.map(|o| o.text))
}

pub fn eval_program_rich(stmts: &[Stmt]) -> Result<Option<EvalOutput>, EvalError> {
    eval_program_inner(stmts, true)
}

fn eval_program_inner(stmts: &[Stmt], render_plots: bool) -> Result<Option<EvalOutput>, EvalError> {
    let mut env = Env::new(render_plots);
    let mut last = Val::Void;
    for stmt in stmts {
        env.tick()?;
        match stmt {
            Stmt::Assign { name, value } => {
                let v = eval_expr(value, &mut env)?;
                env.set_var(name.clone(), v.clone());
                last = v;
            }
            Stmt::FunDef { name, params, body } => {
                env.set_fun(UserFun {
                    name: name.clone(),
                    params: params.clone(),
                    body: body.clone(),
                });
                last = Val::Void;
            }
            Stmt::Expr(expr) => {
                last = eval_expr(expr, &mut env)?;
            }
        }
    }

    let formatted = match last {
        Val::Void => return Ok(None),
        Val::Num(n) => n.format_wolfram(),
        other => other.to_string(),
    };
    if formatted.len() > MAX_OUTPUT_LEN {
        return Err(EvalError::Runtime(
            "결과 길이가 출력 한도를 초과했어".into(),
        ));
    }
    let (image, filename) = match env.image {
        Some((bytes, name)) => (Some(bytes), name),
        None => (None, "plot.png"),
    };
    Ok(Some(EvalOutput {
        text: formatted,
        image,
        filename,
    }))
}

pub(crate) fn eval_expr(expr: &Expr, env: &mut Env) -> Result<Val, EvalError> {
    env.tick()?;
    match expr {
        Expr::Num(n) => Ok(Val::num(*n)),
        Expr::Ident(name) => {
            if let Some(v) = env.get_var(name) {
                return Ok(v.clone());
            }
            if let Some(v) = builtin_const(name) {
                return Ok(v);
            }
            Err(EvalError::NotCalculable)
        }
        Expr::Unary(op, inner) => {
            let v = eval_expr(inner, env)?;
            eval_unary_val(*op, v)
        }
        Expr::Binary(op, lhs, rhs) => {
            if *op == BinOp::LAnd {
                if !eval_expr(lhs, env)?.is_truthy() {
                    return Ok(Val::Bool(false));
                }
                return Ok(Val::Bool(eval_expr(rhs, env)?.is_truthy()));
            }
            if *op == BinOp::LOr {
                if eval_expr(lhs, env)?.is_truthy() {
                    return Ok(Val::Bool(true));
                }
                return Ok(Val::Bool(eval_expr(rhs, env)?.is_truthy()));
            }
            let lv = eval_expr(lhs, env)?;
            let rv = eval_expr(rhs, env)?;
            eval_binop(*op, lv, rv)
        }
        Expr::Fact(inner) => {
            let v = eval_expr(inner, env)?;
            eval_fact_val(v)
        }
        Expr::DoubleFact(inner) => {
            let v = eval_expr(inner, env)?;
            eval_dfact_val(v)
        }
        Expr::Degree(inner) => {
            let v = eval_expr(inner, env)?;
            eval_degree_val(v)
        }
        Expr::Ternary {
            cond,
            then_br,
            else_br,
        } => {
            if eval_expr(cond, env)?.is_truthy() {
                eval_expr(then_br, env)
            } else {
                eval_expr(else_br, env)
            }
        }
        Expr::Call {
            name,
            args,
            bracket,
        } => eval_call(name, args, *bracket, env),
        Expr::List(items) => {
            env.alloc_list_elems(items.len())?;
            let mut out = Vec::with_capacity(items.len());
            for e in items {
                out.push(eval_expr(e, env)?);
            }
            Ok(Val::List(out))
        }
        Expr::Index {
            target,
            index,
            one_based,
        } => {
            let tv = eval_expr(target, env)?;
            let idx = eval_expr(index, env)?.as_num()?.as_i64()?;
            index_list(tv, idx, *one_based)
        }
        Expr::Rule(_, _) => Err(EvalError::NotCalculable),
        Expr::ReplaceAll(target, rules_expr) => eval_replace_all(target, rules_expr, env),
    }
}

fn eval_replace_all(target: &Expr, rules_expr: &Expr, env: &mut Env) -> Result<Val, EvalError> {
    // If target evaluates to a symbolic expression (e.g. `D[x^3, x] /. x -> 2`), unwrap it first.
    let base_expr = match target {
        Expr::Call { name, .. } if matches!(name.as_str(), "d" | "diff" | "deriv") => {
            match eval_expr(target, env)? {
                Val::Sym(e) => *e,
                other => return Ok(other),
            }
        }
        _ => target.clone(),
    };

    let mut rules: Vec<(String, Expr)> = Vec::new();
    match rules_expr {
        Expr::Rule(lhs, rhs) => {
            let Expr::Ident(var) = lhs.as_ref() else {
                return Err(EvalError::NotCalculable);
            };
            rules.push((var.clone(), rhs.as_ref().clone()));
        }
        Expr::List(items) => {
            for item in items {
                let Expr::Rule(lhs, rhs) = item else {
                    return Err(EvalError::NotCalculable);
                };
                let Expr::Ident(var) = lhs.as_ref() else {
                    return Err(EvalError::NotCalculable);
                };
                rules.push((var.clone(), rhs.as_ref().clone()));
            }
        }
        _ => return Err(EvalError::NotCalculable),
    }

    // Evaluate RHS of rules first so `{x -> y, y -> 2}` works cleanly without accidental capture.
    let mut substituted = base_expr;
    for (var, rhs) in rules {
        let rep = match eval_expr(&rhs, env) {
            Ok(Val::Num(n)) => Expr::Num(*n),
            Ok(Val::Sym(e)) => *e,
            _ => rhs,
        };
        substituted = subst_expr(&substituted, &var, &rep);
    }
    eval_expr(&substituted, env)
}

fn index_list(tv: Val, idx: i64, one_based: bool) -> Result<Val, EvalError> {
    let Val::List(arr) = tv else {
        return Err(EvalError::Runtime(
            "리스트가 아닌 값에 인덱싱할 수 없어".into(),
        ));
    };
    let len = arr.len() as i64;
    let resolved = if one_based {
        if idx > 0 {
            idx - 1
        } else if idx < 0 {
            len + idx
        } else {
            -1
        }
    } else if idx < 0 {
        len + idx
    } else {
        idx
    };
    if resolved < 0 || resolved >= len {
        return Err(EvalError::Runtime(
            "리스트 인덱스가 범위를 벗어났어".into(),
        ));
    }
    Ok(arr[resolved as usize].clone())
}

#[inline(never)]
fn eval_unary_val(op: UnaryOp, v: Val) -> Result<Val, EvalError> {
    match op {
        UnaryOp::LNot => Ok(Val::Bool(!v.is_truthy())),
        UnaryOp::Neg => Ok(Val::num(v.as_num()?.neg())),
        UnaryOp::Pos => Ok(Val::num(v.as_num()?)),
        UnaryOp::BitNot => {
            let i = v.as_num()?.as_i512()?;
            Ok(Val::num(Num::Int(
                i.bit_not().ok_or(MathError::BitWidthOverflow)?,
            )))
        }
        UnaryOp::Sqrt => Ok(Val::num(v.as_num()?.sqrt()?)),
    }
}

#[inline(never)]
fn eval_fact_val(v: Val) -> Result<Val, EvalError> {
    Ok(Val::num(eval_factorial(v.as_num()?)?))
}

#[inline(never)]
fn eval_dfact_val(v: Val) -> Result<Val, EvalError> {
    Ok(Val::num(eval_double_factorial(v.as_num()?)?))
}

#[inline(never)]
fn eval_degree_val(v: Val) -> Result<Val, EvalError> {
    let rad = v.as_num()?.to_f512()?.mul(F512::PI)?.div(F512::from_u64(180))?;
    Ok(Val::num(Num::from_f512(rad)))
}

#[inline(never)]
fn eval_binop(op: BinOp, lv: Val, rv: Val) -> Result<Val, EvalError> {
    match op {
        BinOp::Eq => {
            if let (Val::Bool(a), Val::Bool(b)) = (&lv, &rv) {
                return Ok(Val::Bool(a == b));
            }
            return Ok(Val::Bool(lv.as_num()?.eq_num(rv.as_num()?)));
        }
        BinOp::Ne => {
            if let (Val::Bool(a), Val::Bool(b)) = (&lv, &rv) {
                return Ok(Val::Bool(a != b));
            }
            return Ok(Val::Bool(!lv.as_num()?.eq_num(rv.as_num()?)));
        }
        BinOp::Lt => {
            return Ok(Val::Bool(
                lv.as_num()?.cmp_num(rv.as_num()?) == Ordering::Less,
            ))
        }
        BinOp::Le => {
            return Ok(Val::Bool(
                lv.as_num()?.cmp_num(rv.as_num()?) != Ordering::Greater,
            ))
        }
        BinOp::Gt => {
            return Ok(Val::Bool(
                lv.as_num()?.cmp_num(rv.as_num()?) == Ordering::Greater,
            ))
        }
        BinOp::Ge => {
            return Ok(Val::Bool(
                lv.as_num()?.cmp_num(rv.as_num()?) != Ordering::Less,
            ))
        }
        _ => {}
    }

    let a = lv.as_num()?;
    let b = rv.as_num()?;
    let out = match op {
        BinOp::Add => a.add(b)?,
        BinOp::Sub => a.sub(b)?,
        BinOp::Mul => a.mul(b)?,
        BinOp::Div => a.div(b)?,
        BinOp::IDiv => a.idiv(b)?,
        BinOp::Rem => a.rem(b)?,
        BinOp::Pow => a.pow(b)?,
        BinOp::BitAnd => Num::Int(
            a.as_i512()?
                .bit_and(b.as_i512()?)
                .ok_or(MathError::BitWidthOverflow)?,
        ),
        BinOp::BitOr => Num::Int(
            a.as_i512()?
                .bit_or(b.as_i512()?)
                .ok_or(MathError::BitWidthOverflow)?,
        ),
        BinOp::BitXor => Num::Int(
            a.as_i512()?
                .bit_xor(b.as_i512()?)
                .ok_or(MathError::BitWidthOverflow)?,
        ),
        BinOp::Shl => {
            let shift = b.as_u32()?;
            if shift > 512 {
                return Err(MathError::BitWidthOverflow.into());
            }
            Num::Int(
                a.as_i512()?
                    .checked_shl(shift)
                    .ok_or(MathError::BitWidthOverflow)?,
            )
        }
        BinOp::Shr => {
            let shift = b.as_u32()?;
            Num::Int(a.as_i512()?.shr_arith(shift))
        }
        _ => unreachable!(),
    };
    Ok(Val::num(out))
}

fn builtin_const(name: &str) -> Option<Val> {
    Some(match name {
        "pi" => Val::num(Num::from_f512(F512::PI)),
        "e" => Val::num(Num::from_f512(F512::E)),
        "tau" => Val::num(Num::from_f512(F512::TAU)),
        "phi" | "goldenratio" => Val::num(Num::from_f512(F512::PHI)),
        "eulergamma" => Val::num(Num::from_f512(F512::EULER_GAMMA)),
        "ln2" => Val::num(Num::from_f512(F512::LN2)),
        "ln10" => Val::num(Num::from_f512(F512::LN10)),
        "sqrt2" => Val::num(Num::from_f512(F512::SQRT2)),
        "degree" => {
            let deg = F512::PI.div(F512::from_u64(180)).ok()?;
            Val::num(Num::from_f512(deg))
        }
        "u512max" | "u512_max" => Val::num(Num::Int(I512::from_u512(U512::BIT512_MAX))),
        "i512max" | "i512_max" => {
            let max = U512::ONE
                .checked_shl(511)
                .unwrap()
                .checked_sub(U512::ONE)
                .unwrap();
            Val::num(Num::Int(I512::from_u512(max)))
        }
        "i512min" | "i512_min" => {
            let min_mag = U512::ONE.checked_shl(511).unwrap();
            Val::num(Num::Int(I512::from_parts(true, min_mag)))
        }
        "true" => Val::Bool(true),
        "false" => Val::Bool(false),
        _ => return None,
    })
}

fn eval_call(name: &str, args: &[Expr], bracket: bool, env: &mut Env) -> Result<Val, EvalError> {
    // 1. User-defined function
    if let Some(fun) = env.get_fun(name) {
        if args.len() != fun.params.len() {
            return Err(EvalError::Runtime(
                "함수 인자 개수가 맞지 않아".into(),
            ));
        }
        env.call_depth += 1;
        if env.call_depth > MAX_CALL_DEPTH {
            env.call_depth -= 1;
            return Err(EvalError::Runtime(
                "재귀 호출 한도를 초과했어".into(),
            ));
        }
        let mut evaluated_args = Vec::with_capacity(args.len());
        for a in args {
            evaluated_args.push(eval_expr(a, env)?);
        }
        let mark = env.vars.len();
        for (p, v) in fun.params.into_iter().zip(evaluated_args) {
            env.vars.push((p, v));
        }
        let res = eval_expr(&fun.body, env);
        env.pop_to(mark);
        env.call_depth -= 1;
        return res;
    }

    // 2. Special forms (lazy / symbolic / Wolfram Alpha constructs & plots)
    match name {
        "n" => return eval_n_precision(args, env),
        "if" => return eval_if_call(args, env),
        "d" | "diff" | "deriv" => return eval_d(args, env),
        "integrate" | "integ" | "nintegrate" => return eval_integrate(args, env),
        "limit" => return eval_limit(args, env),
        "solve" | "nsolve" => return eval_solve(args, env),
        "findroot" => return eval_find_root(args, env),
        "fouriertrigseries" => return eval_fourier_series(args, env, FourierKind::Trig),
        "fouriercosseries" => return eval_fourier_series(args, env, FourierKind::Cos),
        "fouriersinseries" => return eval_fourier_series(args, env, FourierKind::Sin),
        "series" => return eval_taylor_series(args, env, false),
        "normal" => {
            if args.len() == 1 {
                if let Expr::Call {
                    name: inner_name,
                    args: inner_args,
                    ..
                } = &args[0]
                {
                    if inner_name == "series" {
                        return eval_taylor_series(inner_args, env, true);
                    }
                }
                return Ok(Val::Str(format_expr(&simplify_full_expr(
                    args[0].clone(),
                    env,
                ))));
            }
            return Err(EvalError::Runtime("Normal[식] 형식으로 입력해줘".into()));
        }
        "laplacetransform" => return eval_laplace_transform(args, env),
        "inverselaplacetransform" => return eval_inverse_laplace(args, env),
        "expand" => {
            if args.len() != 1 {
                return Err(EvalError::Runtime("Expand[식] 형식으로 입력해줘".into()));
            }
            let res = expand_expr(&args[0]);
            return Ok(Val::Str(format_expr(&res)));
        }
        "simplify" | "fullsimplify" => {
            if args.is_empty() || args.len() > 2 {
                return Err(EvalError::Runtime("Simplify[식] 형식으로 입력해줘".into()));
            }
            let res = simplify_full_expr(args[0].clone(), env);
            return Ok(Val::Str(format_expr(&res)));
        }
        "factor" => {
            if args.len() == 1 {
                if let Some(var) = find_free_var(&args[0]) {
                    if let Some(factored) = factor_poly_expr(&args[0], &var, env) {
                        return Ok(Val::Str(format_expr(&factored)));
                    }
                    return Err(EvalError::Runtime("이 다항식은 인수분해할 수 없어".into()));
                }
            }
            // Fall through to integer factorization (`Factor[360]`) when no free variable exists
        }
        "nmaximize" | "findmaximum" => return eval_optimize_1d(args, env, true),
        "nminimize" | "findminimum" => return eval_optimize_1d(args, env, false),
        "plot" => return eval_plot_2d(args, env),
        "plot3d" => return eval_plot_3d(args, env),
        "polarplot" => return eval_polar_plot(args, env),
        "parametricplot" => return eval_parametric_plot(args, env),
        "analyze" | "properties" => return eval_analyze(args, env),
        "sum" if is_iterator_call(args) => return eval_iter_fold(args, env, true),
        "product" | "prod" if is_iterator_call(args) => return eval_iter_fold(args, env, false),
        "table" => return eval_table(args, env),
        _ => {}
    }

    // 3. Built-in math / number-theory / matrix functions
    if is_builtin_fn(name) {
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push(eval_expr(a, env)?);
        }
        return eval_builtin_values(name, &vals, env);
    }

    // 4. Variable-based fallback (`list[i]` or implicit `x(expr)` -> `x * expr`)
    if args.len() == 1 {
        return eval_var_call_fallback(name, &args[0], bracket, env);
    }

    Err(EvalError::NotCalculable)
}

#[inline(never)]
fn eval_var_call_fallback(
    name: &str,
    arg: &Expr,
    bracket: bool,
    env: &mut Env,
) -> Result<Val, EvalError> {
    if let Some(var_val) = env.get_var(name).cloned() {
        if bracket {
            if matches!(var_val, Val::List(_)) {
                let idx = eval_expr(arg, env)?.as_num()?.as_i64()?;
                return index_list(var_val, idx, false);
            }
        } else if let Ok(lhs_num) = var_val.as_num() {
            let rhs_num = eval_expr(arg, env)?.as_num()?;
            return Ok(Val::num(lhs_num.mul(rhs_num)?));
        }
    }
    if !bracket {
        if let Some(Val::Num(lhs_num)) = builtin_const(name) {
            let rhs_num = eval_expr(arg, env)?.as_num()?;
            return Ok(Val::num(lhs_num.mul(rhs_num)?));
        }
    }
    Err(EvalError::NotCalculable)
}

/// Wolfram `N[expr]` or `N[expr, digits]` (up to 150 significant decimal digits via `F512`!).
fn eval_n_precision(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.is_empty() || args.len() > 2 {
        return Err(EvalError::Runtime(
            "N[식] 또는 N[식, 자릿수] 형식으로 입력해줘".into(),
        ));
    }
    let digits = if args.len() == 2 {
        let d = eval_expr(&args[1], env)?.as_num()?.as_u32()? as usize;
        if d == 0 || d > MAX_DISPLAY_DIGITS {
            return Err(EvalError::Runtime(format!(
                "정밀도는 1~{MAX_DISPLAY_DIGITS}자리 사이여야 해"
            )));
        }
        d
    } else {
        DEFAULT_DEC_DIGITS
    };

    let val = eval_expr(&args[0], env)?;
    match val {
        Val::Num(n) => Ok(Val::Str(n.format_precision(digits)?)),
        Val::List(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(item.as_num()?.format_precision(digits)?);
            }
            Ok(Val::Str(format!("{{{}}}", parts.join(", "))))
        }
        other => Ok(other),
    }
}

/// Wolfram `If[cond, then, else]`
fn eval_if_call(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.len() != 3 {
        return Err(EvalError::Runtime(
            "If[조건, 참, 거짓] 형식으로 입력해줘".into(),
        ));
    }
    if eval_expr(&args[0], env)?.is_truthy() {
        eval_expr(&args[1], env)
    } else {
        eval_expr(&args[2], env)
    }
}

/// Wolfram `D[expr, x]`, `D[expr, {x, n}]`, or `Deriv[expr, x, at]` / `Deriv[x, expr, at]`.
fn eval_d(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    match args.len() {
        2 => {
            let (var, order) = match &args[1] {
                Expr::Ident(v) => (v.as_str(), 1u32),
                Expr::List(spec) if spec.len() == 2 => {
                    let Expr::Ident(v) = &spec[0] else {
                        return Err(EvalError::Runtime(
                            "D[식, {변수, 차수}] 형식으로 입력해줘".into(),
                        ));
                    };
                    let n = eval_expr(&spec[1], env)?.as_num()?.as_u32()?;
                    if n > 12 {
                        return Err(EvalError::Runtime(
                            "고계 미분은 12차까지 지원해".into(),
                        ));
                    }
                    (v.as_str(), n)
                }
                _ => {
                    return Err(EvalError::Runtime(
                        "D[식, 변수] 형식으로 입력해줘".into(),
                    ))
                }
            };
            let mut cur = args[0].clone();
            for _ in 0..order {
                cur = diff_expr(&cur, var)
                    .ok_or_else(|| EvalError::Runtime("기호 미분할 수 없는 식이야".into()))?;
                cur = simplify_expr(cur);
            }
            if !contains_var(&cur, var) {
                if let Ok(v) = eval_expr(&cur, env) {
                    return Ok(v);
                }
            }
            if env.render_plots {
                if let Some(png) = build_deriv_plot(&args[0], &cur, var) {
                    env.image = Some((png, "derivative.png"));
                }
            }
            Ok(Val::Sym(Box::new(cur)))
        }
        3 => {
            // Support both `deriv(expr, x, at)` and `deriv(x, expr, at)`
            let (body, var) = if let Expr::Ident(v) = &args[1] {
                (&args[0], v.as_str())
            } else if let Expr::Ident(v) = &args[0] {
                (&args[1], v.as_str())
            } else {
                return Err(EvalError::Runtime(
                    "D[식, 변수, 점] 형식으로 입력해줘".into(),
                ));
            };
            let at = eval_expr(&args[2], env)?.as_num()?;
            if let Some(d_expr) = diff_expr(body, var) {
                let d_simp = simplify_expr(d_expr);
                let mark = env.push_bind(var.to_string(), Val::num(at));
                let res = eval_expr(&d_simp, env);
                env.pop_to(mark);
                return res;
            }
            // Fallback: 512-bit central difference with h = 10^-30
            let x = at.to_f512()?;
            let h = F512::pow10(-30)?;
            let fp = eval_at_f512(var, body, x.add(h)?, env)?;
            let fm = eval_at_f512(var, body, x.sub(h)?, env)?;
            let d = fp.sub(fm)?.div(h.mul_pow2(1)?)?;
            Ok(Val::num(Num::from_f512(d)))
        }
        _ => Err(EvalError::Runtime(
            "D[식, 변수] 형식으로 입력해줘".into(),
        )),
    }
}

fn eval_at_f512(var: &str, body: &Expr, x: F512, env: &mut Env) -> Result<F512, EvalError> {
    let mark = env.push_bind(var.to_string(), Val::num(Num::from_f512(x)));
    let res = eval_expr(body, env);
    env.pop_to(mark);
    Ok(res?.as_num()?.to_f512()?)
}

/// Symbolic indefinite integration `Integrate[expr, x]`, 512-bit Romberg definite
/// integration `Integrate[expr, {x, a, b}]`, and improper `NIntegrate` with `±Infinity`.
fn eval_integrate(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    // Indefinite symbolic integration: `Integrate[expr, x]`
    if args.len() == 2 {
        if let Expr::Ident(var) = &args[1] {
            let anti = indefinite_integrate(&args[0], var).ok_or_else(|| {
                EvalError::Runtime(
                    "이 식의 기호 부정적분을 구할 수 없어 (정적분은 Integrate[식, {x, a, b}] 사용)"
                        .into(),
                )
            })?;
            return Ok(Val::Str(format_expr(&anti)));
        }
    }

    let (body, var, a_expr, b_expr) = match args.len() {
        2 => {
            let Expr::List(spec) = &args[1] else {
                return Err(EvalError::Runtime(
                    "Integrate[식, x] 또는 Integrate[식, {변수, 하한, 상한}] 형식으로 입력해줘"
                        .into(),
                ));
            };
            if spec.len() != 3 {
                return Err(EvalError::Runtime(
                    "Integrate[식, {변수, 하한, 상한}] 형식으로 입력해줘".into(),
                ));
            }
            let Expr::Ident(v) = &spec[0] else {
                return Err(EvalError::Runtime(
                    "적분 변수가 올바르지 않아".into(),
                ));
            };
            (&args[0], v.as_str(), &spec[1], &spec[2])
        }
        4 => {
            if let Expr::Ident(v) = &args[1] {
                (&args[0], v.as_str(), &args[2], &args[3])
            } else if let Expr::Ident(v) = &args[0] {
                (&args[1], v.as_str(), &args[2], &args[3])
            } else {
                return Err(EvalError::Runtime(
                    "Integrate[식, {변수, 하한, 상한}] 형식으로 입력해줘".into(),
                ));
            }
        }
        _ => {
            return Err(EvalError::Runtime(
                "Integrate[식, x] 또는 Integrate[식, {변수, 하한, 상한}] 형식으로 입력해줘"
                    .into(),
            ))
        }
    };

    // Improper bounds (`-Infinity` / `Infinity`)
    let inf_a = detect_infinity_bound(a_expr);
    let inf_b = detect_infinity_bound(b_expr);
    if inf_a.is_some() || inf_b.is_some() {
        let mut flipped = false;
        let (lo_opt, hi_opt) = match (inf_a, inf_b) {
            (Some(-1), Some(1)) => (None, None),
            (Some(1), Some(-1)) => {
                flipped = true;
                (None, None)
            }
            (None, Some(1)) => (
                Some(eval_expr(a_expr, env)?.as_num()?.to_f512()?.to_f64()),
                None,
            ),
            (Some(-1), None) => (
                None,
                Some(eval_expr(b_expr, env)?.as_num()?.to_f512()?.to_f64()),
            ),
            (Some(1), None) => {
                flipped = true;
                (
                    Some(eval_expr(b_expr, env)?.as_num()?.to_f512()?.to_f64()),
                    None,
                )
            }
            (None, Some(-1)) => {
                flipped = true;
                (
                    None,
                    Some(eval_expr(a_expr, env)?.as_num()?.to_f512()?.to_f64()),
                )
            }
            _ => {
                return Err(EvalError::Runtime("적분 구간이 올바르지 않아".into()));
            }
        };
        let mut num_res = integrate_improper_f64(body, var, lo_opt, hi_opt)?;
        if flipped {
            num_res = num_res.neg();
        }
        return Ok(Val::num(num_res));
    }

    let a = eval_expr(a_expr, env)?.as_num()?.to_f512()?;
    let b = eval_expr(b_expr, env)?.as_num()?.to_f512()?;
    if a.cmp_val(b) == Ordering::Equal {
        return Ok(Val::num(Num::ZERO));
    }

    // Romberg table up to order 10 (early-exits once converged to ~54 decimal digits)
    const MAX_ORDER: usize = 10;
    let mut prev = vec![F512::ZERO; MAX_ORDER + 1];
    let mut curr = vec![F512::ZERO; MAX_ORDER + 1];

    let mut h = b.sub(a)?;
    let fa = eval_at_f512(var, body, a, env)?;
    let fb = eval_at_f512(var, body, b, env)?;
    prev[0] = fa.add(fb)?.mul(h)?.mul_pow2(-1)?;

    let mut result = prev[0];
    for k in 1..=MAX_ORDER {
        h = h.mul_pow2(-1)?;
        let count = 1usize << (k - 1);
        let mut sum = F512::ZERO;
        for i in 0..count {
            env.tick()?;
            let x = a.add(h.mul(F512::from_u64((2 * i + 1) as u64))?)?;
            sum = sum.add(eval_at_f512(var, body, x, env)?)?;
        }
        curr[0] = prev[0].mul_pow2(-1)?.add(sum.mul(h)?)?;

        let mut pow4 = F512::ONE;
        for j in 1..=k {
            pow4 = pow4.mul_pow2(2)?;
            let denom = pow4.sub(F512::ONE)?;
            curr[j] = curr[j - 1].add(curr[j - 1].sub(prev[j - 1])?.div(denom)?)?;
        }
        result = curr[k];
        if k >= 4 {
            let diff = curr[k].sub(prev[k - 1])?;
            if diff.zero || diff.exp < result.exp - 180 {
                break;
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    let num_res = Num::from_f512(result);
    if env.render_plots {
        if let Some(png) = build_integral_plot(body, var, a.to_f64(), b.to_f64()) {
            env.image = Some((png, "integral.png"));
        }
    }
    Ok(Val::num(num_res))
}

/// 512-bit numerical limit: `Limit[expr, x -> a]` (supports `Infinity`, `-Infinity`, finite `0/0`).
fn eval_limit(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::Runtime(
            "Limit[식, 변수 -> 값] 형식으로 입력해줘".into(),
        ));
    }
    let Expr::Rule(lhs, rhs) = &args[1] else {
        return Err(EvalError::Runtime(
            "Limit[식, 변수 -> 값] 형식으로 입력해줘".into(),
        ));
    };
    let Expr::Ident(var) = lhs.as_ref() else {
        return Err(EvalError::Runtime(
            "극한 변수가 올바르지 않아".into(),
        ));
    };
    let body = &args[0];

    // Check for Infinity / -Infinity
    let inf_dir = match rhs.as_ref() {
        Expr::Ident(s) if matches!(s.as_str(), "infinity" | "inf") => Some(1i32),
        Expr::Unary(UnaryOp::Neg, inner)
            if matches!(inner.as_ref(), Expr::Ident(s) if matches!(s.as_str(), "infinity" | "inf")) =>
        {
            Some(-1i32)
        }
        _ => None,
    };

    if let Some(sign) = inf_dir {
        let x1 = F512::pow10(25)?;
        let x2 = F512::pow10(45)?;
        let (x1, x2) = if sign < 0 {
            (x1.neg(), x2.neg())
        } else {
            (x1, x2)
        };
        let v1 = eval_at_f512(var, body, x1, env)?;
        let v2 = eval_at_f512(var, body, x2, env)?;
        // Strictly decaying toward 0 as |x| grows from 10^25 to 10^45 -> exact limit 0.
        if v2.zero || (v2.exp < -100 && !v1.zero && v2.exp < v1.exp - 20) {
            return Ok(Val::num(Num::ZERO));
        }
        let diff = v2.sub(v1)?;
        let scale = v2.exp.max(0);
        if !diff.zero && diff.exp > scale - 40 {
            return Err(EvalError::Runtime(
                "극한이 유한한 값으로 수렴하지 않아".into(),
            ));
        }
        return Ok(Val::num(Num::from_f512(v2)));
    }

    let target = eval_expr(rhs, env)?.as_num()?;
    // Try direct substitution first (exact when continuous)
    let mark = env.push_bind(var.clone(), Val::num(target));
    let direct = eval_expr(body, env);
    env.pop_to(mark);
    if let Ok(v) = direct {
        return Ok(v);
    }

    // Approach from both sides at h = 10^-35 in 512-bit precision (~119 remaining digits!)
    let a = target.to_f512()?;
    let h = F512::pow10(-35)?;
    let vr = eval_at_f512(var, body, a.add(h)?, env)?;
    let vl = eval_at_f512(var, body, a.sub(h)?, env)?;
    let diff = vr.sub(vl)?;
    let scale = vr.exp.max(vl.exp).max(0);
    if !diff.zero && diff.exp > scale - 60 {
        return Err(EvalError::Runtime(
            "좌극한과 우극한이 일치하지 않아".into(),
        ));
    }
    let avg = vr.add(vl)?.mul_pow2(-1)?;
    Ok(Val::num(Num::from_f512(avg)))
}

/// Extracts `f(x) = lhs - rhs` from `lhs == rhs` (or plain `expr` treated as `expr == 0`).
fn equation_to_zero_expr(eq: &Expr) -> Expr {
    if let Expr::Binary(BinOp::Eq, l, r) = eq {
        Expr::Binary(BinOp::Sub, l.clone(), r.clone())
    } else {
        eq.clone()
    }
}

/// Wolfram `Solve[eq, x]`: exact linear & quadratic (including exact fractions & complex roots),
/// with multi-start 512-bit Newton-Raphson fallback for higher/transcendental equations.
fn eval_solve(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::Runtime(
            "Solve[방정식, 변수] 형식으로 입력해줘".into(),
        ));
    }
    let Expr::Ident(var) = &args[1] else {
        return Err(EvalError::Runtime(
            "풀 변수 이름이 올바르지 않아".into(),
        ));
    };
    let f_expr = equation_to_zero_expr(&args[0]);

    // 1. Exact degree 1 or 2 polynomial solver
    let mut eval_const = |e: &Expr| -> Option<Num> { eval_expr(e, env).ok()?.as_num().ok() };
    if let Some([c0, c1, c2]) = extract_quadratic(&f_expr, var, &mut eval_const) {
        if c2.is_zero() {
            if c1.is_zero() {
                return Err(EvalError::Runtime(if c0.is_zero() {
                    "항등식: 모든 실수가 해야".into()
                } else {
                    "해가 없어".into()
                }));
            }
            let root = c0.neg().div(c1)?;
            let out = format!("{} = {}", var, format_root_num(root));
            if env.render_plots {
                if let Ok(rf) = root.to_f512() {
                    if let Some(png) = build_solve_plot(&f_expr, var, &[rf.to_f64()]) {
                        env.image = Some((png, "solve.png"));
                    }
                }
            }
            return Ok(Val::Str(out));
        }

        // Quadratic: c2*x^2 + c1*x + c0 = 0
        let two_a = c2.mul(Num::from_i64(2))?;
        let disc = c1.mul(c1)?.sub(Num::from_i64(4).mul(c2)?.mul(c0)?)?;
        match disc.cmp_num(Num::ZERO) {
            Ordering::Equal => {
                let r = c1.neg().div(two_a)?;
                let out = format!("{} = {}", var, format_root_num(r));
                if env.render_plots {
                    if let Ok(rf) = r.to_f512() {
                        if let Some(png) = build_solve_plot(&f_expr, var, &[rf.to_f64()]) {
                            env.image = Some((png, "solve.png"));
                        }
                    }
                }
                return Ok(Val::Str(out));
            }
            Ordering::Greater => {
                let sd = disc.sqrt()?;
                let r1 = c1.neg().sub(sd)?.div(two_a)?;
                let r2 = c1.neg().add(sd)?.div(two_a)?;
                let (lo, hi) = if r1.cmp_num(r2) != Ordering::Greater {
                    (r1, r2)
                } else {
                    (r2, r1)
                };
                let out = format!(
                    "{} = {}, {} = {}",
                    var,
                    format_root_num(lo),
                    var,
                    format_root_num(hi)
                );
                if env.render_plots {
                    if let (Ok(lf), Ok(hf)) = (lo.to_f512(), hi.to_f512()) {
                        if let Some(png) =
                            build_solve_plot(&f_expr, var, &[lf.to_f64(), hf.to_f64()])
                        {
                            env.image = Some((png, "solve.png"));
                        }
                    }
                }
                return Ok(Val::Str(out));
            }
            Ordering::Less => {
                // Complex conjugate roots: re ± im*i
                let re = c1.neg().div(two_a)?;
                let im = disc.neg().sqrt()?.div(two_a)?.abs();
                let im_s = if im.eq_num(Num::ONE) {
                    "i".to_string()
                } else {
                    format!("{}i", format_root_num(im))
                };
                let out = if re.is_zero() {
                    format!("{} = -{}, {} = {}", var, im_s, var, im_s)
                } else {
                    let re_s = format_root_num(re);
                    format!(
                        "{} = {} - {}, {} = {} + {}",
                        var, re_s, im_s, var, re_s, im_s
                    )
                };
                if env.render_plots {
                    if let Some(png) = build_solve_plot(&f_expr, var, &[]) {
                        env.image = Some((png, "solve.png"));
                    }
                }
                return Ok(Val::Str(out));
            }
        }
    }

    // 1.5 Exact degree >= 3 rational-root + deflated quadratic solver
    if let Some(poly) = extract_poly_coeffs(&expand_expr(&f_expr), var, env) {
        if poly.len() > 3 {
            let (mut exact_roots, rem) = factor_out_rational_roots(&poly);
            let mut extra_complex: Vec<String> = Vec::new();
            let mut solved_all = rem.len() <= 1;
            if rem.len() == 2 && !rem[1].is_zero() {
                exact_roots.push(rem[0].neg().div(rem[1])?);
                solved_all = true;
            } else if rem.len() == 3 && !rem[2].is_zero() {
                let (c0, c1, c2) = (rem[0], rem[1], rem[2]);
                let two_a = c2.mul(Num::from_i64(2))?;
                let disc = c1.mul(c1)?.sub(Num::from_i64(4).mul(c2)?.mul(c0)?)?;
                match disc.cmp_num(Num::ZERO) {
                    Ordering::Equal => exact_roots.push(c1.neg().div(two_a)?),
                    Ordering::Greater => {
                        let sd = disc.sqrt()?;
                        exact_roots.push(c1.neg().sub(sd)?.div(two_a)?);
                        exact_roots.push(c1.neg().add(sd)?.div(two_a)?);
                    }
                    Ordering::Less => {
                        let re = c1.neg().div(two_a)?;
                        let im = disc.neg().sqrt()?.div(two_a)?.abs();
                        let im_s = if im.eq_num(Num::ONE) {
                            "i".to_string()
                        } else {
                            format!("{}i", format_root_num(im))
                        };
                        if re.is_zero() {
                            extra_complex.push(format!("{var} = -{im_s}"));
                            extra_complex.push(format!("{var} = {im_s}"));
                        } else {
                            let rs = format_root_num(re);
                            extra_complex.push(format!("{var} = {rs} - {im_s}"));
                            extra_complex.push(format!("{var} = {rs} + {im_s}"));
                        }
                    }
                }
                solved_all = true;
            }
            if solved_all && (!exact_roots.is_empty() || !extra_complex.is_empty()) {
                exact_roots.sort_by(|a, b| a.cmp_num(*b));
                exact_roots.dedup_by(|a, b| a.eq_num(*b));
                let real_f64: Vec<f64> = exact_roots
                    .iter()
                    .filter_map(|r| r.to_f512().ok().map(|f| f.to_f64()))
                    .collect();
                let mut parts: Vec<String> = exact_roots
                    .into_iter()
                    .map(|r| format!("{var} = {}", format_root_num(r)))
                    .collect();
                parts.extend(extra_complex);
                if env.render_plots {
                    if let Some(png) = build_solve_plot(&f_expr, var, &real_f64) {
                        env.image = Some((png, "solve.png"));
                    }
                }
                return Ok(Val::Str(parts.join(", ")));
            }
        }
    }

    // 2. General equation: multi-start 512-bit Newton-Raphson
    let seeds = [-10.0, -2.0, -1.0, 0.0, 0.5, 1.0, 2.0, 10.0];
    let mut roots: Vec<F512> = Vec::new();
    let d_expr = diff_expr(&f_expr, var).map(simplify_expr);
    for seed in seeds {
        let x0 = F512::from_f64(seed)?;
        if let Ok(r) = newton_f512(var, &f_expr, d_expr.as_ref(), x0, env) {
            let dup = roots.iter().any(|&prev| {
                prev.sub(r)
                    .is_ok_and(|d| d.zero || d.exp < r.exp.max(0) - 80)
            });
            if !dup {
                roots.push(r);
            }
        }
    }
    if roots.is_empty() {
        return Err(EvalError::Runtime(
            "실수 해를 찾지 못했어 (FindRoot로 초기값을 지정해봐)".into(),
        ));
    }
    roots.sort_by(|a, b| a.cmp_val(*b));
    let real_f64: Vec<f64> = roots.iter().map(|r| r.to_f64()).collect();
    let joined = roots
        .into_iter()
        .map(|r| format!("{} = {}", var, format_root_num(Num::from_f512(r))))
        .collect::<Vec<_>>()
        .join(", ");
    if env.render_plots {
        if let Some(png) = build_solve_plot(&f_expr, var, &real_f64) {
            env.image = Some((png, "solve.png"));
        }
    }
    Ok(Val::Str(joined))
}

// --- Wolfram Alpha Plotting & Analysis Commands ---

fn parse_plot_range(spec: &Expr, env: &mut Env) -> Result<(String, f64, f64), EvalError> {
    let Expr::List(parts) = spec else {
        return Err(EvalError::Runtime(
            "범위는 {변수, 최소, 최대} 형식이어야 해".into(),
        ));
    };
    if parts.len() != 3 {
        return Err(EvalError::Runtime(
            "범위는 {변수, 최소, 최대} 형식이어야 해".into(),
        ));
    }
    let Expr::Ident(var) = &parts[0] else {
        return Err(EvalError::Runtime(
            "범위의 첫 항목은 변수 이름이어야 해".into(),
        ));
    };
    let lo = eval_expr(&parts[1], env)?.as_num()?.to_f512()?.to_f64();
    let hi = eval_expr(&parts[2], env)?.as_num()?.to_f512()?.to_f64();
    if !lo.is_finite() || !hi.is_finite() || hi <= lo {
        return Err(EvalError::Runtime(
            "그래프 범위는 최소 < 최대인 유한한 값이어야 해".into(),
        ));
    }
    Ok((var.clone(), lo, hi))
}

#[inline(never)]
fn eval_plot_2d(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.is_empty() || args.len() > 2 {
        return Err(EvalError::Runtime(
            "Plot[식, {x, 최소, 최대}] 형식으로 입력해줘".into(),
        ));
    }
    let (var, x_min, x_max) = if args.len() == 2 {
        parse_plot_range(&args[1], env)?
    } else {
        ("x".to_string(), -10.0, 10.0)
    };
    let exprs: Vec<Expr> = match &args[0] {
        Expr::List(items) if !items.is_empty() && items.len() <= 5 => items.clone(),
        other => vec![other.clone()],
    };
    let (summary, png) = build_plot_2d(&exprs, &var, x_min, x_max).ok_or_else(|| {
        EvalError::Runtime("해당 범위에서 그래프를 그릴 유효한 값이 없어".into())
    })?;
    env.image = Some((png, "plot2d.png"));
    Ok(Val::Str(summary))
}

#[inline(never)]
fn eval_plot_3d(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.is_empty() || args.len() > 3 {
        return Err(EvalError::Runtime(
            "Plot3D[식, {x, xmin, xmax}, {y, ymin, ymax}] 형식으로 입력해줘".into(),
        ));
    }
    let (x_var, x_min, x_max) = if args.len() >= 2 {
        parse_plot_range(&args[1], env)?
    } else {
        ("x".to_string(), -3.0, 3.0)
    };
    let (y_var, y_min, y_max) = if args.len() == 3 {
        parse_plot_range(&args[2], env)?
    } else {
        ("y".to_string(), -3.0, 3.0)
    };
    let (summary, png) = build_plot_3d(&args[0], &x_var, x_min, x_max, &y_var, y_min, y_max)
        .ok_or_else(|| {
            EvalError::Runtime("해당 범위에서 3D 곡면을 그릴 유효한 값이 없어".into())
        })?;
    env.image = Some((png, "plot3d.png"));
    Ok(Val::Str(summary))
}

#[inline(never)]
fn eval_polar_plot(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.is_empty() || args.len() > 2 {
        return Err(EvalError::Runtime(
            "PolarPlot[r(t), {t, tmin, tmax}] 형식으로 입력해줘".into(),
        ));
    }
    let (var, t_min, t_max) = if args.len() == 2 {
        parse_plot_range(&args[1], env)?
    } else {
        ("t".to_string(), 0.0, std::f64::consts::TAU)
    };
    let (summary, png) = build_polar_plot(&args[0], &var, t_min, t_max).ok_or_else(|| {
        EvalError::Runtime("극좌표 그래프를 그릴 유효한 값이 없어".into())
    })?;
    env.image = Some((png, "polar.png"));
    Ok(Val::Str(summary))
}

#[inline(never)]
fn eval_parametric_plot(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::Runtime(
            "ParametricPlot[{x(t), y(t)}, {t, tmin, tmax}] 형식으로 입력해줘".into(),
        ));
    }
    let Expr::List(pair) = &args[0] else {
        return Err(EvalError::Runtime(
            "첫 번째 인자는 {x(t), y(t)} 리스트여야 해".into(),
        ));
    };
    if pair.len() != 2 {
        return Err(EvalError::Runtime(
            "첫 번째 인자는 {x(t), y(t)} 2개 식이어야 해".into(),
        ));
    }
    let (var, t_min, t_max) = parse_plot_range(&args[1], env)?;
    let (summary, png) =
        build_parametric_plot(&pair[0], &pair[1], &var, t_min, t_max).ok_or_else(|| {
            EvalError::Runtime("매개변수 그래프를 그릴 유효한 값이 없어".into())
        })?;
    env.image = Some((png, "parametric.png"));
    Ok(Val::Str(summary))
}

#[inline(never)]
fn eval_analyze(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.len() != 1 && args.len() != 2 {
        return Err(EvalError::Runtime(
            "Analyze[식 또는 숫자] 형식으로 입력해줘".into(),
        ));
    }
    // 1. If it evaluates to a constant number, return a rich Wolfram-style number card!
    if args.len() == 1 {
        if let Ok(Val::Num(n)) = eval_expr(&args[0], env) {
            if let Ok(i) = n.as_i512() {
                let mut lines = vec![format!("Decimal:   {i}")];
                lines.push(format!(
                    "Bits:      {} bit (popcount: {})",
                    i.mag.bit_len(),
                    i.mag.popcount()
                ));
                if let Some(hex_s) = i.mag.to_radix_string(16) {
                    let sign = if i.is_neg() { "-" } else { "" };
                    lines.push(format!("Hex:       {sign}0x{hex_s}"));
                }
                if !i.is_neg() && i.mag >= U512::TWO {
                    let is_p = i.mag.is_prime();
                    lines.push(format!("PrimeQ:    {}", if is_p { "True" } else { "False" }));
                    if let Ok(factors) = factorize_u512(i.mag, env) {
                        lines.push(format!("Factors:   {}", format_prime_factors(&factors)));
                        let mut phi = i.mag;
                        let mut prev = U512::ZERO;
                        for &p in &factors {
                            if p != prev {
                                if let Some((q, _)) = phi.div_rem(p) {
                                    if let Some(next) = q.checked_mul(p.checked_sub(U512::ONE).unwrap()) {
                                        phi = next;
                                    }
                                }
                                prev = p;
                            }
                        }
                        lines.push(format!("EulerPhi:  {phi}"));
                    }
                }
                return Ok(Val::Str(lines.join("\n")));
            }
            return Ok(Val::Str(n.format_wolfram()));
        }
    }

    // 2. Otherwise analyze as a 1-variable mathematical function + annotated plot!
    let var = if args.len() == 2 {
        match &args[1] {
            Expr::Ident(v) => v.as_str(),
            _ => "x",
        }
    } else if contains_var(&args[0], "x") {
        "x"
    } else if contains_var(&args[0], "t") {
        "t"
    } else {
        "x"
    };
    let (summary, png) = build_analyze_func(&args[0], var).ok_or_else(|| {
        EvalError::Runtime("분석할 수 없는 식이야".into())
    })?;
    env.image = Some((png, "analyze.png"));
    Ok(Val::Str(summary))
}

fn format_root_num(n: Num) -> String {
    match n {
        Num::Int(i) => i.to_string(),
        Num::Rat(p, q) => format!("{}/{}", p, q),
        Num::Float(_) => n.to_fraction_string(),
    }
}

/// Wolfram `FindRoot[eq, {x, x0}]` (full 512-bit Newton-Raphson!).
fn eval_find_root(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    let (eq_expr, var, guess_expr) = match args.len() {
        2 => {
            let Expr::List(spec) = &args[1] else {
                return Err(EvalError::Runtime(
                    "FindRoot[방정식, {변수, 초기값}] 형식으로 입력해줘".into(),
                ));
            };
            if spec.len() != 2 {
                return Err(EvalError::Runtime(
                    "FindRoot[방정식, {변수, 초기값}] 형식으로 입력해줘".into(),
                ));
            }
            let Expr::Ident(v) = &spec[0] else {
                return Err(EvalError::Runtime(
                    "변수 이름이 올바르지 않아".into(),
                ));
            };
            (&args[0], v.as_str(), &spec[1])
        }
        3 => {
            let Expr::Ident(v) = &args[1] else {
                return Err(EvalError::Runtime(
                    "FindRoot[방정식, {변수, 초기값}] 형식으로 입력해줘".into(),
                ));
            };
            (&args[0], v.as_str(), &args[2])
        }
        _ => {
            return Err(EvalError::Runtime(
                "FindRoot[방정식, {변수, 초기값}] 형식으로 입력해줘".into(),
            ))
        }
    };

    let f_expr = equation_to_zero_expr(eq_expr);
    let x0 = eval_expr(guess_expr, env)?.as_num()?.to_f512()?;
    let d_expr = diff_expr(&f_expr, var).map(simplify_expr);
    let root = newton_f512(var, &f_expr, d_expr.as_ref(), x0, env)?;
    Ok(Val::num(Num::from_f512(root)))
}

fn newton_f512(
    var: &str,
    f_expr: &Expr,
    d_expr: Option<&Expr>,
    mut x: F512,
    env: &mut Env,
) -> Result<F512, EvalError> {
    let h_diff = F512::pow10(-40)?;
    for _ in 0..40 {
        env.tick()?;
        let fx = eval_at_f512(var, f_expr, x, env)?;
        if fx.zero || fx.exp < -490 {
            return Ok(x);
        }
        let dfx = if let Some(de) = d_expr {
            eval_at_f512(var, de, x, env)?
        } else {
            let fp = eval_at_f512(var, f_expr, x.add(h_diff)?, env)?;
            let fm = eval_at_f512(var, f_expr, x.sub(h_diff)?, env)?;
            fp.sub(fm)?.div(h_diff.mul_pow2(1)?)?
        };
        if dfx.zero || dfx.exp < -480 {
            break;
        }
        let step = fx.div(dfx)?;
        let next = x.sub(step)?;
        if step.zero || step.exp < next.exp.max(0) - 490 {
            x = next;
            break;
        }
        x = next;
    }
    let final_err = eval_at_f512(var, f_expr, x, env)?;
    if !final_err.zero && final_err.exp > -100 {
        return Err(EvalError::Runtime(
            "방정식의 해를 수렴시키지 못했어".into(),
        ));
    }
    Ok(x)
}

fn is_iterator_call(args: &[Expr]) -> bool {
    (args.len() == 2 && matches!(args[1], Expr::List(_)))
        || (args.len() == 4 && matches!(args[0], Expr::Ident(_)))
}

fn parse_iterator_spec(spec: &Expr, env: &mut Env) -> Result<(String, i64, i64, i64), EvalError> {
    let Expr::List(parts) = spec else {
        return Err(EvalError::Runtime(
            "반복 범위는 {i, 시작, 끝} 형식이어야 해".into(),
        ));
    };
    match parts.as_slice() {
        [Expr::Ident(v), end_e] => {
            let end = eval_expr(end_e, env)?.as_num()?.as_i64()?;
            Ok((v.clone(), 1, end, 1))
        }
        [Expr::Ident(v), start_e, end_e] => {
            let start = eval_expr(start_e, env)?.as_num()?.as_i64()?;
            let end = eval_expr(end_e, env)?.as_num()?.as_i64()?;
            Ok((v.clone(), start, end, 1))
        }
        [Expr::Ident(v), start_e, end_e, step_e] => {
            let start = eval_expr(start_e, env)?.as_num()?.as_i64()?;
            let end = eval_expr(end_e, env)?.as_num()?.as_i64()?;
            let step = eval_expr(step_e, env)?.as_num()?.as_i64()?;
            if step == 0 {
                return Err(MathError::Domain.into());
            }
            Ok((v.clone(), start, end, step))
        }
        _ => Err(EvalError::Runtime(
            "반복 범위는 {i, 시작, 끝 [, 보폭]} 형식이어야 해".into(),
        )),
    }
}

/// Wolfram `Sum[expr, {i, a, b}]` / `Product[expr, {i, a, b}]` (and legacy 4-arg `sum(i, a, b, expr)`).
fn eval_iter_fold(args: &[Expr], env: &mut Env, is_sum: bool) -> Result<Val, EvalError> {
    let (body, var, start, end, step) = if args.len() == 2 {
        let (v, s, e, st) = parse_iterator_spec(&args[1], env)?;
        (&args[0], v, s, e, st)
    } else {
        let Expr::Ident(v) = &args[0] else {
            return Err(EvalError::NotCalculable);
        };
        let s = eval_expr(&args[1], env)?.as_num()?.as_i64()?;
        let e = eval_expr(&args[2], env)?.as_num()?.as_i64()?;
        (&args[3], v.clone(), s, e, 1)
    };

    let mut acc = if is_sum { Num::ZERO } else { Num::ONE };
    let mut cur = start;
    while (step > 0 && cur <= end) || (step < 0 && cur >= end) {
        env.tick()?;
        let mark = env.push_bind(var.clone(), Val::num(Num::from_i64(cur)));
        let res = eval_expr(body, env);
        env.pop_to(mark);
        let v = res?.as_num()?;
        acc = if is_sum { acc.add(v)? } else { acc.mul(v)? };
        match cur.checked_add(step) {
            Some(next) => cur = next,
            None => break,
        }
    }
    Ok(Val::num(acc))
}

/// Wolfram `Table[expr, {i, start, end [, step]}]`
fn eval_table(args: &[Expr], env: &mut Env) -> Result<Val, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::Runtime(
            "Table[식, {i, 시작, 끝}] 형식으로 입력해줘".into(),
        ));
    }
    let (var, start, end, step) = parse_iterator_spec(&args[1], env)?;
    let mut out = Vec::new();
    let mut cur = start;
    while (step > 0 && cur <= end) || (step < 0 && cur >= end) {
        env.tick()?;
        env.alloc_list_elems(1)?;
        let mark = env.push_bind(var.clone(), Val::num(Num::from_i64(cur)));
        let res = eval_expr(&args[0], env);
        env.pop_to(mark);
        out.push(res?);
        match cur.checked_add(step) {
            Some(next) => cur = next,
            None => break,
        }
    }
    Ok(Val::List(out))
}

fn is_builtin_fn(name: &str) -> bool {
    matches!(
        name,
        "abs"
            | "sign"
            | "sgn"
            | "floor"
            | "ceiling"
            | "ceil"
            | "round"
            | "integerpart"
            | "trunc"
            | "fractionalpart"
            | "frac"
            | "min"
            | "max"
            | "clip"
            | "clamp"
            | "lerp"
            | "sqrt"
            | "cuberoot"
            | "cbrt"
            | "surd"
            | "root"
            | "nroot"
            | "integersqrt"
            | "isqrt"
            | "power"
            | "pow"
            | "exp"
            | "exp2"
            | "ln"
            | "log"
            | "log2"
            | "log10"
            | "hypot"
            | "sin"
            | "cos"
            | "tan"
            | "arcsin"
            | "asin"
            | "arccos"
            | "acos"
            | "arctan"
            | "atan"
            | "atan2"
            | "csc"
            | "sec"
            | "cot"
            | "sinh"
            | "cosh"
            | "tanh"
            | "arcsinh"
            | "asinh"
            | "arccosh"
            | "acosh"
            | "arctanh"
            | "atanh"
            | "deg"
            | "rad"
            | "gamma"
            | "factorial"
            | "fact"
            | "factorial2"
            | "dfact"
            | "gcd"
            | "lcm"
            | "binomial"
            | "comb"
            | "ncr"
            | "perm"
            | "npr"
            | "powermod"
            | "powmod"
            | "modularinverse"
            | "modinv"
            | "mod"
            | "quotient"
            | "primeq"
            | "isprime"
            | "nextprime"
            | "prime"
            | "primepi"
            | "factorinteger"
            | "factor"
            | "divisors"
            | "eulerphi"
            | "evenq"
            | "oddq"
            | "coprimeq"
            | "fibonacci"
            | "fib"
            | "catalannumber"
            | "catalan"
            | "bitlength"
            | "bits"
            | "bitlen"
            | "digitcount"
            | "popcount"
            | "popcnt"
            | "ctz"
            | "bitand"
            | "band"
            | "bitor"
            | "bor"
            | "bitxor"
            | "bxor"
            | "xor"
            | "bitnot"
            | "bnot"
            | "bitshiftleft"
            | "shl"
            | "bitshiftright"
            | "shr"
            | "rol"
            | "ror"
            | "baseform"
            | "base"
            | "hex"
            | "bin"
            | "oct"
            | "rationalize"
            | "rat"
            | "length"
            | "len"
            | "total"
            | "sum"
            | "product"
            | "prod"
            | "mean"
            | "avg"
            | "median"
            | "variance"
            | "var"
            | "standarddeviation"
            | "std"
            | "sort"
            | "reverse"
            | "rev"
            | "range"
            | "dot"
            | "cross"
            | "norm"
            | "det"
            | "tr"
            | "transpose"
            | "inverse"
    ) || is_extra_builtin_fn(name)
}

pub(crate) fn require_arity(args: &[Val], expected: usize) -> Result<(), EvalError> {
    if args.len() != expected {
        return Err(EvalError::Runtime(
            "함수 인자 개수가 맞지 않아".into(),
        ));
    }
    Ok(())
}

pub(crate) fn collect_nums(args: &[Val]) -> Result<Vec<Num>, EvalError> {
    if args.len() == 1 {
        if let Val::List(items) = &args[0] {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(item.as_num()?);
            }
            return Ok(out);
        }
    }
    let mut out = Vec::with_capacity(args.len());
    for a in args {
        out.push(a.as_num()?);
    }
    Ok(out)
}

#[inline(never)]
fn eval_builtin_values(name: &str, args: &[Val], env: &mut Env) -> Result<Val, EvalError> {
    match name {
        // --- Basic & Rounding ---
        "abs" => {
            require_arity(args, 1)?;
            Ok(Val::num(args[0].as_num()?.abs()))
        }
        "sign" | "sgn" => {
            require_arity(args, 1)?;
            let s = match args[0].as_num()?.cmp_num(Num::ZERO) {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            };
            Ok(Val::num(Num::from_i64(s)))
        }
        "floor" => {
            require_arity(args, 1)?;
            Ok(Val::num(args[0].as_num()?.floor()?))
        }
        "ceiling" | "ceil" => {
            require_arity(args, 1)?;
            Ok(Val::num(args[0].as_num()?.ceil()?))
        }
        "round" => {
            require_arity(args, 1)?;
            Ok(Val::num(args[0].as_num()?.round()?))
        }
        "integerpart" | "trunc" => {
            require_arity(args, 1)?;
            Ok(Val::num(args[0].as_num()?.trunc()?))
        }
        "fractionalpart" | "frac" => {
            require_arity(args, 1)?;
            let n = args[0].as_num()?;
            Ok(Val::num(n.sub(n.trunc()?)?))
        }
        "min" => {
            let nums = collect_nums(args)?;
            if nums.is_empty() {
                return Err(EvalError::Runtime("인자가 비어있어".into()));
            }
            let mut best = nums[0];
            for &n in &nums[1..] {
                if n.cmp_num(best) == Ordering::Less {
                    best = n;
                }
            }
            Ok(Val::num(best))
        }
        "max" => {
            let nums = collect_nums(args)?;
            if nums.is_empty() {
                return Err(EvalError::Runtime("인자가 비어있어".into()));
            }
            let mut best = nums[0];
            for &n in &nums[1..] {
                if n.cmp_num(best) == Ordering::Greater {
                    best = n;
                }
            }
            Ok(Val::num(best))
        }
        "clip" | "clamp" => {
            require_arity(args, 3)?;
            let v = args[0].as_num()?;
            let lo = args[1].as_num()?;
            let hi = args[2].as_num()?;
            if lo.cmp_num(hi) == Ordering::Greater {
                return Err(MathError::Domain.into());
            }
            let out = if v.cmp_num(lo) == Ordering::Less {
                lo
            } else if v.cmp_num(hi) == Ordering::Greater {
                hi
            } else {
                v
            };
            Ok(Val::num(out))
        }
        "lerp" => {
            require_arity(args, 3)?;
            let a = args[0].as_num()?;
            let b = args[1].as_num()?;
            let t = args[2].as_num()?;
            Ok(Val::num(a.add(b.sub(a)?.mul(t)?)?))
        }

        // --- Roots, Powers, Logs (512-bit exact + F512!) ---
        "sqrt" => {
            require_arity(args, 1)?;
            Ok(Val::num(args[0].as_num()?.sqrt()?))
        }
        "cuberoot" | "cbrt" => {
            require_arity(args, 1)?;
            Ok(Val::num(args[0].as_num()?.cbrt()?))
        }
        "surd" | "nroot" | "root" => {
            require_arity(args, 2)?;
            // Wolfram `Surd[x, n]` / `nroot(x, n)` vs `root(n, x)`
            let (x_val, n_val) = if name == "root" {
                (args[1].as_num()?, args[0].as_num()?)
            } else {
                (args[0].as_num()?, args[1].as_num()?)
            };
            if let Ok(k) = n_val.as_u32() {
                if let Some(exact) = x_val.try_exact_root(k)? {
                    return Ok(Val::num(exact));
                }
            }
            let nf = n_val.to_f512()?;
            if nf.is_zero() {
                return Err(MathError::DivByZero.into());
            }
            let xf = x_val.to_f512()?;
            let inv_n = F512::ONE.div(nf)?;
            if xf.is_neg() {
                if let Ok(k) = n_val.as_u32() {
                    if (k & 1) == 1 {
                        return Ok(Val::num(Num::from_f512(xf.abs().pow(inv_n)?.neg())));
                    }
                }
                return Err(MathError::Domain.into());
            }
            Ok(Val::num(Num::from_f512(xf.pow(inv_n)?)))
        }
        "integersqrt" | "isqrt" => {
            require_arity(args, 1)?;
            let u = args[0].as_num()?.as_nonneg_u512()?;
            Ok(Val::num(Num::from_u512(u.isqrt())))
        }
        "power" | "pow" => {
            require_arity(args, 2)?;
            Ok(Val::num(args[0].as_num()?.pow(args[1].as_num()?)?))
        }
        "exp" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.exp()?)))
        }
        "exp2" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_i64(2).pow(args[0].as_num()?)?))
        }
        "ln" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.ln()?)))
        }
        "log" => match args.len() {
            1 => Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.ln()?))),
            2 => {
                // Wolfram `Log[base, x]`
                let base = args[0].as_num()?;
                let x = args[1].as_num()?;
                if let (Ok(bu), Ok(xu)) = (base.as_nonneg_u512(), x.as_nonneg_u512()) {
                    if let Some(exact) = exact_int_log(bu, xu) {
                        return Ok(Val::num(Num::from_u64(exact as u64)));
                    }
                }
                let bf = base.to_f512()?;
                let xf = x.to_f512()?;
                let denom = bf.ln()?;
                if denom.is_zero() {
                    return Err(MathError::Domain.into());
                }
                Ok(Val::num(Num::from_f512(xf.ln()?.div(denom)?)))
            }
            _ => Err(EvalError::Runtime(
                "Log는 인자 1개 또는 2개가 필요해".into(),
            )),
        },
        "log2" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?;
            if let Ok(u) = x.as_nonneg_u512() {
                if !u.is_zero() && u.popcount() == 1 {
                    return Ok(Val::num(Num::from_u64(u.trailing_zeros() as u64)));
                }
            }
            Ok(Val::num(Num::from_f512(x.to_f512()?.log2()?)))
        }
        "log10" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?;
            if let Ok(u) = x.as_nonneg_u512() {
                if let Some(exact) = exact_int_log(U512::from_u64(10), u) {
                    return Ok(Val::num(Num::from_u64(exact as u64)));
                }
            }
            Ok(Val::num(Num::from_f512(x.to_f512()?.log10()?)))
        }
        "hypot" => {
            require_arity(args, 2)?;
            let a = args[0].as_num()?;
            let b = args[1].as_num()?;
            Ok(Val::num(a.mul(a)?.add(b.mul(b)?)?.sqrt()?))
        }

        // --- 512-bit Trig & Hyperbolic (with exact special angles!) ---
        "sin" => {
            require_arity(args, 1)?;
            Ok(Val::num(eval_sin(args[0].as_num()?.to_f512()?)?))
        }
        "cos" => {
            require_arity(args, 1)?;
            Ok(Val::num(eval_cos(args[0].as_num()?.to_f512()?)?))
        }
        "tan" => {
            require_arity(args, 1)?;
            Ok(Val::num(eval_tan(args[0].as_num()?.to_f512()?)?))
        }
        "arcsin" | "asin" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.asin()?)))
        }
        "arccos" | "acos" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.acos()?)))
        }
        "arctan" | "atan" => match args.len() {
            1 => Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.atan()?))),
            2 => {
                // Wolfram `ArcTan[x, y]` = atan2(y, x)
                let x = args[0].as_num()?.to_f512()?;
                let y = args[1].as_num()?.to_f512()?;
                Ok(Val::num(Num::from_f512(F512::atan2(y, x)?)))
            }
            _ => Err(EvalError::Runtime(
                "ArcTan은 인자 1개 또는 2개가 필요해".into(),
            )),
        },
        "atan2" => {
            require_arity(args, 2)?;
            let y = args[0].as_num()?.to_f512()?;
            let x = args[1].as_num()?.to_f512()?;
            Ok(Val::num(Num::from_f512(F512::atan2(y, x)?)))
        }
        "csc" => {
            require_arity(args, 1)?;
            let s = eval_sin(args[0].as_num()?.to_f512()?)?;
            Ok(Val::num(Num::ONE.div(s)?))
        }
        "sec" => {
            require_arity(args, 1)?;
            let c = eval_cos(args[0].as_num()?.to_f512()?)?;
            Ok(Val::num(Num::ONE.div(c)?))
        }
        "cot" => {
            require_arity(args, 1)?;
            let x = args[0].as_num()?.to_f512()?;
            let s = eval_sin(x)?;
            let c = eval_cos(x)?;
            Ok(Val::num(c.div(s)?))
        }
        "sinh" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.sinh()?)))
        }
        "cosh" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.cosh()?)))
        }
        "tanh" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.tanh()?)))
        }
        "arcsinh" | "asinh" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.asinh()?)))
        }
        "arccosh" | "acosh" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.acosh()?)))
        }
        "arctanh" | "atanh" => {
            require_arity(args, 1)?;
            Ok(Val::num(Num::from_f512(args[0].as_num()?.to_f512()?.atanh()?)))
        }
        "deg" => {
            require_arity(args, 1)?;
            let r = args[0].as_num()?.to_f512()?;
            Ok(Val::num(Num::from_f512(
                r.mul(F512::from_u64(180))?.div(F512::PI)?,
            )))
        }
        "rad" => {
            require_arity(args, 1)?;
            let d = args[0].as_num()?.to_f512()?;
            Ok(Val::num(Num::from_f512(
                d.mul(F512::PI)?.div(F512::from_u64(180))?,
            )))
        }

        // --- Gamma, Factorials, Combinatorics, Number Theory ---
        "gamma" => {
            require_arity(args, 1)?;
            let n = args[0].as_num()?;
            if let Ok(k) = n.as_u32() {
                if k == 0 {
                    return Err(MathError::Domain.into());
                }
                return Ok(Val::num(eval_factorial(Num::from_u64((k - 1) as u64))?));
            }
            Ok(Val::num(Num::from_f512(n.to_f512()?.gamma()?)))
        }
        "factorial" | "fact" => {
            require_arity(args, 1)?;
            Ok(Val::num(eval_factorial(args[0].as_num()?)?))
        }
        "factorial2" | "dfact" => {
            require_arity(args, 1)?;
            Ok(Val::num(eval_double_factorial(args[0].as_num()?)?))
        }
        "gcd" => {
            let nums = collect_nums(args)?;
            if nums.len() < 2 {
                return Err(EvalError::Runtime(
                    "GCD는 최소 2개 인자가 필요해".into(),
                ));
            }
            let mut g = nums[0].as_i512()?.mag;
            for &n in &nums[1..] {
                g = U512::gcd(g, n.as_i512()?.mag);
            }
            Ok(Val::num(Num::from_u512(g)))
        }
        "lcm" => {
            let nums = collect_nums(args)?;
            if nums.len() < 2 {
                return Err(EvalError::Runtime(
                    "LCM은 최소 2개 인자가 필요해".into(),
                ));
            }
            let mut l = nums[0].as_i512()?.mag;
            for &n in &nums[1..] {
                l = U512::lcm(l, n.as_i512()?.mag).ok_or(MathError::BitWidthOverflow)?;
            }
            Ok(Val::num(Num::from_u512(l)))
        }
        "binomial" | "comb" | "ncr" => {
            require_arity(args, 2)?;
            let n = args[0].as_num()?.as_u32()?;
            let r = args[1].as_num()?.as_u32()?;
            if n > 10_000 {
                return Err(MathError::Overflow.into());
            }
            let v = U512::comb(n, r).ok_or(MathError::BitWidthOverflow)?;
            Ok(Val::num(Num::from_u512(v)))
        }
        "perm" | "npr" => {
            require_arity(args, 2)?;
            let n = args[0].as_num()?.as_u32()?;
            let r = args[1].as_num()?.as_u32()?;
            if n > 10_000 {
                return Err(MathError::Overflow.into());
            }
            let v = U512::perm(n, r).ok_or(MathError::BitWidthOverflow)?;
            Ok(Val::num(Num::from_u512(v)))
        }
        "powermod" | "powmod" => {
            require_arity(args, 3)?;
            let base = args[0].as_num()?.as_i512()?;
            let exp = args[1].as_num()?.as_nonneg_u512()?;
            let m = args[2].as_num()?.as_nonneg_u512()?;
            if m.is_zero() {
                return Err(MathError::DivByZero.into());
            }
            let m_i = I512::from_u512(m);
            let (_, mut b_mod) = base.div_rem_trunc(m_i).ok_or(MathError::DivByZero)?;
            if b_mod.is_neg() {
                b_mod = b_mod.checked_add(m_i).ok_or(MathError::BitWidthOverflow)?;
            }
            let res = U512::pow_mod(b_mod.mag, exp, m).ok_or(MathError::DivByZero)?;
            Ok(Val::num(Num::from_u512(res)))
        }
        "modularinverse" | "modinv" => {
            require_arity(args, 2)?;
            let a = args[0].as_num()?.as_i512()?;
            let m = args[1].as_num()?.as_nonneg_u512()?;
            let inv = I512::mod_inv(a, m).ok_or(MathError::Domain)?;
            Ok(Val::num(Num::from_u512(inv)))
        }
        "mod" => {
            require_arity(args, 2)?;
            Ok(Val::num(args[0].as_num()?.modulo(args[1].as_num()?)?))
        }
        "quotient" => {
            require_arity(args, 2)?;
            Ok(Val::num(args[0].as_num()?.idiv(args[1].as_num()?)?))
        }
        "primeq" | "isprime" => {
            require_arity(args, 1)?;
            let i = args[0].as_num()?.as_i512()?;
            Ok(Val::Bool(!i.is_neg() && i.mag.is_prime()))
        }
        "evenq" => {
            require_arity(args, 1)?;
            let i = args[0].as_num()?.as_i512()?;
            Ok(Val::Bool(i.mag.is_even()))
        }
        "oddq" => {
            require_arity(args, 1)?;
            let i = args[0].as_num()?.as_i512()?;
            Ok(Val::Bool(!i.mag.is_even()))
        }
        "coprimeq" => {
            require_arity(args, 2)?;
            let a = args[0].as_num()?.as_i512()?.mag;
            let b = args[1].as_num()?.as_i512()?.mag;
            Ok(Val::Bool(U512::gcd(a, b).is_one()))
        }
        "nextprime" => {
            require_arity(args, 1)?;
            let i = args[0].as_num()?.as_i512()?;
            if i.is_neg() || i.mag < U512::TWO {
                return Ok(Val::num(Num::from_i64(2)));
            }
            // Wolfram `NextPrime[n]` returns strictly > n
            let mut cur = i.mag.checked_add_u64(1).ok_or(MathError::BitWidthOverflow)?;
            if cur == U512::TWO {
                return Ok(Val::num(Num::from_i64(2)));
            }
            if cur.is_even() {
                cur = cur.checked_add_u64(1).ok_or(MathError::BitWidthOverflow)?;
            }
            for _ in 0..4096 {
                env.tick()?;
                if cur.is_prime() {
                    return Ok(Val::num(Num::from_u512(cur)));
                }
                cur = cur.checked_add_u64(2).ok_or(MathError::BitWidthOverflow)?;
            }
            Err(EvalError::Runtime(
                "다음 소수 탐색 한도를 초과했어".into(),
            ))
        }
        "prime" => {
            require_arity(args, 1)?;
            let k = args[0].as_num()?.as_u32()?;
            if k == 0 || k > 50_000 {
                return Err(MathError::Domain.into());
            }
            Ok(Val::num(Num::from_u64(nth_prime(k, env)?)))
        }
        "primepi" => {
            require_arity(args, 1)?;
            let n = args[0].as_num()?.as_i64()?;
            if n < 2 {
                return Ok(Val::num(Num::ZERO));
            }
            if n > 200_000 {
                return Err(MathError::Overflow.into());
            }
            Ok(Val::num(Num::from_u64(count_primes(n as usize))))
        }
        "factorinteger" | "factor" => {
            require_arity(args, 1)?;
            let u = args[0].as_num()?.as_nonneg_u512()?;
            if u < U512::TWO {
                return Err(MathError::Domain.into());
            }
            let factors = factorize_u512(u, env)?;
            Ok(Val::Str(format_prime_factors(&factors)))
        }
        "divisors" => {
            require_arity(args, 1)?;
            let u = args[0].as_num()?.as_nonneg_u512()?;
            if u.is_zero() {
                return Err(MathError::Domain.into());
            }
            if u.is_one() {
                return Ok(Val::List(vec![Val::num(Num::ONE)]));
            }
            let factors = factorize_u512(u, env)?;
            let divs = divisors_from_factors(&factors, env)?;
            Ok(Val::List(
                divs.into_iter()
                    .map(|d| Val::num(Num::from_u512(d)))
                    .collect(),
            ))
        }
        "eulerphi" => {
            require_arity(args, 1)?;
            let u = args[0].as_num()?.as_nonneg_u512()?;
            if u.is_zero() {
                return Err(MathError::Domain.into());
            }
            if u.is_one() {
                return Ok(Val::num(Num::ONE));
            }
            let factors = factorize_u512(u, env)?;
            let mut phi = u;
            let mut prev = U512::ZERO;
            for p in factors {
                if p != prev {
                    let (q, _) = phi.div_rem(p).ok_or(MathError::DivByZero)?;
                    let p_minus_1 = p.checked_sub(U512::ONE).unwrap();
                    phi = q.checked_mul(p_minus_1).ok_or(MathError::BitWidthOverflow)?;
                    prev = p;
                }
            }
            Ok(Val::num(Num::from_u512(phi)))
        }
        "fibonacci" | "fib" => {
            require_arity(args, 1)?;
            let n = args[0].as_num()?.as_u32()?;
            let f = U512::fib(n).ok_or(MathError::BitWidthOverflow)?;
            Ok(Val::num(Num::from_u512(f)))
        }
        "catalannumber" | "catalan" => {
            require_arity(args, 1)?;
            let n = args[0].as_num()?.as_u32()?;
            if n > 250 {
                return Err(MathError::BitWidthOverflow.into());
            }
            let c = U512::comb(2 * n, n).ok_or(MathError::BitWidthOverflow)?;
            let (q, _) = c
                .div_rem_u64((n as u64) + 1)
                .ok_or(MathError::DivByZero)?;
            Ok(Val::num(Num::from_u512(q)))
        }

        // --- Bitwise & Base Formatting ---
        "bitlength" | "bits" | "bitlen" => {
            require_arity(args, 1)?;
            let i = args[0].as_num()?.as_i512()?;
            Ok(Val::num(Num::from_u64(i.mag.bit_len() as u64)))
        }
        "digitcount" | "popcount" | "popcnt" => {
            require_arity(args, 1)?;
            let u = args[0].as_num()?.as_nonneg_u512()?;
            Ok(Val::num(Num::from_u64(u.popcount() as u64)))
        }
        "ctz" => {
            require_arity(args, 1)?;
            let i = args[0].as_num()?.as_i512()?;
            Ok(Val::num(Num::from_u64(i.mag.trailing_zeros() as u64)))
        }
        "bitand" | "band" => {
            require_arity(args, 2)?;
            eval_binop(BinOp::BitAnd, args[0].clone(), args[1].clone())
        }
        "bitor" | "bor" => {
            require_arity(args, 2)?;
            eval_binop(BinOp::BitOr, args[0].clone(), args[1].clone())
        }
        "bitxor" | "bxor" | "xor" => {
            require_arity(args, 2)?;
            eval_binop(BinOp::BitXor, args[0].clone(), args[1].clone())
        }
        "bitnot" | "bnot" => {
            require_arity(args, 1)?;
            let i = args[0].as_num()?.as_i512()?;
            Ok(Val::num(Num::Int(
                i.bit_not().ok_or(MathError::BitWidthOverflow)?,
            )))
        }
        "bitshiftleft" | "shl" => {
            require_arity(args, 2)?;
            eval_binop(BinOp::Shl, args[0].clone(), args[1].clone())
        }
        "bitshiftright" | "shr" => {
            require_arity(args, 2)?;
            eval_binop(BinOp::Shr, args[0].clone(), args[1].clone())
        }
        "rol" | "ror" => {
            if args.len() != 2 && args.len() != 3 {
                return Err(EvalError::Runtime(
                    "rol/ror(값, 시프트 [, 비트폭]) 형식으로 입력해줘".into(),
                ));
            }
            let val = args[0].as_num()?.as_nonneg_u512()?;
            let shift = args[1].as_num()?.as_u32()?;
            let width = if args.len() == 3 {
                args[2].as_num()?.as_u32()?
            } else {
                512
            };
            if width == 0 || width > 512 {
                return Err(MathError::Domain.into());
            }
            let mask = U512::ONE
                .checked_shl(width)
                .unwrap()
                .checked_sub(U512::ONE)
                .unwrap();
            let masked = I512::from_u512(val)
                .bit_and(I512::from_u512(mask))
                .unwrap()
                .mag;
            let k = shift % width;
            if k == 0 {
                return Ok(Val::num(Num::from_u512(masked)));
            }
            let (left, right) = if name == "rol" {
                (k, width - k)
            } else {
                (width - k, k)
            };
            let hi = masked.checked_shl(left).unwrap_or(U512::ZERO);
            let lo = masked.shr(right);
            let combined = I512::from_u512(hi)
                .bit_or(I512::from_u512(lo))
                .unwrap()
                .bit_and(I512::from_u512(mask))
                .unwrap();
            Ok(Val::num(Num::Int(combined)))
        }
        "hex" => {
            require_arity(args, 1)?;
            let i = args[0].as_num()?.as_i512()?;
            let s = i.mag.to_radix_string(16).ok_or(MathError::Domain)?;
            Ok(Val::Str(if i.is_neg() {
                format!("-0x{s}")
            } else {
                format!("0x{s}")
            }))
        }
        "bin" => {
            require_arity(args, 1)?;
            let i = args[0].as_num()?.as_i512()?;
            let s = i.mag.to_radix_string(2).ok_or(MathError::Domain)?;
            Ok(Val::Str(if i.is_neg() {
                format!("-0b{s}")
            } else {
                format!("0b{s}")
            }))
        }
        "oct" => {
            require_arity(args, 1)?;
            let i = args[0].as_num()?.as_i512()?;
            let s = i.mag.to_radix_string(8).ok_or(MathError::Domain)?;
            Ok(Val::Str(if i.is_neg() {
                format!("-0o{s}")
            } else {
                format!("0o{s}")
            }))
        }
        "baseform" | "base" => {
            require_arity(args, 2)?;
            let i = args[0].as_num()?.as_i512()?;
            let radix = args[1].as_num()?.as_u32()?;
            let s = i.mag.to_radix_string(radix).ok_or(MathError::Domain)?;
            Ok(Val::Str(if i.is_neg() { format!("-{s}") } else { s }))
        }
        "rationalize" | "rat" => {
            require_arity(args, 1)?;
            Ok(Val::Str(args[0].as_num()?.to_fraction_string()))
        }

        // --- Lists, Statistics, Linear Algebra ---
        "length" | "len" => {
            require_arity(args, 1)?;
            match &args[0] {
                Val::List(a) => Ok(Val::num(Num::from_u64(a.len() as u64))),
                Val::Str(s) => Ok(Val::num(Num::from_u64(s.len() as u64))),
                _ => Err(EvalError::Runtime(
                    "Length는 리스트에 사용할 수 있어".into(),
                )),
            }
        }
        "total" | "sum" => {
            let nums = collect_nums(args)?;
            let mut acc = Num::ZERO;
            for n in nums {
                acc = acc.add(n)?;
            }
            Ok(Val::num(acc))
        }
        "product" | "prod" => {
            let nums = collect_nums(args)?;
            let mut acc = Num::ONE;
            for n in nums {
                acc = acc.mul(n)?;
            }
            Ok(Val::num(acc))
        }
        "mean" | "avg" => {
            let nums = collect_nums(args)?;
            if nums.is_empty() {
                return Err(EvalError::Runtime("인자가 비어있어".into()));
            }
            let mut acc = Num::ZERO;
            for &n in &nums {
                acc = acc.add(n)?;
            }
            Ok(Val::num(acc.div(Num::from_u64(nums.len() as u64))?))
        }
        "median" => {
            let mut nums = collect_nums(args)?;
            if nums.is_empty() {
                return Err(EvalError::Runtime("인자가 비어있어".into()));
            }
            nums.sort_by(|a, b| a.cmp_num(*b));
            let mid = nums.len() / 2;
            if nums.len() % 2 == 1 {
                Ok(Val::num(nums[mid]))
            } else {
                Ok(Val::num(
                    nums[mid - 1].add(nums[mid])?.div(Num::from_i64(2))?,
                ))
            }
        }
        "variance" | "var" | "standarddeviation" | "std" => {
            let nums = collect_nums(args)?;
            if nums.is_empty() {
                return Err(EvalError::Runtime("인자가 비어있어".into()));
            }
            let mut sum = Num::ZERO;
            for &n in &nums {
                sum = sum.add(n)?;
            }
            let n_cnt = Num::from_u64(nums.len() as u64);
            let mean = sum.div(n_cnt)?;
            let mut sq = Num::ZERO;
            for &x in &nums {
                let d = x.sub(mean)?;
                sq = sq.add(d.mul(d)?)?;
            }
            let variance = sq.div(n_cnt)?;
            if matches!(name, "variance" | "var") {
                Ok(Val::num(variance))
            } else {
                Ok(Val::num(variance.sqrt()?))
            }
        }
        "sort" => {
            let mut nums = collect_nums(args)?;
            env.alloc_list_elems(nums.len())?;
            nums.sort_by(|a, b| a.cmp_num(*b));
            Ok(Val::List(nums.into_iter().map(Val::num).collect()))
        }
        "reverse" | "rev" => {
            require_arity(args, 1)?;
            let Val::List(mut a) = args[0].clone() else {
                return Err(EvalError::Runtime(
                    "Reverse는 리스트에 사용할 수 있어".into(),
                ));
            };
            env.alloc_list_elems(a.len())?;
            a.reverse();
            Ok(Val::List(a))
        }
        "range" => {
            // Wolfram `Range[n]` = {1..n}, `Range[a, b]` = {a..=b}, `Range[a, b, step]`
            let (start, end, step) = match args.len() {
                1 => (1i64, args[0].as_num()?.as_i64()?, 1i64),
                2 => (args[0].as_num()?.as_i64()?, args[1].as_num()?.as_i64()?, 1i64),
                3 => (
                    args[0].as_num()?.as_i64()?,
                    args[1].as_num()?.as_i64()?,
                    args[2].as_num()?.as_i64()?,
                ),
                _ => {
                    return Err(EvalError::Runtime(
                        "Range[끝] 또는 Range[시작, 끝 [, 보폭]] 형식으로 입력해줘"
                            .into(),
                    ))
                }
            };
            if step == 0 {
                return Err(MathError::Domain.into());
            }
            let mut out = Vec::new();
            let mut cur = start;
            while (step > 0 && cur <= end) || (step < 0 && cur >= end) {
                env.alloc_list_elems(1)?;
                out.push(Val::num(Num::from_i64(cur)));
                match cur.checked_add(step) {
                    Some(next) => cur = next,
                    None => break,
                }
            }
            Ok(Val::List(out))
        }
        "dot" => {
            require_arity(args, 2)?;
            let (Val::List(a), Val::List(b)) = (&args[0], &args[1]) else {
                return Err(EvalError::Runtime(
                    "Dot은 두 리스트가 필요해".into(),
                ));
            };
            if a.len() != b.len() {
                return Err(EvalError::Runtime(
                    "두 벡터의 길이가 같아야 해".into(),
                ));
            }
            let mut acc = Num::ZERO;
            for (x, y) in a.iter().zip(b.iter()) {
                acc = acc.add(x.as_num()?.mul(y.as_num()?)?)?;
            }
            Ok(Val::num(acc))
        }
        "cross" => {
            require_arity(args, 2)?;
            let (Val::List(a), Val::List(b)) = (&args[0], &args[1]) else {
                return Err(EvalError::Runtime(
                    "Cross는 두 3차원 벡터가 필요해".into(),
                ));
            };
            if a.len() != 3 || b.len() != 3 {
                return Err(EvalError::Runtime(
                    "Cross는 길이 3 벡터만 지원해".into(),
                ));
            }
            let (a0, a1, a2) = (a[0].as_num()?, a[1].as_num()?, a[2].as_num()?);
            let (b0, b1, b2) = (b[0].as_num()?, b[1].as_num()?, b[2].as_num()?);
            Ok(Val::List(vec![
                Val::num(a1.mul(b2)?.sub(a2.mul(b1)?)?),
                Val::num(a2.mul(b0)?.sub(a0.mul(b2)?)?),
                Val::num(a0.mul(b1)?.sub(a1.mul(b0)?)?),
            ]))
        }
        "norm" => {
            require_arity(args, 1)?;
            let nums = collect_nums(args)?;
            let mut sq = Num::ZERO;
            for n in nums {
                sq = sq.add(n.mul(n)?)?;
            }
            Ok(Val::num(sq.sqrt()?))
        }
        "det" => {
            require_arity(args, 1)?;
            eval_det(&args[0])
        }
        "tr" => {
            require_arity(args, 1)?;
            let m = parse_matrix(&args[0], true)?;
            let mut acc = Num::ZERO;
            for (i, row) in m.iter().enumerate() {
                acc = acc.add(row[i])?;
            }
            Ok(Val::num(acc))
        }
        "transpose" => {
            require_arity(args, 1)?;
            let m = parse_matrix(&args[0], false)?;
            let rows = m.len();
            let cols = m[0].len();
            env.alloc_list_elems(rows * cols)?;
            let mut out = Vec::with_capacity(cols);
            for c in 0..cols {
                let mut col_vec = Vec::with_capacity(rows);
                for row in &m {
                    col_vec.push(Val::num(row[c]));
                }
                out.push(Val::List(col_vec));
            }
            Ok(Val::List(out))
        }
        "inverse" => {
            require_arity(args, 1)?;
            eval_matrix_inverse(&args[0], env)
        }
        other if is_extra_builtin_fn(other) => eval_extra_builtin(other, args, env),
        _ => Err(EvalError::NotCalculable),
    }
}

/// Detects exact multiples of `π / 12` in 512-bit precision (`k mod 24`).
fn exact_pi_12_slot(x: F512) -> Option<i32> {
    if x.exp > 40 {
        return None;
    }
    let step = F512::PI.div(F512::from_u64(12)).ok()?;
    let ratio = x.div(step).ok()?;
    let k_f = ratio.round().ok()?;
    let diff = ratio.sub(k_f).ok()?;
    if !diff.zero && diff.exp > -450 {
        return None;
    }
    let k = k_f.to_i64_checked()?;
    Some(k.rem_euclid(24) as i32)
}

fn eval_sin(x: F512) -> Result<Num, EvalError> {
    if let Some(slot) = exact_pi_12_slot(x) {
        return Ok(match slot {
            0 | 12 => Num::ZERO,
            2 | 10 => Num::from_rat(I512::ONE, U512::TWO)?,
            6 => Num::ONE,
            14 | 22 => Num::from_rat(I512::from_i64(-1), U512::TWO)?,
            18 => Num::from_i64(-1),
            _ => Num::from_f512(x.sin()?),
        });
    }
    Ok(Num::from_f512(x.sin()?))
}

fn eval_cos(x: F512) -> Result<Num, EvalError> {
    if let Some(slot) = exact_pi_12_slot(x) {
        return Ok(match slot {
            0 => Num::ONE,
            4 | 20 => Num::from_rat(I512::ONE, U512::TWO)?,
            6 | 18 => Num::ZERO,
            8 | 16 => Num::from_rat(I512::from_i64(-1), U512::TWO)?,
            12 => Num::from_i64(-1),
            _ => Num::from_f512(x.cos()?),
        });
    }
    Ok(Num::from_f512(x.cos()?))
}

fn eval_tan(x: F512) -> Result<Num, EvalError> {
    if let Some(slot) = exact_pi_12_slot(x) {
        return match slot {
            0 | 12 => Ok(Num::ZERO),
            3 | 15 => Ok(Num::ONE),
            9 | 21 => Ok(Num::from_i64(-1)),
            6 | 18 => Err(MathError::Domain.into()),
            _ => Ok(Num::from_f512(x.tan()?)),
        };
    }
    Ok(Num::from_f512(x.tan()?))
}

fn eval_factorial(n: Num) -> Result<Num, EvalError> {
    if let Ok(k) = n.as_u32() {
        if let Some(exact) = U512::factorial(k) {
            return Ok(Num::from_u512(exact));
        }
        if k <= 10_000 {
            let mut acc = F512::ONE;
            for i in 2..=k as u64 {
                acc = acc.mul(F512::from_u64(i))?;
            }
            return Ok(Num::from_f512(acc));
        }
        return Err(MathError::Overflow.into());
    }
    // Non-integer / negative real factorial via 512-bit Gamma(n + 1)!
    let f = n.to_f512()?;
    Ok(Num::from_f512(f.add(F512::ONE)?.gamma()?))
}

fn eval_double_factorial(n: Num) -> Result<Num, EvalError> {
    let k = n.as_u32()?;
    if let Some(exact) = U512::double_factorial(k) {
        return Ok(Num::from_u512(exact));
    }
    if k <= 20_000 {
        let mut acc = F512::ONE;
        let mut i = k as u64;
        while i > 1 {
            acc = acc.mul(F512::from_u64(i))?;
            i -= 2;
        }
        return Ok(Num::from_f512(acc));
    }
    Err(MathError::Overflow.into())
}

fn exact_int_log(base: U512, x: U512) -> Option<u32> {
    if base <= U512::ONE || x.is_zero() {
        return None;
    }
    let mut cur = x;
    let mut exp = 0u32;
    while !cur.is_one() {
        let (q, r) = cur.div_rem(base)?;
        if !r.is_zero() {
            return None;
        }
        cur = q;
        exp += 1;
    }
    Some(exp)
}

fn nth_prime(k: u32, env: &mut Env) -> Result<u64, EvalError> {
    let kf = k as f64;
    let limit = if k < 6 {
        15
    } else {
        (kf * (kf.ln() + kf.ln().ln()) + 3.0) as usize + 16
    };
    let mut is_comp = vec![false; limit + 1];
    let mut count = 0u32;
    for p in 2..=limit {
        if !is_comp[p] {
            count += 1;
            if count == k {
                return Ok(p as u64);
            }
            let mut m = p.saturating_mul(p);
            while m <= limit {
                is_comp[m] = true;
                m += p;
            }
        }
        if p % 4096 == 0 {
            env.tick()?;
        }
    }
    Err(MathError::Overflow.into())
}

fn count_primes(limit: usize) -> u64 {
    let mut is_comp = vec![false; limit + 1];
    let mut count = 0u64;
    for p in 2..=limit {
        if !is_comp[p] {
            count += 1;
            let mut m = p.saturating_mul(p);
            while m <= limit {
                is_comp[m] = true;
                m += p;
            }
        }
    }
    count
}

pub(crate) fn factorize_u512(mut n: U512, env: &mut Env) -> Result<Vec<U512>, EvalError> {
    let mut factors = Vec::new();
    let mut d = 2u64;
    while d * d <= 1_000_000 {
        while let Some((q, r)) = n.div_rem_u64(d) {
            if r == 0 {
                env.alloc_list_elems(1)?;
                factors.push(U512::from_u64(d));
                n = q;
            } else {
                break;
            }
        }
        if n.is_one() {
            return Ok(factors);
        }
        d += if d == 2 { 1 } else { 2 };
    }

    let mut stack = vec![n];
    while let Some(cur) = stack.pop() {
        env.tick()?;
        if cur.is_one() {
            continue;
        }
        if cur.is_prime() {
            env.alloc_list_elems(1)?;
            factors.push(cur);
            continue;
        }
        let divisor = pollard_rho(cur, env)?;
        let (other, _) = cur.div_rem(divisor).ok_or(MathError::DivByZero)?;
        stack.push(divisor);
        stack.push(other);
    }
    factors.sort();
    Ok(factors)
}

fn format_prime_factors(factors: &[U512]) -> String {
    let mut out = Vec::new();
    let mut i = 0;
    while i < factors.len() {
        let p = factors[i];
        let mut cnt = 1u32;
        while i + (cnt as usize) < factors.len() && factors[i + (cnt as usize)] == p {
            cnt += 1;
        }
        if cnt == 1 {
            out.push(p.to_string());
        } else {
            out.push(format!("{p}^{cnt}"));
        }
        i += cnt as usize;
    }
    out.join(" * ")
}

fn divisors_from_factors(factors: &[U512], env: &mut Env) -> Result<Vec<U512>, EvalError> {
    let mut divs = vec![U512::ONE];
    let mut i = 0;
    while i < factors.len() {
        let p = factors[i];
        let mut cnt = 1usize;
        while i + cnt < factors.len() && factors[i + cnt] == p {
            cnt += 1;
        }
        let prev_len = divs.len();
        let mut p_pow = U512::ONE;
        for _ in 0..cnt {
            p_pow = p_pow.checked_mul(p).ok_or(MathError::BitWidthOverflow)?;
            env.alloc_list_elems(prev_len)?;
            for j in 0..prev_len {
                let d = divs[j]
                    .checked_mul(p_pow)
                    .ok_or(MathError::BitWidthOverflow)?;
                divs.push(d);
            }
        }
        i += cnt;
    }
    divs.sort();
    Ok(divs)
}

fn pollard_rho(n: U512, env: &mut Env) -> Result<U512, EvalError> {
    if n.is_even() {
        return Ok(U512::TWO);
    }
    for c_val in 1u64..64 {
        let c = U512::from_u64(c_val);
        let mut x = U512::TWO;
        let mut y = U512::TWO;
        let mut d = U512::ONE;
        while d.is_one() {
            env.tick()?;
            let step = |v: U512| -> U512 {
                let sq = U512::mul_mod(v, v, n).unwrap();
                let (_, c_mod) = c.div_rem(n).unwrap();
                let gap = n.checked_sub(c_mod).unwrap();
                if sq >= gap {
                    sq.checked_sub(gap).unwrap()
                } else {
                    sq.checked_add(c_mod).unwrap()
                }
            };
            x = step(x);
            y = step(step(y));
            let diff = if x >= y {
                x.checked_sub(y).unwrap()
            } else {
                y.checked_sub(x).unwrap()
            };
            d = U512::gcd(diff, n);
        }
        if d != n {
            return Ok(d);
        }
    }
    Err(EvalError::Runtime(
        "소인수분해 탐색 한도를 초과했어".into(),
    ))
}

pub(crate) fn parse_matrix(v: &Val, require_square: bool) -> Result<Vec<Vec<Num>>, EvalError> {
    let Val::List(rows) = v else {
        return Err(EvalError::Runtime(
            "2차원 행렬(리스트의 리스트)이 필요해".into(),
        ));
    };
    let r_len = rows.len();
    if r_len == 0 || r_len > 16 {
        return Err(EvalError::Runtime(
            "행렬 크기는 1~16 사이여야 해".into(),
        ));
    }
    let mut m = Vec::with_capacity(r_len);
    let mut c_len = None;
    for row in rows {
        let Val::List(cols) = row else {
            return Err(EvalError::Runtime(
                "2차원 행렬(리스트의 리스트)이 필요해".into(),
            ));
        };
        if cols.is_empty() || cols.len() > 16 {
            return Err(EvalError::Runtime(
                "행렬 크기는 1~16 사이여야 해".into(),
            ));
        }
        if let Some(expected) = c_len {
            if cols.len() != expected {
                return Err(EvalError::Runtime(
                    "모든 행의 열 개수가 같아야 해".into(),
                ));
            }
        } else {
            c_len = Some(cols.len());
        }
        let mut r = Vec::with_capacity(cols.len());
        for c in cols {
            r.push(c.as_num()?);
        }
        m.push(r);
    }
    if require_square && c_len != Some(r_len) {
        return Err(EvalError::Runtime(
            "정사각 행렬이 필요해".into(),
        ));
    }
    Ok(m)
}

fn eval_det(v: &Val) -> Result<Val, EvalError> {
    let mut m = parse_matrix(v, true)?;
    let n = m.len();
    let mut det = Num::ONE;
    for col in 0..n {
        let mut pivot = col;
        while pivot < n && m[pivot][col].is_zero() {
            pivot += 1;
        }
        if pivot == n {
            return Ok(Val::num(Num::ZERO));
        }
        if pivot != col {
            m.swap(col, pivot);
            det = det.neg();
        }
        let p = m[col][col];
        det = det.mul(p)?;
        let pivot_row = m[col].clone();
        for row in m.iter_mut().skip(col + 1) {
            if row[col].is_zero() {
                continue;
            }
            let factor = row[col].div(p)?;
            for (dst, &pv) in row[(col + 1)..n]
                .iter_mut()
                .zip(&pivot_row[(col + 1)..n])
            {
                let sub = factor.mul(pv)?;
                *dst = dst.sub(sub)?;
            }
        }
    }
    Ok(Val::num(det))
}

/// Exact Gauss-Jordan matrix inverse over `Num` (`Int`/`Rat`/`F512`).
pub(crate) fn eval_matrix_inverse(v: &Val, env: &mut Env) -> Result<Val, EvalError> {
    let a = parse_matrix(v, true)?;
    let n = a.len();
    env.alloc_list_elems(n * n)?;
    let mut aug: Vec<Vec<Num>> = (0..n)
        .map(|i| {
            let mut row = Vec::with_capacity(2 * n);
            row.extend_from_slice(&a[i]);
            for j in 0..n {
                row.push(if i == j { Num::ONE } else { Num::ZERO });
            }
            row
        })
        .collect();

    for col in 0..n {
        let mut pivot = col;
        while pivot < n && aug[pivot][col].is_zero() {
            pivot += 1;
        }
        if pivot == n {
            return Err(EvalError::Runtime(
                "역행렬이 존재하지 않는 특이 행렬이야".into(),
            ));
        }
        if pivot != col {
            aug.swap(col, pivot);
        }
        let p = aug[col][col];
        for cell in aug[col].iter_mut() {
            *cell = cell.div(p)?;
        }
        let pivot_row = aug[col].clone();
        for (row_idx, row) in aug.iter_mut().enumerate() {
            if row_idx == col || row[col].is_zero() {
                continue;
            }
            let factor = row[col];
            for (dst, &pv) in row.iter_mut().zip(pivot_row.iter()) {
                *dst = dst.sub(factor.mul(pv)?)?;
            }
        }
    }

    let out = aug
        .into_iter()
        .map(|row| Val::List(row[n..].iter().copied().map(Val::num).collect()))
        .collect();
    Ok(Val::List(out))
}
