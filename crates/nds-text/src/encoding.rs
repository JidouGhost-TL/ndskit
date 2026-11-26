//! Byte-level text encodings with a lossless per-character contract.
//!
//! [`decode_char`] only returns a character when [`encode_char`] reproduces exactly the
//! same bytes; anything else is reported as an invalid unit so callers can keep it as raw
//! bytes. That makes decode → encode byte-identical for every input, including
//! Shift_JIS duplicates (NEC/IBM extension cells that CP932 encodes elsewhere), the five
//! unassigned CP1252 bytes, malformed UTF-8 and lone UTF-16 surrogates.
//!
//! Shift_JIS uses the CP932 table from `formatkit-core`; CP1252 uses the NITRO-System
//! fontcvtr letter-order table via `nds-font`.
#[allow(unused_imports)]
use crate::prelude::*;
use formatkit_core::text::{decode_cp932_pair, encode_cp932_char};

/// A byte encoding for strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TextEncoding {
    /// Windows-1252 (single byte; `MesgCharsetOneByte` in message resources).
    Cp1252,
    /// Shift_JIS as CP932.
    ShiftJis,
    /// UTF-8.
    Utf8,
    /// UTF-16 little endian.
    Utf16Le,
    /// UTF-16 big endian.
    Utf16Be,
}

impl TextEncoding {
    /// All encodings, in detector order.
    pub const ALL: [TextEncoding; 5] = [
        TextEncoding::Cp1252,
        TextEncoding::ShiftJis,
        TextEncoding::Utf8,
        TextEncoding::Utf16Le,
        TextEncoding::Utf16Be,
    ];

    /// Code unit size in bytes (the terminator is one zero unit).
    pub fn unit(self) -> usize {
        match self {
            TextEncoding::Utf16Le | TextEncoding::Utf16Be => 2,
            _ => 1,
        }
    }

    /// Stable lower-case name used in exports.
    pub fn name(self) -> &'static str {
        match self {
            TextEncoding::Cp1252 => "cp1252",
            TextEncoding::ShiftJis => "shift_jis",
            TextEncoding::Utf8 => "utf-8",
            TextEncoding::Utf16Le => "utf-16le",
            TextEncoding::Utf16Be => "utf-16be",
        }
    }

    /// Inverse of [`TextEncoding::name`].
    pub fn from_name(name: &str) -> Option<Self> {
        TextEncoding::ALL.into_iter().find(|e| e.name() == name)
    }
}

/// Result of decoding one unit sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoded {
    /// A character that re-encodes to exactly the consumed bytes.
    Char(char, usize),
    /// Bytes that do not form a losslessly representable character.
    Invalid(usize),
}

impl Decoded {
    /// Bytes consumed.
    pub fn len(self) -> usize {
        match self {
            Decoded::Char(_, n) | Decoded::Invalid(n) => n,
        }
    }

    /// Always false: a decode step consumes at least one byte.
    pub fn is_empty(self) -> bool {
        false
    }
}

/// Decode the character at `pos`. Returns `None` at the end of input, or when fewer bytes
/// than one code unit remain (the caller decides what to do with a trailing odd byte).
pub fn decode_char(enc: TextEncoding, bytes: &[u8], pos: usize) -> Option<Decoded> {
    let rest = bytes.get(pos..)?;
    let b0 = *rest.first()?;
    Some(match enc {
        TextEncoding::Cp1252 => match nds_font::cp1252_to_unicode(b0) {
            Some(c) => Decoded::Char(c, 1),
            None => Decoded::Invalid(1),
        },
        TextEncoding::ShiftJis => decode_sjis(rest),
        TextEncoding::Utf8 => decode_utf8(rest),
        TextEncoding::Utf16Le | TextEncoding::Utf16Be => {
            if rest.len() < 2 {
                return None;
            }
            let be = enc == TextEncoding::Utf16Be;
            let u = unit16(rest, 0, be);
            match u {
                0xD800..=0xDBFF => {
                    if rest.len() >= 4 {
                        let lo = unit16(rest, 2, be);
                        if (0xDC00..=0xDFFF).contains(&lo) {
                            let cp = 0x10000 + (((u as u32) - 0xD800) << 10) + (lo as u32 - 0xDC00);
                            if let Some(c) = char::from_u32(cp) {
                                return Some(Decoded::Char(c, 4));
                            }
                        }
                    }
                    Decoded::Invalid(2)
                }
                0xDC00..=0xDFFF => Decoded::Invalid(2),
                _ => match char::from_u32(u as u32) {
                    Some(c) => Decoded::Char(c, 2),
                    None => Decoded::Invalid(2),
                },
            }
        }
    })
}

