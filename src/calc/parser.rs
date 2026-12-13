//! Ultra-fast calculability pre-filter, Wolfram Alpha lexer, AST, and Pratt parser.
//!
//! Optimized for Discord command routing: non-math messages (Korean/English/mentions/URLs)
//! are rejected in nanoseconds with zero heap allocation before any tokenizing happens.

use super::int512::{I512, U512};
use super::num::Num;

pub const MAX_INPUT_LEN: usize = 2048;
const MAX_PARSE_DEPTH: usize = 48;

/// Single-pass, zero-allocation fast pre-filter.
pub fn is_maybe_calculable(input: &str) -> bool {
    let s = input.trim();
    let bytes = s.as_bytes();
    let len = bytes.len();
    if len == 0 || len > MAX_INPUT_LEN {
        return false;
    }

    // Quick reject Discord mentions / channels / custom emojis (`<@`, `<#`, `<:`).
    if len >= 2 && bytes[0] == b'<' && matches!(bytes[1], b'@' | b'#' | b':') {
        return false;
    }

    let mut has_digit = false;
    let mut has_math_sym = false;
    let mut has_space = false;
    let mut paren: i32 = 0;
    let mut bracket: i32 = 0;
    let mut brace: i32 = 0;

    let mut i = 0;
    while i < len {
        let b = bytes[i];
        if b < 0x80 {
            match b {
                b'0'..=b'9' => has_digit = true,
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => {}
                b' ' | b'\t' | b'\n' | b'\r' => has_space = true,
                b'(' => {
                    paren += 1;
                    has_math_sym = true;
                }
                b')' => {
                    paren -= 1;
                    if paren < 0 {
                        return false;
                    }
                    has_math_sym = true;
                }
                b'[' => {
                    bracket += 1;
                    has_math_sym = true;
                }
                b']' => {
                    bracket -= 1;
                    if bracket < 0 {
                        return false;
                    }
                    has_math_sym = true;
                }
                b'{' => {
                    brace += 1;
                    has_math_sym = true;
                }
                b'}' => {
                    brace -= 1;
                    if brace < 0 {
                        return false;
                    }
                    has_math_sym = true;
                }
                b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'!' | b'~' | b'&' | b'|' | b'<'
                | b'>' | b'=' | b'?' | b':' | b';' | b',' | b'.' => {
                    has_math_sym = true;
                }
                _ => return false,
            }
            i += 1;
        } else {
            // Allow only a tiny fixed set of UTF-8 math symbols; reject Hangul and all other
            // non-ASCII text immediately on the very first byte.
            let rem = &bytes[i..];
            let step = if rem.starts_with("×".as_bytes())
                || rem.starts_with("÷".as_bytes())
                || rem.starts_with("²".as_bytes())
                || rem.starts_with("³".as_bytes())
                || rem.starts_with("°".as_bytes())
                || rem.starts_with("π".as_bytes())
                || rem.starts_with("Π".as_bytes())
                || rem.starts_with("τ".as_bytes())
                || rem.starts_with("Τ".as_bytes())
                || rem.starts_with("φ".as_bytes())
                || rem.starts_with("Φ".as_bytes())
            {
                2
            } else if rem.starts_with("−".as_bytes())
                || rem.starts_with("√".as_bytes())
                || rem.starts_with("∞".as_bytes())
                || rem.starts_with("→".as_bytes())
                || rem.starts_with("≤".as_bytes())
                || rem.starts_with("≥".as_bytes())
                || rem.starts_with("≠".as_bytes())
            {
                3
            } else {
                return false;
            };
            has_math_sym = true;
            i += step;
        }
    }

    if paren != 0 || bracket != 0 || brace != 0 {
        return false;
    }

    if !has_digit && !has_math_sym {
        if has_space {
            return false;
        }
        return is_builtin_const(s);
    }

    true
}

pub fn is_builtin_const(name: &str) -> bool {
    const CONSTS: &[&str] = &[
        "pi",
        "e",
        "tau",
        "phi",
        "goldenratio",
        "eulergamma",
        "ln2",
        "ln10",
        "sqrt2",
        "degree",
        "u512max",
        "u512_max",
        "i512max",
        "i512_max",
        "i512min",
        "i512_min",
        "true",
        "false",
    ];
    CONSTS.iter().any(|&c| c.eq_ignore_ascii_case(name))
}

