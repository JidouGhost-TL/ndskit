//! Keyword statement manifests: `Texture "name.txs"`, `Model "name"`, `alias "a" "b"`,
//! `hunkfile name`, `Color (1, 2, 3)` …
//!
//! ## Layout
//!
//! From the lexer and statement handler in a decompiled retail program:
//!
//! - input ends at the end of the buffer or at byte `0x1A`;
//! - whitespace is bytes `0x09..=0x0D` and space;
//! - comments run from `//` to the end of the line, or from `/*` to `*/`;
//! - a string is `"` … `"` with no escapes;
//! - a number is an optional sign, digits, an optional `0x` hex form, and an optional
//!   fraction or exponent (`.`, `e`, `E`);
//! - an identifier is a letter or `_` followed by letters, digits and `_`;
//! - any other printable byte is a one-character punctuation token.
//!
//! The handler reads a keyword and its argument(s): `alias` takes two, `hunkfile` one
//! name, and every other keyword is looked up in a table of registered handlers. The
//! model here keeps every token and the whitespace between them, so it writes back
//! byte-identically; statements are grouped per line for export (*inferred*: every corpus
//! file puts one statement on a line).
#[allow(unused_imports)]
use crate::prelude::*;

use serde_json::{json, Value};

use crate::{bad, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Space,
    Comment,
    Str,
    Number,
    Ident,
    Punct,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub tokens: Vec<Token>,
    /// Bytes from an end-of-input `0x1A` on, kept verbatim.
    pub after_end: Vec<u8>,
}

fn is_space(b: u8) -> bool {
    (0x09..=0x0d).contains(&b) || b == b' '
}

fn lex(d: &[u8]) -> Result<(Vec<Token>, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < d.len() && d[i] != 0x1a {
        let c = d[i];
        let start = i;
        let kind = if is_space(c) {
            while i < d.len() && is_space(d[i]) {
                i += 1;
            }
            TokenKind::Space
        } else if d[i..].starts_with(b"//") {
            while i < d.len() && d[i] != b'\n' && d[i] != 0x1a {
                i += 1;
            }
            TokenKind::Comment
        } else if d[i..].starts_with(b"/*") {
            let end = d[i + 2..]
                .windows(2)
                .position(|w| w == b"*/")
                .ok_or_else(|| bad(format!("manifest: comment at 0x{i:x} not closed")))?;
            i += 2 + end + 2;
            TokenKind::Comment
        } else if c == b'"' {
            let end = d[i + 1..]
                .iter()
                .position(|&b| b == b'"')
                .ok_or_else(|| bad(format!("manifest: string at 0x{i:x} not closed")))?;
            i += end + 2;
            TokenKind::Str
        } else if c.is_ascii_digit()
            || ((c == b'-' || c == b'+' || c == b'.')
                && d.get(i + 1).is_some_and(|b| b.is_ascii_digit()))
        {
            i += 1;
            if d[start..].starts_with(b"0x") || d[start..].starts_with(b"0X") {
                i = start + 2;
                while i < d.len() && d[i].is_ascii_hexdigit() {
                    i += 1;
                }
            } else {
                while i < d.len() {
                    let b = d[i];
                    let exp_sign = (b == b'-' || b == b'+') && matches!(d[i - 1], b'e' | b'E');
                    if b.is_ascii_digit() || b == b'.' || b == b'e' || b == b'E' || exp_sign {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            TokenKind::Number
        } else if c.is_ascii_alphabetic() || c == b'_' {
            while i < d.len() && (d[i].is_ascii_alphanumeric() || d[i] == b'_') {
                i += 1;
            }
            TokenKind::Ident
        } else if c.is_ascii_graphic() {
            i += 1;
            TokenKind::Punct
        } else {
            return Err(bad(format!("manifest: byte 0x{c:02x} at 0x{i:x}")));
        };
        out.push(Token {
            kind,
            bytes: d[start..i].to_vec(),
        });
    }
    Ok((out, i))
}

/// True when the first line of `d` is a keyword followed by a string, a number or `(`.
/// (A keyword followed by a name is valid too, but too common in other text to claim a
/// file by.)
pub fn probe(d: &[u8]) -> bool {
    let line = d
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(d.len())
        .min(256);
    let Ok((t, _)) = lex(&d[..line]) else {
        return false;
    };
    let mut it = t.iter().filter(|t| t.kind != TokenKind::Space);
    match (it.next(), it.next()) {
        (Some(k), Some(a)) if k.kind == TokenKind::Ident => {
            matches!(a.kind, TokenKind::Str | TokenKind::Number) || a.bytes == b"("
        }
        _ => false,
    }
}

impl Manifest {
    pub fn parse(d: &[u8]) -> Result<Self> {
        let (tokens, end) = lex(d)?;
        let m = Self {
            tokens,
            after_end: d[end..].to_vec(),
        };
        // Every statement must start with a keyword.
        for s in m.statements() {
            if s.keyword.is_none() {
                return Err(bad("manifest: a line does not start with a keyword"));
            }
        }
        if m.statements().is_empty() {
            return Err(bad("manifest: no statements"));
        }
        Ok(m)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out: Vec<u8> = self.tokens.iter().flat_map(|t| t.bytes.clone()).collect();
        out.extend_from_slice(&self.after_end);
        out
    }

    /// Statements, one per line: the keyword and the argument tokens after it.
    pub fn statements(&self) -> Vec<Statement<'_>> {
        let mut out: Vec<Statement> = Vec::new();
        let mut cur: Option<Statement> = None;
        for t in &self.tokens {
            match t.kind {
                TokenKind::Space if t.bytes.contains(&b'\n') => {
                    out.extend(cur.take());
                }
                TokenKind::Space | TokenKind::Comment => {}
                _ => match &mut cur {
                    Some(s) => s.args.push(t),
                    None if t.kind == TokenKind::Ident => {
                        cur = Some(Statement {
                            keyword: Some(&t.bytes),
                            args: Vec::new(),
                        })
                    }
                    None => {
                        cur = Some(Statement {
                            keyword: None,
                            args: vec![t],
                        })
                    }
                },
            }
        }
        out.extend(cur);
        out
    }

    pub fn to_json(&self) -> Value {
        json!({
            "statements": self.statements().iter().map(|s| json!({
                "keyword": s.keyword.map(String::from_utf8_lossy),
                "args": s.args.iter().filter(|t| t.kind != TokenKind::Punct).map(|t| match t.kind {
                    TokenKind::Str => json!(String::from_utf8_lossy(&t.bytes[1..t.bytes.len() - 1])),
                    TokenKind::Number => core::str::from_utf8(&t.bytes).ok()
                        .and_then(|s| s.parse::<f64>().ok()).map(|f| json!(f))
                        .unwrap_or_else(|| json!(String::from_utf8_lossy(&t.bytes))),
                    _ => json!({"name": String::from_utf8_lossy(&t.bytes)}),
                }).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "after_end_bytes": self.after_end.len(),
        })
    }
}

pub struct Statement<'a> {
    pub keyword: Option<&'a [u8]>,
    pub args: Vec<&'a Token>,
}
