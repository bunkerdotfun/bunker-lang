//! Tokens. The grammar ignores newlines: statements end where the next one starts, and `;` is
//! optional. `///` comments are kept as doc tokens and attached to the item that follows.

use crate::diag::{Diag, Span};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(u128),
    Str(String),
    Doc(String),
    Sym(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
}

const SYMBOLS: [&str; 31] = [
    "->", "==", "!=", "<=", ">=", "+=", "-=", "*=", "&&", "||", "{", "}", "(", ")", "[", "]", ",", ":", ";", ".",
    "@", "<", ">", "=", "+", "-", "*", "/", "%", "!", "#",
];

pub fn lex(src: &str) -> Result<Vec<Token>, Diag> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let (mut i, mut line, mut col) = (0usize, 1u32, 1u32);
    while i < b.len() {
        let c = b[i];
        let span = Span { line, col };
        if c == b'\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            col += 1;
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            let start = i;
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            let text = &src[start..i];
            col += (i - start) as u32;
            if text.starts_with("///") && !text.starts_with("////") {
                let t = &text[3..];
                out.push(Token { tok: Tok::Doc(t.strip_prefix(' ').unwrap_or(t).to_string()), span });
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            col += (i - start) as u32;
            out.push(Token { tok: Tok::Ident(src[start..i].to_string()), span });
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            col += (i - start) as u32;
            let text: String = src[start..i].chars().filter(|&c| c != '_').collect();
            let v = if let Some(hex) = text.strip_prefix("0x") {
                u128::from_str_radix(hex, 16)
            } else {
                text.parse::<u128>()
            };
            match v {
                Ok(v) => out.push(Token { tok: Tok::Int(v), span }),
                Err(_) => return Err(Diag::new(span, format!("`{}` is not a number BunkerLang can read", &src[start..i]))),
            }
            continue;
        }
        if c == b'"' {
            i += 1;
            col += 1;
            let mut s = String::new();
            loop {
                match b.get(i) {
                    None | Some(b'\n') => return Err(Diag::new(span, "this string is never closed")),
                    Some(b'"') => {
                        i += 1;
                        col += 1;
                        break;
                    }
                    Some(b'\\') => {
                        let e = match b.get(i + 1) {
                            Some(b'n') => '\n',
                            Some(b't') => '\t',
                            Some(b'"') => '"',
                            Some(b'\\') => '\\',
                            _ => return Err(Diag::new(Span { line, col }, "unknown escape: use \\n, \\t, \\\" or \\\\")),
                        };
                        s.push(e);
                        i += 2;
                        col += 2;
                    }
                    Some(_) => {
                        let ch = src[i..].chars().next().unwrap();
                        s.push(ch);
                        i += ch.len_utf8();
                        col += 1;
                    }
                }
            }
            out.push(Token { tok: Tok::Str(s), span });
            continue;
        }
        if let Some(sym) = SYMBOLS.iter().find(|s| src[i..].starts_with(**s)) {
            i += sym.len();
            col += sym.len() as u32;
            out.push(Token { tok: Tok::Sym(sym), span });
            continue;
        }
        let ch = src[i..].chars().next().unwrap();
        return Err(Diag::new(span, format!("unexpected character `{ch}`")));
    }
    out.push(Token { tok: Tok::Eof, span: Span { line, col } });
    Ok(out)
}
