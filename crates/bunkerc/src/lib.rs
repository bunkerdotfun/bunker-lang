//! bunkerc: BunkerLang (`.bunker`) to a Pinocchio program for Solana.
//!
//! lexer → parser (ast) → check (ir: names, types, account checks, the PQ rules) → codegen (Rust)
//! and idl (JSON).

pub mod ast;
pub mod b58;
pub mod check;
pub mod codegen;
pub mod diag;
pub mod idl;
pub mod ir;
pub mod lexer;
pub mod parser;

use diag::{Diag, Span};
use ir::Target;

/// Parses `src`.
pub fn parse(src: &str) -> Result<ast::Program, Diag> {
    let toks = lexer::lex(src)?;
    parser::Parser::new(toks).program()
}

/// Parses and checks `src`. The program's address is `id`, else its `id "..."`, else all zeros
/// (enough to check, not to deploy).
pub fn compile(src: &str, target: Target, id: Option<[u8; 32]>) -> Result<check::Checked, Diag> {
    let ast = parse(src)?;
    let id = match id {
        Some(id) => id,
        None => match &ast.id {
            Some((s, span)) => b58::address(s).ok_or_else(|| Diag::new(*span, format!("`{s}` is not a base58 address")))?,
            None => [0; 32],
        },
    };
    check::check(&ast, target, id)
}

/// The program's name and declared address, read without checking the rest.
pub fn header(src: &str) -> Result<(String, Option<(String, Span)>), Diag> {
    let ast = parse(src)?;
    Ok((ast.name.name, ast.id))
}
