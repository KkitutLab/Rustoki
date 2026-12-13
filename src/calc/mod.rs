//! Self-contained, 512-bit (`U512`/`I512`/`F512`) Wolfram-Alpha-style calculation engine.

pub mod eval;
pub mod float512;
pub mod int512;
pub mod num;
pub mod parser;
pub mod symbolic;

#[cfg(test)]
mod tests;

use eval::{eval_program, EvalError};
use parser::parse_program;

/// Evaluates a math expression and returns the raw formatted result (without markdown fences).
/// Returns `None` in nanoseconds for non-calculable text.
pub fn evaluate_raw(input: &str) -> Option<String> {
    let stmts = parse_program(input)?;
    match eval_program(&stmts) {
        Ok(out) => out,
        Err(EvalError::NotCalculable) => None,
        Err(EvalError::Runtime(msg)) => Some(msg),
    }
}

/// Evaluates a math expression and formats valid results inside a Discord code block.
pub fn evaluate(input: &str) -> Option<String> {
    let stmts = parse_program(input)?;
    match eval_program(&stmts) {
        Ok(Some(res)) => Some(format!("```\n{}\n```", res)),
        Ok(None) => None,
        Err(EvalError::NotCalculable) => None,
        Err(EvalError::Runtime(msg)) => Some(format!("```\n{}\n```", msg)),
    }
}
