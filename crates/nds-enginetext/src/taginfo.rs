//! `<INFO>` tag-record files (`.bxi`): a sequence of tagged records, some carrying whole
//! binary files.
//!
//! ## Layout
//!
//! From the record parser in a decompiled retail program (a loop that parses one record,
//! advances by the bytes it consumed and stops at the end of the buffer; a token copier
//! that gives up past 0x40 characters; a keyword table that maps tag names to tokens):
//!
//! ```text
//! file     = record*
//! record   = element '#'*            the '#' run separates records
//! element  = '<' NAME '>' content '</' CLOSE '>'
//!            CLOSE is not checked by the reader: it is empty or repeats NAME
//! content  = text                    up to the next '<'
//!          | element+
//!          | (DATA only) pad payload
//! ```
//!
//! Inside an element whose children include `SIZE` (a decimal byte count), a later
//! `DATA` child carries a binary payload of exactly that many bytes. The payload starts
//! at the next 32-byte boundary of the file after `<DATA>`; the bytes in between are
//! padding. Names and text values are shorter than 64 bytes.
//!
//! *Inferred from the corpus:* the padding before a payload is usually the run of byte
//! values equal to their offset within the 32-byte block (`.. 1e 1f`), sometimes `#`
//! bytes, zeros, or a ramp from 0; it is kept verbatim. The last `#` run pads the file to
//! a multiple of 32 bytes.
#[allow(unused_imports)]
use crate::prelude::*;

use serde_json::{json, Value};

use crate::{bad, Result};

/// The longest name or text value the program's token copier accepts.
pub const MAX_TOKEN: usize = 0x40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(Vec<u8>),
    Children(Vec<Element>),
    Data { pad: Vec<u8>, payload: Vec<u8> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub name: Vec<u8>,
    pub content: Content,
    /// The close tag repeats the name (`</NAME>`) rather than being empty (`</>`).
    pub named_close: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub element: Element,
    /// Length of the `#` run after the element.
    pub hashes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagInfo {
    pub records: Vec<Record>,
}

pub fn probe(d: &[u8]) -> bool {
    d.starts_with(b"<INFO>")
}

struct P<'a> {
    d: &'a [u8],
    pos: usize,
}

fn is_name(b: &[u8]) -> bool {
    !b.is_empty()
        && b.len() < MAX_TOKEN
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

impl P<'_> {
    fn find(&self, c: u8, what: &str) -> Result<usize> {
        self.d[self.pos..]
            .iter()
            .position(|&b| b == c)
            .map(|i| self.pos + i)
            .ok_or_else(|| bad(format!("<INFO>: {what} not closed at 0x{:x}", self.pos)))
    }

    fn element(&mut self, size: Option<usize>, depth: usize) -> Result<Element> {
        if depth > 32 {
            return Err(bad("<INFO>: nesting too deep"));
        }
        if self.d.get(self.pos) != Some(&b'<') || self.d.get(self.pos + 1) == Some(&b'/') {
            return Err(bad(format!(
                "<INFO>: expected an open tag at 0x{:x}",
                self.pos
            )));
        }
        self.pos += 1;
        let end = self.find(b'>', "tag")?;
        let name = self.d[self.pos..end].to_vec();
        if !is_name(&name) {
            return Err(bad(format!("<INFO>: bad tag name at 0x{:x}", self.pos)));
        }
        self.pos = end + 1;
        let content = if name == b"DATA" {
            let n = size.ok_or_else(|| bad("<INFO>: DATA without a SIZE before it"))?;
            let start = (self.pos + 31) & !31;
            let pad = self
                .d
                .get(self.pos..start)
                .ok_or_else(|| bad("<INFO>: DATA padding truncated"))?
                .to_vec();
            let payload = self
                .d
                .get(start..start + n)
                .ok_or_else(|| bad("<INFO>: DATA payload truncated"))?
                .to_vec();
            self.pos = start + n;
            Content::Data { pad, payload }
        } else if self.d.get(self.pos) == Some(&b'<') && self.d.get(self.pos + 1) != Some(&b'/') {
            let mut kids: Vec<Element> = Vec::new();
            let mut size = None;
            while self.d.get(self.pos) == Some(&b'<') && self.d.get(self.pos + 1) != Some(&b'/') {
                let e = self.element(size, depth + 1)?;
                if e.name == b"SIZE" {
                    size = match &e.content {
                        Content::Text(t) => core::str::from_utf8(t)
                            .ok()
                            .and_then(|s| s.parse::<usize>().ok()),
                        _ => None,
                    };
                }
                kids.push(e);
            }
            Content::Children(kids)
        } else {
            let end = self.find(b'<', "text")?;
            let t = self.d[self.pos..end].to_vec();
            if t.len() >= MAX_TOKEN {
                return Err(bad(format!("<INFO>: text value of {} bytes", t.len())));
            }
            self.pos = end;
            Content::Text(t)
        };
        if self.d.get(self.pos..self.pos + 2) != Some(b"</") {
            return Err(bad(format!(
                "<INFO>: expected a close tag at 0x{:x}",
                self.pos
            )));
        }
        self.pos += 2;
        let end = self.find(b'>', "close tag")?;
        let close = &self.d[self.pos..end];
        let named_close = if close.is_empty() {
            false
        } else if close == name.as_slice() {
            true
        } else {
            return Err(bad(format!(
                "<INFO>: close tag {} does not match {}",
                String::from_utf8_lossy(close),
                String::from_utf8_lossy(&name)
            )));
        };
        self.pos = end + 1;
        Ok(Element {
            name,
            content,
            named_close,
        })
    }
}

