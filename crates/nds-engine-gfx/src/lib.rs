//! Engine-specific image and data files found on Nintendo DS cartridges, plus GIF.
//!
//! Each engine format is typed from the retail program code that reads it (the
//! signature compare, then the header, pixel, tile and palette handling); field names
//! say what the reader does with a field, and fields the reader ignores stay opaque.
//! GIF follows the published GIF87a/89a specification.
//!
//! Every parser is strict and every `to_bytes()` reproduces its input exactly.
#![forbid(unsafe_code)]

pub mod bldt;
pub mod catalog;
pub mod error;
pub mod ftex;
pub mod gif;
pub mod grph;
pub mod nimg;
pub mod ntex;
pub mod piff;
mod rd;
pub mod rgca;
#[doc(hidden)]
pub mod survey;
pub mod texel;
pub mod vchr;

pub use error::{Error, Result};