#[derive(Clone, Debug)]
enum TokKind {
    Num(Num),
    Ident(String), // always ASCII-lowercased
    Plus,
    Minus,
    Star,
    Slash,
    SlashSlash,
    SlashDot, // `/.` Wolfram ReplaceAll
    Percent,
    Caret,
    CaretCaret,
    Bang,
    Tilde,
    Amp,
    Pipe,
    AmpAmp,
    PipePipe,
    Eq,
    ColonEq, // `:=` Wolfram SetDelayed
    EqEq,
    BangEq,
    Lt,
    Le,
    Gt,
    Ge,
    Shl,
    Shr,
    Arrow, // `->` or `→`
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Semi,
    Colon,
    Question,
    SqrtSym,
    DegreeSym,
    Sup2,
    Sup3,
    Eof,
}

#[derive(Clone, Debug)]
struct Tok {
    kind: TokKind,
    newline_before: bool,
}

fn lex(input: &str) -> Option<Vec<Tok>> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut toks: Vec<Tok> = Vec::with_capacity((len / 2).max(8));
    let mut newline_before = false;

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' => {
                i += 1;
                continue;
            }
            b'\n' => {
                newline_before = true;
                i += 1;
                continue;
            }
            _ => {}
        }

        // Wolfram comment `(* ... *)` or C block comment `/* ... */`
        if (b == b'(' || b == b'/') && i + 1 < len && bytes[i + 1] == b'*' {
            let close_first = b'*';
            let close_second = if b == b'(' { b')' } else { b'/' };
            i += 2;
            let mut closed = false;
            while i + 1 < len {
                if bytes[i] == b'\n' {
                    newline_before = true;
                }
                if bytes[i] == close_first && bytes[i + 1] == close_second {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return None;
            }
            continue;
        }

        let nl = newline_before;
        newline_before = false;

        // Number literals (0x / 0b / 0o / decimal / float)
        if b.is_ascii_digit() || (b == b'.' && i + 1 < len && bytes[i + 1].is_ascii_digit()) {
            let num = lex_number(bytes, &mut i)?;
            toks.push(Tok {
                kind: TokKind::Num(num),
                newline_before: nl,
            });
            continue;
        }

        // Identifiers (including Wolfram pattern `x_` suffix)
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let lower = input[start..i].to_ascii_lowercase();
            toks.push(Tok {
                kind: TokKind::Ident(lower),
                newline_before: nl,
            });
            continue;
        }

        // Unicode math symbols
        if b >= 0x80 {
            let rem = &bytes[i..];
            let (kind, step) = if rem.starts_with("×".as_bytes()) {
                (TokKind::Star, 2)
            } else if rem.starts_with("÷".as_bytes()) {
                (TokKind::Slash, 2)
            } else if rem.starts_with("²".as_bytes()) {
                (TokKind::Sup2, 2)
            } else if rem.starts_with("³".as_bytes()) {
                (TokKind::Sup3, 2)
            } else if rem.starts_with("°".as_bytes()) {
                (TokKind::DegreeSym, 2)
            } else if rem.starts_with("π".as_bytes()) || rem.starts_with("Π".as_bytes()) {
                (TokKind::Ident("pi".into()), 2)
            } else if rem.starts_with("τ".as_bytes()) || rem.starts_with("Τ".as_bytes()) {
                (TokKind::Ident("tau".into()), 2)
            } else if rem.starts_with("φ".as_bytes()) || rem.starts_with("Φ".as_bytes()) {
                (TokKind::Ident("phi".into()), 2)
            } else if rem.starts_with("−".as_bytes()) {
                (TokKind::Minus, 3)
            } else if rem.starts_with("√".as_bytes()) {
                (TokKind::SqrtSym, 3)
            } else if rem.starts_with("∞".as_bytes()) {
                (TokKind::Ident("infinity".into()), 3)
            } else if rem.starts_with("→".as_bytes()) {
                (TokKind::Arrow, 3)
            } else if rem.starts_with("≤".as_bytes()) {
                (TokKind::Le, 3)
            } else if rem.starts_with("≥".as_bytes()) {
                (TokKind::Ge, 3)
            } else if rem.starts_with("≠".as_bytes()) {
                (TokKind::BangEq, 3)
            } else {
                return None;
            };
            i += step;
            toks.push(Tok {
                kind,
                newline_before: nl,
            });
            continue;
        }

        let next = bytes.get(i + 1).copied();
        let (kind, step) = match (b, next) {
            (b'*', Some(b'*')) => (TokKind::Caret, 2),
            (b'/', Some(b'/')) => (TokKind::SlashSlash, 2),
            (b'/', Some(b'.')) => (TokKind::SlashDot, 2),
            (b'^', Some(b'^')) => (TokKind::CaretCaret, 2),
            (b'&', Some(b'&')) => (TokKind::AmpAmp, 2),
            (b'|', Some(b'|')) => (TokKind::PipePipe, 2),
            (b':', Some(b'=')) => (TokKind::ColonEq, 2),
            (b'=', Some(b'=')) => (TokKind::EqEq, 2),
            (b'!', Some(b'=')) => (TokKind::BangEq, 2),
            (b'-', Some(b'>')) => (TokKind::Arrow, 2),
            (b'<', Some(b'<')) => (TokKind::Shl, 2),
            (b'>', Some(b'>')) => (TokKind::Shr, 2),
            (b'<', Some(b'=')) => (TokKind::Le, 2),
            (b'>', Some(b'=')) => (TokKind::Ge, 2),
            (b'+', _) => (TokKind::Plus, 1),
            (b'-', _) => (TokKind::Minus, 1),
            (b'*', _) => (TokKind::Star, 1),
            (b'/', _) => (TokKind::Slash, 1),
            (b'%', _) => (TokKind::Percent, 1),
            (b'^', _) => (TokKind::Caret, 1),
            (b'!', _) => (TokKind::Bang, 1),
            (b'~', _) => (TokKind::Tilde, 1),
            (b'&', _) => (TokKind::Amp, 1),
            (b'|', _) => (TokKind::Pipe, 1),
            (b'=', _) => (TokKind::Eq, 1),
            (b'<', _) => (TokKind::Lt, 1),
            (b'>', _) => (TokKind::Gt, 1),
            (b'(', _) => (TokKind::LParen, 1),
            (b')', _) => (TokKind::RParen, 1),
            (b'[', _) => (TokKind::LBracket, 1),
            (b']', _) => (TokKind::RBracket, 1),
            (b'{', _) => (TokKind::LBrace, 1),
            (b'}', _) => (TokKind::RBrace, 1),
            (b',', _) => (TokKind::Comma, 1),
            (b';', _) => (TokKind::Semi, 1),
            (b':', _) => (TokKind::Colon, 1),
            (b'?', _) => (TokKind::Question, 1),
            _ => return None,
        };
        i += step;
        toks.push(Tok {
            kind,
            newline_before: nl,
        });
    }

    toks.push(Tok {
        kind: TokKind::Eof,
        newline_before: true,
    });
    Some(toks)
}

