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
    #[cfg(not(feature = "std"))]
    pub(crate) use alloc::collections::{BTreeMap as HashMap, BTreeSet as HashSet};
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
    #[cfg(feature = "std")]
    pub(crate) use std::collections::{HashMap, HashSet};
}
#[allow(unused_imports)]
use prelude::*;

pub mod bmg;
pub mod catalog;
pub mod detect;
pub mod encoding;
pub mod export;
pub mod fixrec;
pub mod gnal;
pub mod mesgtab;
pub mod message;
pub mod offtab;
pub mod strl;
pub mod strtab;

pub use bmg::{Bmg, Charset};
pub use encoding::TextEncoding;
pub use message::{Codec, Message, Segment, Tag, TagStyle};
