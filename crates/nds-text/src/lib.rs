//! Text for NITRO titles: MessageEditor message resources (`MESGbmg1`), control tags
//! kept losslessly, byte encodings, an encoding detector and a string-table finder.
//!
//! - [`bmg`]: message resources from Nintendo's MessageEditor (parse, byte-identical
//!   write, relayout after edits).
//! - [`message`]: messages as text / tag / raw segments and their lossless escaped form.
//! - [`export`]: JSON and PO export and import for message resources.
//! - [`detect`]: text-likelihood scoring under CP1252, Shift_JIS, UTF-8, UTF-16 and a
//!   font's glyph-index order.
//! - [`strtab`]: pointer tables to strings in raw files and code images.
//! - [`offtab`]: offset-table string files (header + offset table + string pool), the
//!   shape most engine text containers share.
//! - [`strl`], [`gnal`]: two engine string-table formats found in the corpus survey.
//! - [`encoding`]: lossless per-character decode/encode.
#![forbid(unsafe_code)]

pub mod bmg;
pub mod catalog;
pub mod detect;
pub mod encoding;
pub mod export;
pub mod gnal;
pub mod message;
pub mod offtab;
pub mod strl;
pub mod strtab;

pub use bmg::{Bmg, Charset};
pub use encoding::TextEncoding;
pub use message::{Codec, Message, Segment, Tag, TagStyle};
