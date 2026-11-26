//! `MESG` message tables of one engine family (corpus-derived; one product, 79 files,
//! no official documentation). Not MessageEditor's `MESGbmg1`: the signature is followed
//! by a file-size word instead of the `bmg1` type.
//!
//! Layout (all little-endian):
//! - `0x00` `"MESG"`, `0x04` u32 file size, `0x08` 8 zero bytes;
//! - `0x10` u16 `0x20`, `0x12` u16 entry count, `0x14..0x30` 28 bytes kept verbatim
//!   (identical in every corpus file);
//! - `0x30` the entries, 8 bytes each: u16 message ID, u16 flags (`0x0100` in every
//!   corpus file), u32 absolute offset of the message;
//! - the messages, back to back from the end of the entry table to the end of the file,
//!   in their own order (entries are sorted by ID, not by offset).
//!
//! A message is UTF-16LE code units up to a `0x0000` terminator. `0xFFFF` starts a
//! control code: the next unit is the tag and a tag-dependent number of argument units
//! follows ([`tag_args`]). The arity table is derived from the corpus: with it every one
//! of the 13,108 corpus messages ends with its terminator exactly at the next message's
//! offset, and the parser accepts a file only when that holds for every message.
#[allow(unused_imports)]
use crate::prelude::*;
use formatkit_core::{Error, Result};

/// Header bytes before the entry table.
pub const HEADER_SIZE: usize = 0x30;
const MAX_ENTRIES: usize = 1 << 16;

/// Argument units after the tag of a `0xFFFF` control code (corpus-derived).
pub fn tag_args(tag: u16) -> usize {
    match tag {
        8 | 9 => 0,
        12 => 2,
        0x8000..=0x80ff => 0,
        _ => 1,
    }
}

