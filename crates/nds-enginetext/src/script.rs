//! Comment-led text: source-like files that open with a `//` rule (`//----…`) — event
//! scripts of `Function(arg, arg, …);` calls, data tables with a commented header,
//! headers other than the converter's label lists.
//!
//! ## Layout
//!
//! No decompiled program reads these files' syntax, so the model is the text itself:
//! lines with their own line ends (CR LF, LF, CR or none for the last), in one code page
//! detected per file. Lines that hold a `Name(…);` call, optionally commented out with
//! `//`, are listed with their arguments split at top-level commas (*inferred* from the
//! corpus; strings are `"…"` and protect commas).
#[allow(unused_imports)]
use crate::prelude::*;

use serde_json::{json, Value};

use crate::{bad, decode_bytes, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: Vec<u8>,
    /// `\r\n`, `\n`, `\r` or empty (last line only).
    pub end: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentText {
    pub lines: Vec<Line>,
}

pub fn probe(d: &[u8]) -> bool {
    d.starts_with(b"//--")
}

/// One `Name(args);` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub line: usize,
    pub commented: bool,
    pub name: String,
    pub args: Vec<Vec<u8>>,
}

fn split_args(b: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let (mut depth, mut quoted, mut start) = (0i32, false, 0usize);
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'"' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => depth -= 1,
            b',' if !quoted && depth == 0 => {
                out.push(b[start..i].trim_ascii().to_vec());
                start = i + 1;
            }
            _ => {}
        }
    }
    let last = b[start..].trim_ascii();
    if !last.is_empty() || !out.is_empty() {
        out.push(last.to_vec());
    }
    out
}

impl CommentText {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if !probe(d) {
            return Err(bad("comment text: does not open with a // rule"));
        }
        if d.contains(&0) {
            return Err(bad("comment text: NUL byte"));
        }
        let mut lines = Vec::new();
        let mut i = 0;
        while i < d.len() {
            let j = d[i..]
                .iter()
                .position(|&b| b == b'\n' || b == b'\r')
                .map_or(d.len(), |k| i + k);
            let end_len = match (d.get(j), d.get(j + 1)) {
                (Some(b'\r'), Some(b'\n')) => 2,
                (Some(_), _) => 1,
                (None, _) => 0,
            };
            lines.push(Line {
                text: d[i..j].to_vec(),
                end: d[j..j + end_len].to_vec(),
            });
            i = j + end_len;
        }
        Ok(Self { lines })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for l in &self.lines {
            out.extend_from_slice(&l.text);
            out.extend_from_slice(&l.end);
        }
        out
    }

    /// Calls of the form `Name(args);`, one per line.
    pub fn calls(&self) -> Vec<Call> {
        let mut out = Vec::new();
        for (n, l) in self.lines.iter().enumerate() {
            let mut t = l.text.trim_ascii();
            let commented = t.starts_with(b"//");
            if commented {
                t = t[2..].trim_ascii();
            }
            let Some(open) = t.iter().position(|&b| b == b'(') else {
                continue;
            };
            let name = &t[..open];
            if name.is_empty()
                || !name[0].is_ascii_alphabetic()
                || !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                continue;
            }
            let Some(inner) = t[open + 1..].strip_suffix(b");") else {
                continue;
            };
            out.push(Call {
                line: n,
                commented,
                name: String::from_utf8_lossy(name).into_owned(),
                args: split_args(inner),
            });
        }
        out
    }

    pub fn line_ends(&self) -> &'static str {
        let mut kinds = self
            .lines
            .iter()
            .filter(|l| !l.end.is_empty())
            .map(|l| l.end.as_slice());
        match kinds.next() {
            None => "none",
            Some(first) if kinds.all(|k| k == first) => match first {
                b"\r\n" => "crlf",
                b"\n" => "lf",
                _ => "cr",
            },
            Some(_) => "mixed",
        }
    }

    pub fn to_json(&self) -> Value {
        let calls = self.calls();
        json!({
            "lines": self.lines.len(),
            "line_ends": self.line_ends(),
            "encoding": decode_bytes(&self.to_bytes()).0,
            "calls": calls.iter().map(|c| json!({
                "line": c.line,
                "commented": c.commented,
                "name": c.name,
                "args": c.args.iter().map(|a| decode_bytes(a).1).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}