fn lex_number(bytes: &[u8], i: &mut usize) -> Option<Num> {
    let len = bytes.len();
    if bytes[*i] == b'0' && *i + 1 < len {
        let radix = match bytes[*i + 1] {
            b'x' | b'X' => Some(16),
            b'b' | b'B' => Some(2),
            b'o' | b'O' => Some(8),
            _ => None,
        };
        if let Some(r) = radix {
            *i += 2;
            let start = *i;
            while *i < len {
                let c = bytes[*i];
                let ok = match r {
                    16 => c.is_ascii_hexdigit() || c == b'_',
                    2 => c == b'0' || c == b'1' || c == b'_',
                    8 => (b'0'..=b'7').contains(&c) || c == b'_',
                    _ => false,
                };
                if ok {
                    *i += 1;
                } else {
                    break;
                }
            }
            if *i < len && (bytes[*i].is_ascii_alphanumeric() || bytes[*i] == b'_') {
                return None;
            }
            let slice = std::str::from_utf8(&bytes[start..*i]).ok()?;
            let u = U512::parse_radix(slice, r)?;
            return Some(Num::Int(I512::from_u512(u)));
        }
    }

    let start = *i;
    while *i < len && (bytes[*i].is_ascii_digit() || bytes[*i] == b'_') {
        *i += 1;
    }
    if *i < len && bytes[*i] == b'.' {
        *i += 1;
        while *i < len && (bytes[*i].is_ascii_digit() || bytes[*i] == b'_') {
            *i += 1;
        }
    }
    if *i < len && matches!(bytes[*i], b'e' | b'E') {
        let mut j = *i + 1;
        if j < len && matches!(bytes[j], b'+' | b'-') {
            j += 1;
        }
        if j < len && bytes[j].is_ascii_digit() {
            *i = j;
            while *i < len && (bytes[*i].is_ascii_digit() || bytes[*i] == b'_') {
                *i += 1;
            }
        }
    }

    let slice = std::str::from_utf8(&bytes[start..*i]).ok()?;
    Num::parse_decimal(slice)
}

