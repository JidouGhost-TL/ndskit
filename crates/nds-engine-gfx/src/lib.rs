//! Engine-specific image and data files found on Nintendo DS cartridges, plus GIF.
//!
//! Each engine format is typed from the retail program code that reads it (the
//! signature compare, then the header, pixel, tile and palette handling); field names
//! say what the reader does with a field, and fields the reader ignores stay opaque.
//! GIF follows the published GIF87a/89a specification.
//!
//! Every parser is strict and every `to_bytes()` reproduces its input exactly.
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
    #[cfg(feature = "std")]
    pub(crate) use std::collections::{HashMap, HashSet};
    #[cfg(not(feature = "std"))]
    pub(crate) use alloc::collections::{BTreeMap as HashMap, BTreeSet as HashSet};
}
#[allow(unused_imports)]
use prelude::*;

pub mod bldt;
pub mod catalog;
pub mod colmesh;
pub mod dst1;
pub mod error;
pub mod fnt1;
pub mod ftex;
pub mod gif;
pub mod grph;
pub mod nfid;
pub mod nametex;
pub mod ngr1;
pub mod nimg;
pub mod ntex;
pub mod piff;
pub mod pscr;
mod rd;
pub mod rgca;
#[doc(hidden)]
pub mod survey;
pub mod texel;
pub mod vchr;

pub use error::{Error, Result};