fn unit16(b: &[u8], o: usize, be: bool) -> u16 {
    if be {
        u16::from_be_bytes([b[o], b[o + 1]])
    } else {
        u16::from_le_bytes([b[o], b[o + 1]])
    }
}

fn decode_sjis(rest: &[u8]) -> Decoded {
    let b0 = rest[0];
    match b0 {
        0x00..=0x7F | 0xA1..=0xDF => {
            let c = if b0 < 0x80 {
                b0 as char
            } else {
                char::from_u32(0xFF61 + (b0 - 0xA1) as u32).unwrap_or('\0')
            };
            // CP932 maps 0x5C/0x7E to ASCII; every single byte here round-trips.
            Decoded::Char(c, 1)
        }
        0x81..=0x9F | 0xE0..=0xFC => {
            let Some(&b1) = rest.get(1) else {
                return Decoded::Invalid(1);
            };
            match decode_cp932_pair(b0, b1) {
                Some(c) if encode_cp932_char(c) == Some(([b0, b1], 2)) => Decoded::Char(c, 2),
                _ => Decoded::Invalid(1),
            }
        }
        _ => Decoded::Invalid(1),
    }
}

fn decode_utf8(rest: &[u8]) -> Decoded {
    let n = match rest[0] {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return Decoded::Invalid(1),
    };
    match rest.get(..n).map(core::str::from_utf8) {
        Some(Ok(s)) => Decoded::Char(s.chars().next().unwrap_or('\0'), n),
        _ => Decoded::Invalid(1),
    }
}

/// Append the encoding of `c`. Returns false (and appends nothing) if the encoding cannot
/// represent it.
pub fn encode_char(enc: TextEncoding, c: char, out: &mut Vec<u8>) -> bool {
    match enc {
        TextEncoding::Cp1252 => match nds_font::unicode_to_cp1252(c) {
            Some(b) => {
                out.push(b);
                true
            }
            None => false,
        },
        TextEncoding::ShiftJis => {
            let u = c as u32;
            if u < 0x80 {
                out.push(u as u8);
                return true;
            }
            if (0xFF61..=0xFF9F).contains(&u) {
                out.push(0xA1 + (u - 0xFF61) as u8);
                return true;
            }
            match encode_cp932_char(c) {
                Some((b, 2)) => {
                    out.extend_from_slice(&b);
                    true
                }
                _ => false,
            }
        }
        TextEncoding::Utf8 => {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            true
        }
        TextEncoding::Utf16Le | TextEncoding::Utf16Be => {
            let mut buf = [0u16; 2];
            for u in c.encode_utf16(&mut buf) {
                if enc == TextEncoding::Utf16Be {
                    out.extend_from_slice(&u.to_be_bytes());
                } else {
                    out.extend_from_slice(&u.to_le_bytes());
                }
            }
            true
        }
    }
}

/// Read one code unit value (byte, or 16-bit unit in the encoding's byte order).
pub fn unit_at(enc: TextEncoding, bytes: &[u8], pos: usize) -> Option<u16> {
    match enc.unit() {
        1 => bytes.get(pos).map(|&b| b as u16),
        _ => {
            let s = bytes.get(pos..pos + 2)?;
            Some(unit16(s, 0, enc == TextEncoding::Utf16Be))
        }
    }
}

/// Append one code unit value.
pub fn push_unit(enc: TextEncoding, v: u16, out: &mut Vec<u8>) {
    match enc {
        TextEncoding::Utf16Le => out.extend_from_slice(&v.to_le_bytes()),
        TextEncoding::Utf16Be => out.extend_from_slice(&v.to_be_bytes()),
        _ => out.push(v as u8),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn lossless_every_two_byte_prefix() {
        for enc in TextEncoding::ALL {
            for a in 0..=255u8 {
                for b in [0x00u8, 0x40, 0x7F, 0x80, 0x9F, 0xA0, 0xDF, 0xFC, 0xFF] {
                    let bytes = [a, b];
                    let d = decode_char(enc, &bytes, 0).unwrap();
                    if let Decoded::Char(c, n) = d {
                        let mut out = Vec::new();
                        assert!(encode_char(enc, c, &mut out), "{enc:?} {c:?}");
                        assert_eq!(out, bytes[..n], "{enc:?} {a:02x} {b:02x}");
                    }
                }
            }
        }
    }
}