// --- AST ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Pos,
    LNot,
    BitNot,
    Sqrt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    IDiv,
    Rem,
    Pow,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LAnd,
    LOr,
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Assign {
        name: String,
        value: Expr,
    },
    FunDef {
        name: String,
        params: Vec<String>,
        body: Expr,
    },
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub enum Expr {
    Num(Num),
    Ident(String),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Fact(Box<Expr>),
    DoubleFact(Box<Expr>),
    Degree(Box<Expr>),
    Ternary {
        cond: Box<Expr>,
        then_br: Box<Expr>,
        else_br: Box<Expr>,
    },
    /// Function call: `f(a, b)` (`bracket == false`) or Wolfram `f[a, b]` (`bracket == true`).
    Call {
        name: String,
        args: Vec<Expr>,
        bracket: bool,
    },
    List(Vec<Expr>),
    /// 1-based Wolfram `Part`: `list[[idx]]`, or 0-based `expr[idx]`.
    Index {
        target: Box<Expr>,
        index: Box<Expr>,
        one_based: bool,
    },
    /// Rule `lhs -> rhs`
    Rule(Box<Expr>, Box<Expr>),
    /// Substitution `expr /. rule_or_list`
    ReplaceAll(Box<Expr>, Box<Expr>),
}

pub fn parse_program(input: &str) -> Option<Vec<Stmt>> {
    if !is_maybe_calculable(input) {
        return None;
    }
    let toks = lex(input)?;
    let mut parser = Parser {
        toks,
        pos: 0,
        depth: 0,
    };
    let stmts = parser.parse_stmts()?;
    if stmts.is_empty() || !matches!(parser.peek().kind, TokKind::Eof) {
        return None;
    }
    Some(stmts)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> &Tok {
        self.toks
            .get(self.pos)
            .unwrap_or_else(|| self.toks.last().unwrap())
    }

    fn peek_at(&self, offset: usize) -> &Tok {
        self.toks
            .get(self.pos + offset)
            .unwrap_or_else(|| self.toks.last().unwrap())
    }

    fn bump(&mut self) -> Tok {
        let t = self.peek().clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }

    fn enter(&mut self) -> Option<()> {
        self.depth += 1;
        if self.depth > MAX_PARSE_DEPTH {
            return None;
        }
        Some(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    fn skip_semis(&mut self) {
        while matches!(self.peek().kind, TokKind::Semi) {
            self.bump();
        }
    }

    fn parse_stmts(&mut self) -> Option<Vec<Stmt>> {
        let mut stmts = Vec::new();
        loop {
            self.skip_semis();
            if matches!(self.peek().kind, TokKind::Eof) {
                break;
            }
            let stmt = self.parse_stmt()?;
            stmts.push(stmt);
            if matches!(self.peek().kind, TokKind::Semi) {
                self.bump();
            } else if matches!(self.peek().kind, TokKind::Eof) || self.peek().newline_before {
                // Valid separator
            } else {
                return None;
            }
        }
        Some(stmts)
    }

    fn parse_stmt(&mut self) -> Option<Stmt> {
        self.enter()?;
        let res = self.parse_stmt_inner();
        self.leave();
        res
    }

    fn parse_stmt_inner(&mut self) -> Option<Stmt> {
        // Function definition: `f[x_, y_] := expr`, `f[x_] = expr`, `f(x) = expr`, `f(x) := expr`
        if let Some(fdef) = self.try_parse_fun_def() {
            return Some(fdef);
        }
        // Variable assignment: `x = expr` or `x := expr`
        if let Some(assign) = self.try_parse_assign() {
            return Some(assign);
        }
        let expr = self.parse_expr(false)?;
        Some(Stmt::Expr(expr))
    }

    fn try_parse_fun_def(&mut self) -> Option<Stmt> {
        let saved = self.pos;
        let name = match &self.peek().kind {
            TokKind::Ident(s) => s.clone(),
            _ => return None,
        };
        let (close_tok, open_ok) = match self.peek_at(1).kind {
            TokKind::LParen => (TokKind::RParen, true),
            TokKind::LBracket => (TokKind::RBracket, true),
            _ => (TokKind::Eof, false),
        };
        if !open_ok {
            return None;
        }
        self.pos += 2;
        let mut params = Vec::new();
        if std::mem::discriminant(&self.peek().kind) != std::mem::discriminant(&close_tok) {
            loop {
                match &self.peek().kind {
                    TokKind::Ident(s) => {
                        // Accept Wolfram pattern parameter `x_` -> `x`
                        let clean = s.trim_end_matches('_');
                        if clean.is_empty() {
                            self.pos = saved;
                            return None;
                        }
                        params.push(clean.to_string());
                        self.pos += 1;
                    }
                    _ => {
                        self.pos = saved;
                        return None;
                    }
                }
                if matches!(self.peek().kind, TokKind::Comma) {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        if std::mem::discriminant(&self.peek().kind) != std::mem::discriminant(&close_tok)
            || !matches!(self.peek_at(1).kind, TokKind::Eq | TokKind::ColonEq)
        {
            self.pos = saved;
            return None;
        }
        self.pos += 2; // consume close bracket/paren and `=` / `:=`
        let body = match self.parse_expr(false) {
            Some(e) => e,
            None => {
                self.pos = saved;
                return None;
            }
        };
        Some(Stmt::FunDef { name, params, body })
    }

    fn try_parse_assign(&mut self) -> Option<Stmt> {
        let saved = self.pos;
        let name = match &self.peek().kind {
            TokKind::Ident(s) => s.clone(),
            _ => return None,
        };
        if !matches!(self.peek_at(1).kind, TokKind::Eq | TokKind::ColonEq) {
            return None;
        }
        self.pos += 2;
        let value = match self.parse_expr(false) {
            Some(e) => e,
            None => {
                self.pos = saved;
                return None;
            }
        };
        Some(Stmt::Assign { name, value })
    }

    fn parse_expr(&mut self, allow_single_eq: bool) -> Option<Expr> {
        self.enter()?;
        let res = self.parse_replace_all(allow_single_eq);
        self.leave();
        res
    }

    /// Lowest precedence: Wolfram replacement `expr /. rule`
    fn parse_replace_all(&mut self, allow_single_eq: bool) -> Option<Expr> {
        let mut lhs = self.parse_rule(allow_single_eq)?;
        while matches!(self.peek().kind, TokKind::SlashDot) {
            self.bump();
            let rhs = self.parse_rule(allow_single_eq)?;
            lhs = Expr::ReplaceAll(Box::new(lhs), Box::new(rhs));
        }
        Some(lhs)
    }

    /// Rule operator: `x -> 5`
    fn parse_rule(&mut self, allow_single_eq: bool) -> Option<Expr> {
        let lhs = self.parse_ternary(allow_single_eq)?;
        if matches!(self.peek().kind, TokKind::Arrow) {
            self.bump();
            let rhs = self.parse_rule(allow_single_eq)?;
            return Some(Expr::Rule(Box::new(lhs), Box::new(rhs)));
        }
        Some(lhs)
    }

    fn parse_ternary(&mut self, allow_single_eq: bool) -> Option<Expr> {
        let cond = self.parse_binop(1, allow_single_eq)?;
        if matches!(self.peek().kind, TokKind::Question) {
            self.bump();
            let then_br = self.parse_expr(allow_single_eq)?;
            if !matches!(self.bump().kind, TokKind::Colon) {
                return None;
            }
            let else_br = self.parse_ternary(allow_single_eq)?;
            return Some(Expr::Ternary {
                cond: Box::new(cond),
                then_br: Box::new(then_br),
                else_br: Box::new(else_br),
            });
        }
        Some(cond)
    }

    fn peek_binop(&self, allow_single_eq: bool) -> Option<(BinOp, u8)> {
        Some(match &self.peek().kind {
            TokKind::PipePipe => (BinOp::LOr, 1),
            TokKind::AmpAmp => (BinOp::LAnd, 2),
            TokKind::Pipe => (BinOp::BitOr, 3),
            TokKind::CaretCaret => (BinOp::BitXor, 4),
            TokKind::Ident(s) if s == "xor" => (BinOp::BitXor, 4),
            TokKind::Amp => (BinOp::BitAnd, 5),
            TokKind::EqEq => (BinOp::Eq, 6),
            TokKind::Eq if allow_single_eq => (BinOp::Eq, 6),
            TokKind::BangEq => (BinOp::Ne, 6),
            TokKind::Lt => (BinOp::Lt, 7),
            TokKind::Le => (BinOp::Le, 7),
            TokKind::Gt => (BinOp::Gt, 7),
            TokKind::Ge => (BinOp::Ge, 7),
            TokKind::Shl => (BinOp::Shl, 8),
            TokKind::Shr => (BinOp::Shr, 8),
            TokKind::Plus => (BinOp::Add, 9),
            TokKind::Minus => (BinOp::Sub, 9),
            TokKind::Star => (BinOp::Mul, 10),
            TokKind::Slash => (BinOp::Div, 10),
            TokKind::SlashSlash => (BinOp::IDiv, 10),
            TokKind::Percent => (BinOp::Rem, 10),
            _ => return None,
        })
    }

    fn parse_binop(&mut self, min_prec: u8, allow_single_eq: bool) -> Option<Expr> {
        let mut lhs = self.parse_unary()?;
        loop {
            if let Some((op, prec)) = self.peek_binop(allow_single_eq) {
                if prec < min_prec {
                    break;
                }
                self.bump();
                let rhs = self.parse_binop(prec + 1, allow_single_eq)?;
                lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
                continue;
            }
            // Implicit multiplication on same line: `2pi`, `2(3+4)`, `(1+2)(3+4)`, `2 sin(x)`, `30 Degree`
            if min_prec <= 10 && !self.peek().newline_before && self.prev_can_implicit_mul() {
                let starts_rhs = match &self.peek().kind {
                    TokKind::LParen | TokKind::SqrtSym => true,
                    TokKind::Ident(s) if s != "xor" => true,
                    _ => false,
                };
                if starts_rhs {
                    let rhs = self.parse_binop(11, allow_single_eq)?;
                    lhs = Expr::Binary(BinOp::Mul, Box::new(lhs), Box::new(rhs));
                    continue;
                }
            }
            break;
        }
        Some(lhs)
    }

    fn prev_can_implicit_mul(&self) -> bool {
        if self.pos == 0 {
            return false;
        }
        matches!(
            self.toks[self.pos - 1].kind,
            TokKind::Num(_)
                | TokKind::RParen
                | TokKind::RBracket
                | TokKind::Bang
                | TokKind::Sup2
                | TokKind::Sup3
                | TokKind::DegreeSym
        )
    }

    fn parse_unary(&mut self) -> Option<Expr> {
        let op = match self.peek().kind {
            TokKind::Minus => Some(UnaryOp::Neg),
            TokKind::Plus => Some(UnaryOp::Pos),
            TokKind::Bang => Some(UnaryOp::LNot),
            TokKind::Tilde => Some(UnaryOp::BitNot),
            TokKind::SqrtSym => Some(UnaryOp::Sqrt),
            _ => None,
        };
        if let Some(op) = op {
            self.bump();
            let inner = self.parse_unary()?;
            return Some(Expr::Unary(op, Box::new(inner)));
        }
        self.parse_pow()
    }

    fn parse_pow(&mut self) -> Option<Expr> {
        let lhs = self.parse_postfix()?;
        if matches!(self.peek().kind, TokKind::Caret) {
            self.bump();
            let rhs = self.parse_unary()?;
            return Some(Expr::Binary(BinOp::Pow, Box::new(lhs), Box::new(rhs)));
        }
        Some(lhs)
    }

    fn parse_postfix(&mut self) -> Option<Expr> {
        let mut expr = self.parse_primary()?;
        loop {
            match self.peek().kind {
                TokKind::LBracket if !self.peek().newline_before => {
                    // Wolfram 1-based Part `expr[[i]]` vs 0-based `expr[i]`
                    if matches!(self.peek_at(1).kind, TokKind::LBracket) {
                        self.bump();
                        self.bump();
                        let idx = self.parse_expr(false)?;
                        if !matches!(self.bump().kind, TokKind::RBracket)
                            || !matches!(self.bump().kind, TokKind::RBracket)
                        {
                            return None;
                        }
                        expr = Expr::Index {
                            target: Box::new(expr),
                            index: Box::new(idx),
                            one_based: true,
                        };
                    } else {
                        self.bump();
                        let idx = self.parse_expr(false)?;
                        if !matches!(self.bump().kind, TokKind::RBracket) {
                            return None;
                        }
                        expr = Expr::Index {
                            target: Box::new(expr),
                            index: Box::new(idx),
                            one_based: false,
                        };
                    }
                }
                TokKind::Bang if !self.peek().newline_before => {
                    self.bump();
                    if matches!(self.peek().kind, TokKind::Bang) && !self.peek().newline_before {
                        self.bump();
                        expr = Expr::DoubleFact(Box::new(expr));
                    } else {
                        expr = Expr::Fact(Box::new(expr));
                    }
                }
                TokKind::DegreeSym => {
                    self.bump();
                    expr = Expr::Degree(Box::new(expr));
                }
                TokKind::Sup2 => {
                    self.bump();
                    expr = Expr::Binary(
                        BinOp::Pow,
                        Box::new(expr),
                        Box::new(Expr::Num(Num::from_i64(2))),
                    );
                }
                TokKind::Sup3 => {
                    self.bump();
                    expr = Expr::Binary(
                        BinOp::Pow,
                        Box::new(expr),
                        Box::new(Expr::Num(Num::from_i64(3))),
                    );
                }
                _ => break,
            }
        }
        Some(expr)
    }

    fn parse_call_args(&mut self, bracket: bool) -> Option<Vec<Expr>> {
        let (open_ok, close_disc) = if bracket {
            (
                matches!(self.bump().kind, TokKind::LBracket),
                std::mem::discriminant(&TokKind::RBracket),
            )
        } else {
            (
                matches!(self.bump().kind, TokKind::LParen),
                std::mem::discriminant(&TokKind::RParen),
            )
        };
        if !open_ok {
            return None;
        }
        let mut args = Vec::new();
        if std::mem::discriminant(&self.peek().kind) != close_disc {
            loop {
                // Inside call arguments, allow single `=` as equation (e.g. `Solve[2x + 1 = 5, x]`).
                args.push(self.parse_expr(true)?);
                if matches!(self.peek().kind, TokKind::Comma) {
                    self.bump();
                    if std::mem::discriminant(&self.peek().kind) == close_disc {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        if std::mem::discriminant(&self.bump().kind) != close_disc {
            return None;
        }
        Some(args)
    }

    fn parse_list(&mut self, brace: bool) -> Option<Expr> {
        self.bump(); // consume `{` or `[`
        let close_disc = if brace {
            std::mem::discriminant(&TokKind::RBrace)
        } else {
            std::mem::discriminant(&TokKind::RBracket)
        };
        let mut elems = Vec::new();
        if std::mem::discriminant(&self.peek().kind) != close_disc {
            loop {
                elems.push(self.parse_expr(false)?);
                if matches!(self.peek().kind, TokKind::Comma) {
                    self.bump();
                    if std::mem::discriminant(&self.peek().kind) == close_disc {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        if std::mem::discriminant(&self.bump().kind) != close_disc {
            return None;
        }
        Some(Expr::List(elems))
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        match self.peek().kind.clone() {
            TokKind::Num(n) => {
                self.bump();
                Some(Expr::Num(n))
            }
            TokKind::Ident(s) => {
                if s == "xor" {
                    return None;
                }
                self.bump();
                if !self.peek().newline_before {
                    if matches!(self.peek().kind, TokKind::LParen) {
                        let args = self.parse_call_args(false)?;
                        return Some(Expr::Call {
                            name: s,
                            args,
                            bracket: false,
                        });
                    }
                    // Wolfram `f[x]` (but NOT `a[[1]]`, which is handled in `parse_postfix`!)
                    if matches!(self.peek().kind, TokKind::LBracket)
                        && !matches!(self.peek_at(1).kind, TokKind::LBracket)
                    {
                        let args = self.parse_call_args(true)?;
                        return Some(Expr::Call {
                            name: s,
                            args,
                            bracket: true,
                        });
                    }
                }
                // Fused Wolfram-Alpha shorthand like `sinh7t` -> `sinh(7 * t)`, `sin2x` -> `sin(2 * x)`
                if let Some(call) = try_split_fused_unary(&s) {
                    return Some(call);
                }
                // Space-separated unary math call like `sinh 7t` or `sin x`
                if !self.peek().newline_before && is_shorthand_unary_fn(&s) {
                    let starts_arg = matches!(
                        &self.peek().kind,
                        TokKind::Num(_) | TokKind::SqrtSym | TokKind::Ident(_)
                    );
                    if starts_arg && !matches!(&self.peek().kind, TokKind::Ident(n) if n == "xor") {
                        let arg = self.parse_shorthand_arg()?;
                        return Some(Expr::Call {
                            name: s,
                            args: vec![arg],
                            bracket: false,
                        });
                    }
                }
                Some(Expr::Ident(s))
            }
            TokKind::LParen => {
                self.bump();
                let inner = self.parse_expr(false)?;
                if !matches!(self.bump().kind, TokKind::RParen) {
                    return None;
                }
                Some(inner)
            }
            TokKind::LBrace => self.parse_list(true),
            TokKind::LBracket => self.parse_list(false),
            _ => None,
        }
    }

    /// Parses a tight shorthand function argument (`7t`, `2pi`, `x^2`) without consuming `+`, `-`, `*`, `/`.
    fn parse_shorthand_arg(&mut self) -> Option<Expr> {
        let mut lhs = self.parse_unary()?;
        while !self.peek().newline_before && self.prev_can_implicit_mul() {
            let starts_rhs = match &self.peek().kind {
                TokKind::LParen | TokKind::SqrtSym => true,
                TokKind::Ident(s) if s != "xor" => true,
                _ => false,
            };
            if !starts_rhs {
                break;
            }
            let rhs = self.parse_unary()?;
            lhs = Expr::Binary(BinOp::Mul, Box::new(lhs), Box::new(rhs));
        }
        Some(lhs)
    }
}

/// Unary math functions that accept Wolfram-Alpha-style shorthand (`sin x`, `sinh7t`, `sinh 7t`).
fn is_shorthand_unary_fn(name: &str) -> bool {
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "csc"
            | "sec"
            | "cot"
            | "sinh"
            | "cosh"
            | "tanh"
            | "asin"
            | "acos"
            | "atan"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "asinh"
            | "acosh"
            | "atanh"
            | "arcsinh"
            | "arccosh"
            | "arctanh"
            | "exp"
            | "ln"
            | "sqrt"
    )
}

/// Splits fused shorthand like `sinh7t` -> `sinh(7 * t)` or `sin2x` -> `sin(2 * x)`.
/// Requires a digit immediately after the function prefix so English words (`cost`, `since`) never match.
fn try_split_fused_unary(ident: &str) -> Option<Expr> {
    // Preserve exact built-in names containing digits
    if matches!(
        ident,
        "exp2" | "sqrt2" | "ln2" | "ln10" | "log2" | "log10" | "atan2" | "factorial2"
    ) {
        return None;
    }
    const PREFIXES: &[&str] = &[
        "arcsinh", "arccosh", "arctanh", "arcsin", "arccos", "arctan", "asinh", "acosh", "atanh",
        "sinh", "cosh", "tanh", "asin", "acos", "atan", "sin", "cos", "tan", "csc", "sec", "cot",
        "exp", "ln", "sqrt",
    ];
    for &p in PREFIXES {
        if let Some(rest) = ident.strip_prefix(p) {
            if rest.as_bytes().first().is_some_and(|b| b.is_ascii_digit()) {
                let mut toks = lex(rest)?;
                toks.push(Tok {
                    kind: TokKind::Eof,
                    newline_before: false,
                });
                let mut sub = Parser {
                    toks,
                    pos: 0,
                    depth: 0,
                };
                let arg = sub.parse_expr(false)?;
                if matches!(sub.peek().kind, TokKind::Eof) {
                    return Some(Expr::Call {
                        name: p.to_string(),
                        args: vec![arg],
                        bracket: false,
                    });
                }
            }
        }
    }
    None
}