impl TagInfo {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if !probe(d) {
            return Err(bad("<INFO>: no <INFO> record at the start"));
        }
        let mut p = P { d, pos: 0 };
        let mut records = Vec::new();
        while p.pos < d.len() {
            let element = p.element(None, 0)?;
            let h = p.pos;
            while d.get(p.pos) == Some(&b'#') {
                p.pos += 1;
            }
            records.push(Record {
                element,
                hashes: p.pos - h,
            });
        }
        Ok(Self { records })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        fn el(e: &Element, out: &mut Vec<u8>) {
            out.push(b'<');
            out.extend_from_slice(&e.name);
            out.push(b'>');
            match &e.content {
                Content::Text(t) => out.extend_from_slice(t),
                Content::Children(k) => k.iter().for_each(|c| el(c, out)),
                Content::Data { pad, payload } => {
                    out.extend_from_slice(pad);
                    out.extend_from_slice(payload);
                }
            }
            out.extend_from_slice(b"</");
            if e.named_close {
                out.extend_from_slice(&e.name);
            }
            out.push(b'>');
        }
        let mut out = Vec::new();
        for r in &self.records {
            el(&r.element, &mut out);
            out.resize(out.len() + r.hashes, b'#');
        }
        out
    }

    /// Every embedded payload in document order, with the `FILENAME` and `ID` of its
    /// enclosing element when present.
    pub fn payloads(&self) -> Vec<Payload<'_>> {
        fn walk<'a>(e: &'a Element, out: &mut Vec<Payload<'a>>) {
            if let Content::Children(k) = &e.content {
                let text = |n: &[u8]| {
                    k.iter().find_map(|c| match &c.content {
                        Content::Text(t) if c.name == n => Some(t.as_slice()),
                        _ => None,
                    })
                };
                for c in k {
                    if let Content::Data { payload, pad } = &c.content {
                        out.push(Payload {
                            filename: text(b"FILENAME"),
                            id: text(b"ID"),
                            data: payload,
                            pad,
                        });
                    }
                    walk(c, out);
                }
            }
        }
        let mut out = Vec::new();
        self.records.iter().for_each(|r| walk(&r.element, &mut out));
        out
    }

    /// The `CLASSNAME` of each record.
    pub fn classes(&self) -> Vec<String> {
        self.records
            .iter()
            .map(|r| match &r.element.content {
                Content::Children(k) => k
                    .iter()
                    .find_map(|c| match &c.content {
                        Content::Text(t) if c.name == b"CLASSNAME" => {
                            Some(String::from_utf8_lossy(t).into_owned())
                        }
                        _ => None,
                    })
                    .unwrap_or_default(),
                _ => String::new(),
            })
            .collect()
    }

    /// The tree as JSON: elements as `{name: value}` objects in order (an array of
    /// single-key objects, since names repeat); payloads as their size and a reference
    /// index into [`payloads`](Self::payloads).
    pub fn to_json(&self) -> Value {
        fn el(e: &Element, n: &mut usize) -> Value {
            let name = String::from_utf8_lossy(&e.name).into_owned();
            let v = match &e.content {
                Content::Text(t) => json!(String::from_utf8_lossy(t)),
                Content::Children(k) => json!(k.iter().map(|c| el(c, n)).collect::<Vec<_>>()),
                Content::Data { payload, pad } => {
                    *n += 1;
                    json!({"payload": *n - 1, "bytes": payload.len(), "pad": pad_kind(pad)})
                }
            };
            json!({ name: v })
        }
        let mut n = 0;
        json!({
            "records": self.records.iter().map(|r| el(&r.element, &mut n)).collect::<Vec<_>>(),
        })
    }
}

/// A binary payload found in a `DATA` element.
pub struct Payload<'a> {
    pub filename: Option<&'a [u8]>,
    pub id: Option<&'a [u8]>,
    pub data: &'a [u8],
    pub pad: &'a [u8],
}

/// How the padding before a payload is filled.
pub fn pad_kind(pad: &[u8]) -> &'static str {
    let start = 32 - pad.len();
    if pad.is_empty() {
        "none"
    } else if pad
        .iter()
        .enumerate()
        .all(|(i, &b)| b as usize == start + i)
    {
        "offset-ramp"
    } else if pad.iter().all(|&b| b == b'#') {
        "hash"
    } else if pad.iter().all(|&b| b == 0) {
        "zero"
    } else if pad.iter().enumerate().all(|(i, &b)| b as usize == i) {
        "zero-ramp"
    } else {
        "other"
    }
}