/// One piece of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    /// A run of UTF-16 code units (not `0x0000` or `0xFFFF`).
    Text(Vec<u16>),
    /// `0xFFFF`, the tag and its arguments.
    Control { tag: u16, args: Vec<u16> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: u16,
    pub flags: u16,
    /// Index into [`MesgTable::messages`] (storage order).
    pub message: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MesgTable {
    /// Bytes `0x10..0x30` minus the entry count: the u16 at `0x10` and the 28 bytes after
    /// the count.
    pub field_10: u16,
    pub reserved: Vec<u8>,
    pub entries: Vec<Entry>,
    /// Messages in storage order, without their terminators.
    pub messages: Vec<Vec<Token>>,
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Cheap signature check: `"MESG"`, the size word equal to the length, zero bytes 8..16.
pub fn is_mesg_table(d: &[u8]) -> bool {
    d.len() >= HEADER_SIZE
        && d.starts_with(b"MESG")
        && u32_at(d, 4) == Some(d.len() as u32)
        && d[8..16].iter().all(|&b| b == 0)
}

fn bad(what: &'static str, value: usize) -> Error {
    Error::InvalidField {
        what,
        value: value as u64,
    }
}

fn tokenize(units: &[u16]) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let mut run = Vec::new();
    let mut j = 0;
    while j < units.len() {
        match units[j] {
            0xffff => {
                let tag = *units.get(j + 1)?;
                let n = tag_args(tag);
                let args = units.get(j + 2..j + 2 + n)?.to_vec();
                if !run.is_empty() {
                    out.push(Token::Text(core::mem::take(&mut run)));
                }
                out.push(Token::Control { tag, args });
                j += 2 + n;
            }
            0 => return None,
            u => {
                run.push(u);
                j += 1;
            }
        }
    }
    if !run.is_empty() {
        out.push(Token::Text(run));
    }
    Some(out)
}

impl MesgTable {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if !is_mesg_table(d) {
            return Err(Error::Malformed("not a MESG message table".into()));
        }
        let field_10 = u16_at(d, 0x10).ok_or_else(|| bad("MESG header", 0x10))?;
        let n = u16_at(d, 0x12).ok_or_else(|| bad("MESG header", 0x12))? as usize;
        if n > MAX_ENTRIES {
            return Err(bad("MESG entry count", n));
        }
        let table_end = HEADER_SIZE + 8 * n;
        if table_end > d.len() {
            return Err(bad("MESG entry table", table_end));
        }
        let mut raw = Vec::with_capacity(n);
        for i in 0..n {
            let o = HEADER_SIZE + 8 * i;
            raw.push((
                u16_at(d, o).unwrap_or(0),
                u16_at(d, o + 2).unwrap_or(0),
                u32_at(d, o + 4).unwrap_or(0) as usize,
            ));
        }
        let mut offs: Vec<usize> = raw.iter().map(|r| r.2).collect();
        offs.sort_unstable();
        offs.dedup();
        if offs.len() != n || offs.first().is_some_and(|&o| o != table_end) {
            return Err(Error::Malformed(
                "MESG messages are not back to back after the entry table".into(),
            ));
        }
        if n == 0 && table_end != d.len() {
            return Err(bad("MESG size", d.len()));
        }
        let mut messages = Vec::with_capacity(n);
        for (k, &o) in offs.iter().enumerate() {
            let end = offs.get(k + 1).copied().unwrap_or(d.len());
            let span = &d[o..end];
            if span.len() < 2 || !span.len().is_multiple_of(2) || span[span.len() - 2..] != [0, 0] {
                return Err(bad("MESG message end", end));
            }
            let units: Vec<u16> = span[..span.len() - 2]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            messages.push(tokenize(&units).ok_or_else(|| bad("MESG message", o))?);
        }
        let entries = raw
            .iter()
            .map(|&(id, flags, o)| Entry {
                id,
                flags,
                message: offs.binary_search(&o).unwrap_or(0),
            })
            .collect();
        Ok(Self {
            field_10,
            reserved: d[0x14..HEADER_SIZE].to_vec(),
            entries,
            messages,
        })
    }

    fn message_bytes(m: &[Token]) -> Vec<u8> {
        let mut units = Vec::new();
        for t in m {
            match t {
                Token::Text(u) => units.extend_from_slice(u),
                Token::Control { tag, args } => {
                    units.push(0xffff);
                    units.push(*tag);
                    units.extend_from_slice(args);
                }
            }
        }
        units.push(0);
        units.iter().flat_map(|u| u.to_le_bytes()).collect()
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.reserved.len() != HEADER_SIZE - 0x14 {
            return Err(bad("MESG reserved bytes", self.reserved.len()));
        }
        let n = self.entries.len();
        let mut offs = Vec::with_capacity(self.messages.len());
        let mut body = Vec::new();
        let base = HEADER_SIZE + 8 * n;
        for m in &self.messages {
            offs.push(base + body.len());
            body.extend_from_slice(&Self::message_bytes(m));
        }
        let mut out = Vec::with_capacity(base + body.len());
        out.extend_from_slice(b"MESG");
        out.extend_from_slice(&((base + body.len()) as u32).to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&self.field_10.to_le_bytes());
        out.extend_from_slice(&(n as u16).to_le_bytes());
        out.extend_from_slice(&self.reserved);
        for e in &self.entries {
            let o = *offs
                .get(e.message)
                .ok_or_else(|| bad("MESG entry message", e.message))?;
            out.extend_from_slice(&e.id.to_le_bytes());
            out.extend_from_slice(&e.flags.to_le_bytes());
            out.extend_from_slice(&(o as u32).to_le_bytes());
        }
        out.extend_from_slice(&body);
        Ok(out)
    }

    /// A message as text: UTF-16 decoded (unpaired surrogates as `[u:XXXX]`), control
    /// codes as `[ctl:TAG:ARG,...]` in hex.
    pub fn message_text(m: &[Token]) -> String {
        let mut s = String::new();
        for t in m {
            match t {
                Token::Text(u) => {
                    for r in char::decode_utf16(u.iter().copied()) {
                        match r {
                            Ok('[') => s.push_str("[["),
                            Ok(c) => s.push(c),
                            Err(e) => s.push_str(&format!("[u:{:04x}]", e.unpaired_surrogate())),
                        }
                    }
                }
                Token::Control { tag, args } => {
                    let a: Vec<String> = args.iter().map(|x| format!("{x:x}")).collect();
                    s.push_str(&format!("[ctl:{tag:x}:{}]", a.join(",")));
                }
            }
        }
        s
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "format": "MESG-table",
            "field_10": self.field_10,
            "entries": self.entries.iter().map(|e| serde_json::json!({
                "id": e.id,
                "flags": e.flags,
                "text": Self::message_text(&self.messages[e.message]),
            })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let units: [&[u16]; 2] = [
            &[
                0xffff, 4, 3, 0x3042, 0xffff, 12, 0, 0x3e8, 0x3044, 0xffff, 8, 0,
            ],
            &[0x0041, 0xffff, 0x8000, 0x0042, 0],
        ];
        let bodies: Vec<Vec<u8>> = units
            .iter()
            .map(|u| u.iter().flat_map(|x| x.to_le_bytes()).collect())
            .collect();
        let base = HEADER_SIZE + 16;
        let total = base + bodies[0].len() + bodies[1].len();
        let mut d = Vec::new();
        d.extend_from_slice(b"MESG");
        d.extend_from_slice(&(total as u32).to_le_bytes());
        d.extend_from_slice(&[0; 8]);
        d.extend_from_slice(&0x20u16.to_le_bytes());
        d.extend_from_slice(&2u16.to_le_bytes());
        d.extend_from_slice(&[0xab; 28]);
        // Entries sorted by ID; the second message is stored first.
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&0x100u16.to_le_bytes());
        d.extend_from_slice(&((base + bodies[1].len()) as u32).to_le_bytes());
        d.extend_from_slice(&7u16.to_le_bytes());
        d.extend_from_slice(&0x100u16.to_le_bytes());
        d.extend_from_slice(&(base as u32).to_le_bytes());
        d.extend_from_slice(&bodies[1]);
        d.extend_from_slice(&bodies[0]);
        d
    }

    #[test]
    fn roundtrip_and_text() {
        let d = sample();
        let t = MesgTable::parse(&d).unwrap();
        assert_eq!(t.to_bytes().unwrap(), d);
        assert_eq!(t.entries[0].message, 1);
        assert_eq!(
            MesgTable::message_text(&t.messages[1]),
            "[ctl:4:3]あ[ctl:c:0,3e8]い[ctl:8:]"
        );
        assert_eq!(MesgTable::message_text(&t.messages[0]), "A[ctl:8000:]B");
    }

    #[test]
    fn rejects_misaligned_terminator() {
        let mut d = sample();
        let n = d.len();
        d[n - 2] = 1; // last message loses its terminator
        assert!(MesgTable::parse(&d).is_err());
        assert!(MesgTable::parse(b"MESGbmg1").is_err());
    }
}
