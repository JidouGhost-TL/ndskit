//! NITRO-Composer label files: the sound label file (`.sadl`) and the sound archive label
//! file (`.sbdl`), written by the sound archiver `sndarc` next to the `.sdat`.
//!
//! **Documented** (NITRO-Composer `SoundArchiveManual` §2.4.2, `SoundToolManual`): both are
//! text files that define every label of the sound archive definition file with
//! `#define`, for inclusion from program sources (`.sadl`, which also lists the sequences
//! inside sequence archives) or from text sound data (`.sbdl`).
//!
//! **Inferred from the corpus:** one `#define<ws>LABEL<ws>NUMBER` per line, `<ws>` a space
//! or tab (`sndarc` writes a space then a tab), CRLF line ends, usually a final line end.
//! Labels follow the archive's section order (sequences, sequence archives, banks, wave
//! archives, players, groups, stream players, streams), each section numbered from 0.
//!
//! The parser keeps every line and its terminator, so the write is exact; a file whose
//! non-blank lines are not all `#define NAME INT` is rejected (that is some other C
//! header).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::bytes::*;
use crate::MediaError;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Define {
    /// Whitespace between `#define` and the name (a space or a tab).
    pub lead: String,
    pub name: String,
    pub sep: String,
    pub value: i64,
    /// The value text as written.
    pub value_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Define(Define),
    /// An empty (or whitespace-only) line, or a final DOS end-of-file mark.
    Blank(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelFile {
    /// Each line with its terminator (`"\r\n"`, `"\n"` or `""` for the last line).
    pub lines: Vec<(Line, String)>,
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(ch) if ch == '_' || ch.is_ascii_alphabetic())
        && c.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

impl LabelFile {
    pub fn probe(d: &[u8]) -> bool {
        d.starts_with(b"#define ") || d.starts_with(b"#define\t")
    }

    pub fn parse(d: &[u8]) -> Result<Self, MediaError> {
        if !Self::probe(d) {
            return Err(MediaError::BadMagic);
        }
        let text = core::str::from_utf8(d).map_err(|_| bad("label file: not ASCII/UTF-8"))?;
        let mut lines = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let (body, term, next) = match rest.find('\n') {
                Some(i) if i > 0 && rest.as_bytes()[i - 1] == b'\r' => {
                    (&rest[..i - 1], "\r\n", &rest[i + 1..])
                }
                Some(i) => (&rest[..i], "\n", &rest[i + 1..]),
                None => (rest, "", ""),
            };
            rest = next;
            // A DOS end-of-file mark (0x1A) on the last line is kept as a blank line.
            if body.trim().is_empty() || (body == "\u{1a}" && rest.is_empty()) {
                lines.push((Line::Blank(body.to_string()), term.to_string()));
                continue;
            }
            let r = body
                .strip_prefix("#define")
                .ok_or_else(|| bad(format!("label file: not a #define line: {body:.60}")))?;
            let lead_len = r.find(|c: char| c != ' ' && c != '\t').unwrap_or(r.len());
            if lead_len == 0 {
                return Err(bad(format!("label file: not a #define line: {body:.60}")));
            }
            let (lead, r) = r.split_at(lead_len);
            let name_end = r
                .find([' ', '\t'])
                .ok_or_else(|| bad("label file: #define without value"))?;
            let name = &r[..name_end];
            let after = &r[name_end..];
            let val_start = after
                .find(|c: char| c != ' ' && c != '\t')
                .ok_or_else(|| bad("label file: no value"))?;
            let sep = &after[..val_start];
            let vt = &after[val_start..];
            let value: i64 = vt.parse().map_err(|_| {
                bad(format!(
                    "label file: value {vt:.20} is not a decimal integer"
                ))
            })?;
            if !is_ident(name) || value.to_string() != vt {
                return Err(bad(format!("label file: malformed #define {body:.60}")));
            }
            lines.push((
                Line::Define(Define {
                    lead: lead.into(),
                    name: name.into(),
                    sep: sep.into(),
                    value,
                    value_text: vt.into(),
                }),
                term.to_string(),
            ));
        }
        Ok(LabelFile { lines })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut s = String::new();
        for (l, term) in &self.lines {
            match l {
                Line::Define(d) => {
                    s.push_str("#define");
                    s.push_str(&d.lead);
                    s.push_str(&d.name);
                    s.push_str(&d.sep);
                    s.push_str(&d.value_text);
                }
                Line::Blank(b) => s.push_str(b),
            }
            s.push_str(term);
        }
        s.into_bytes()
    }

    pub fn defines(&self) -> impl Iterator<Item = &Define> {
        self.lines.iter().filter_map(|(l, _)| match l {
            Line::Define(d) => Some(d),
            _ => None,
        })
    }

    /// Runs of labels numbered 0, 1, 2, ...: each is one section of the archive.
    pub fn sections(&self) -> Vec<Vec<&Define>> {
        let mut out: Vec<Vec<&Define>> = Vec::new();
        for d in self.defines() {
            match out.last_mut() {
                Some(cur) if d.value != 0 && cur.last().map(|p| p.value + 1) == Some(d.value) => {
                    cur.push(d)
                }
                _ => out.push(vec![d]),
            }
        }
        out
    }

    pub fn info(&self) -> Value {
        let crlf = self.lines.iter().filter(|(_, t)| t == "\r\n").count();
        json!({
            "format": "label-file",
            "defines": self.defines().count(),
            "sections": self.sections().iter().map(|s| json!({"first": s[0].name, "count": s.len()})).collect::<Vec<_>>(),
            "line_ends": if crlf == self.lines.len() { "crlf" } else if crlf == 0 { "lf" } else { "mixed" },
        })
    }
}
