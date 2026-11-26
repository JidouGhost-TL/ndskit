//! Character codes per font encoding (`NNSG2dFontEncoding`).
//!
//! Font functions take 16-bit character codes; the string encoding decides how a byte
//! string splits into codes (G2D `Font_Overview`, `NNS_G2dFontInitXXX`). The CP1252
//! 0x80-0x9F assignments come from the NITRO-System fontcvtr letter-order file
//! `tools/win/fontcvtr/xlor/cp1252.xlor` (0xA0-0xFF equal their Unicode values there).
#[allow(unused_imports)]
use crate::prelude::*;
use crate::Encoding;
use formatkit_core::{Error, Result};

/// CP1252 0x80..=0x9F as Unicode; 0 marks an unassigned byte.
const CP1252_HIGH: [u16; 32] = [
    0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC,
    0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
];

/// Unicode value of a CP1252 byte, `None` for the five unassigned bytes.
pub fn cp1252_to_unicode(b: u8) -> Option<char> {
    let u = match b {
        0x80..=0x9F => CP1252_HIGH[(b - 0x80) as usize] as u32,
        _ => b as u32,
    };
    (u != 0 || b == 0).then(|| char::from_u32(u)).flatten()
}

/// CP1252 byte for a Unicode character.
pub fn unicode_to_cp1252(c: char) -> Option<u8> {
    let u = c as u32;
    if u < 0x80 || (0xA0..=0xFF).contains(&u) {
        return Some(u as u8);
    }
    CP1252_HIGH
        .iter()
        .position(|&h| h as u32 == u && h != 0)
        .map(|i| 0x80 + i as u8)
}

fn sjis_lead(b: u8) -> bool {
    matches!(b, 0x81..=0x9F | 0xE0..=0xFC)
}

/// Split an encoded byte string into character codes.
///
/// UTF-8 decodes to Unicode scalar values (only the BMP fits a 16-bit code), UTF-16 is
/// little-endian code units, Shift_JIS yields `lead << 8 | trail` for double-byte
/// characters and the byte itself otherwise, CP1252 yields each byte.
pub fn split_codes(encoding: Encoding, bytes: &[u8]) -> Result<Vec<u16>> {
    match encoding {
        Encoding::Utf8 => {
            let s = core::str::from_utf8(bytes)
                .map_err(|e| Error::Malformed(format!("invalid UTF-8: {e}")))?;
            s.chars().map(bmp_code).collect()
        }
        Encoding::Utf16 => {
            if !bytes.len().is_multiple_of(2) {
                return Err(Error::Trailing(1));
            }
            Ok(bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect())
        }
        Encoding::ShiftJis => {
            let mut out = Vec::with_capacity(bytes.len());
            let mut i = 0;
            while i < bytes.len() {
                let b = bytes[i];
                if sjis_lead(b) {
                    let t = *bytes.get(i + 1).ok_or(Error::Truncated {
                        offset: i,
                        needed: 2,
                        available: 1,
                    })?;
                    out.push(((b as u16) << 8) | t as u16);
                    i += 2;
                } else {
                    out.push(b as u16);
                    i += 1;
                }
            }
            Ok(out)
        }
        Encoding::Cp1252 => Ok(bytes.iter().map(|&b| b as u16).collect()),
    }
}

fn bmp_code(c: char) -> Result<u16> {
    u16::try_from(c as u32).map_err(|_| Error::InvalidField {
        what: "character outside the 16-bit code range",
        value: c as u64,
    })
}

/// Character codes for a Rust string in the font's encoding. Shift_JIS fonts accept
/// only ASCII here (pass Shift_JIS bytes to [`split_codes`] for anything else).
pub fn str_to_codes(encoding: Encoding, text: &str) -> Result<Vec<u16>> {
    match encoding {
        Encoding::Utf8 | Encoding::Utf16 => text.chars().map(bmp_code).collect(),
        Encoding::Cp1252 => text
            .chars()
            .map(|c| {
                unicode_to_cp1252(c)
                    .map(u16::from)
                    .ok_or(Error::InvalidField {
                        what: "character not in CP1252",
                        value: c as u64,
                    })
            })
            .collect(),
        Encoding::ShiftJis => text
            .chars()
            .map(|c| {
                if c.is_ascii() {
                    Ok(c as u16)
                } else {
                    Err(Error::Unsupported(format!(
                        "{c:?}: pass Shift_JIS bytes to split_codes for non-ASCII text"
                    )))
                }
            })
            .collect(),
    }
}

/// Unicode character for a font code where the encoding defines one without an
/// external table (UTF-8, UTF-16, CP1252, and single-byte ASCII in Shift_JIS).
pub fn code_to_char(encoding: Encoding, code: u16) -> Option<char> {
    match encoding {
        Encoding::Utf8 | Encoding::Utf16 => char::from_u32(code as u32),
        Encoding::Cp1252 => u8::try_from(code).ok().and_then(cp1252_to_unicode),
        Encoding::ShiftJis => (code < 0x80).then(|| char::from(code as u8)),
    }
}
