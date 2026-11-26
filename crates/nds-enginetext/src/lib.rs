//! Engine text formats found on Nintendo DS cartridges.
//!
//! | Module | Recognized by | Source of the layout |
//! |---|---|---|
//! | [`taginfo`] | `<INFO>` (`.bxi`) | decompiled record parser (grammar, `SIZE`/`DATA`, 32-byte payload alignment, token limit); corpus (padding fill) |
//! | [`manifest`] | a keyword and its argument (`Texture "…"`, `Model "…"`) | decompiled lexer and statement handler; corpus (one statement per line) |
//! | [`labeldefs`] | `//-----` + `g2dcvtr` banner (`*_LBLDEFS.h`) | converter output text; corpus (line shapes) |
//! | [`script`] | `//--` | corpus only (lines, `Name(…);` calls) |
//! | [`loch`] | `LOCH` + `LOCL` (`.loc`) | decompiled string lookup (flags, selected section, counted offsets); corpus (one section) |
//!
//! Every model writes back byte-identically. Text is exported as UTF-8 through `nds-text`
//! codecs in the code page detected per file, with undecodable bytes escaped losslessly.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

use core::fmt;

use nds_text::{Codec, TagStyle, TextEncoding};

pub mod catalog;
pub mod labeldefs;
pub mod loch;
pub mod manifest;
pub mod rtx;
pub mod script;
pub mod taginfo;

pub use labeldefs::LabelDefs;
pub use manifest::Manifest;
pub use script::CommentText;
pub use taginfo::TagInfo;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextError(pub String);

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for TextError {}

pub type Result<T> = core::result::Result<T, TextError>;

pub(crate) fn bad(s: impl Into<String>) -> TextError {
    TextError(s.into())
}

/// The code page a byte string reads best in (`ascii`, `utf-8`, `shift_jis`, `cp1252`)
/// and its text, undecodable bytes escaped as `[raw:..]` (the `nds-text` escaped form,
/// which encodes back to the same bytes).
pub fn decode_bytes(b: &[u8]) -> (&'static str, String) {
    if b.is_ascii() {
        return ("ascii", String::from_utf8_lossy(b).into_owned());
    }
    if let Ok(s) = core::str::from_utf8(b) {
        return ("utf-8", s.to_string());
    }
    let best = [TextEncoding::ShiftJis, TextEncoding::Cp1252]
        .into_iter()
        .map(|e| {
            let m = Codec::new(e, TagStyle::None).decode_all(b);
            let raw = m
                .segments
                .iter()
                .filter(|s| !matches!(s, nds_text::Segment::Text(_)))
                .count();
            (raw, e, m)
        })
        .min_by_key(|(raw, _, _)| *raw);
    match best {
        Some((_, e, m)) => (e.name(), m.to_escaped()),
        None => ("unknown", String::new()),
    }
}

/// Which model a file reads as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    TagInfo,
    LabelDefs,
    CommentText,
    Manifest,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::TagInfo => "taginfo",
            Kind::LabelDefs => "labeldefs",
            Kind::CommentText => "comment-text",
            Kind::Manifest => "manifest",
        }
    }
}

/// The model `d` is recognized as (the manifest only on request: its first-line shape
/// is too common to claim files by).
pub fn probe(d: &[u8]) -> Option<Kind> {
    if taginfo::probe(d) {
        Some(Kind::TagInfo)
    } else if labeldefs::probe(d) {
        Some(Kind::LabelDefs)
    } else if script::probe(d) {
        Some(Kind::CommentText)
    } else {
        None
    }
}
