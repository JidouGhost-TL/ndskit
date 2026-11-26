//! Pre-NNS and tool-side 2D formats of the Nintendo DS SDKs.
//!
//! - [`nc`]: NITRO-CHARACTER data files `.ncg`/`.ncl`/`.nsc`/`.nce`/`.nmc`
//!   (`NCCG`/`NCCL`/`NCSC`/`NCOB`/`NCMC`), fully typed from the official *NITRO-CHARACTER
//!   Data File Format Specifications* 1.0.6/1.0.7.
//! - [`raw`]: headerless ntexconv outputs: NBF (`.nbfc`/`.nbfp`/`.nbfs`) and NTF
//!   (`.ntft`/`.ntfp`/`.ntfi`), from the ntexconv and TXLib manuals, with documented
//!   inference rules for the format and size the files do not record.
//! - [`framed`]: exact models of other NITRO-framed 2D files with no official layout
//!   (`NTBG`, `NTPL`, `NTTX`, `GRPH`, `BXML`, `DSFT`, `SE3B`, …), plus typed `NTBG`
//!   blocks (palette, BG, OBJ grid, tile palette numbers) and the `NTPL` palette.
//! - [`render`] and [`json`]: PNG-ready images and JSON.
//!
//! Every parser is strict and every `to_bytes()` reproduces its input exactly.
#![forbid(unsafe_code)]

pub mod catalog;
#[doc(hidden)]
pub mod corpus;
pub mod framed;
mod framing;
pub mod json;
pub mod nc;
pub mod raw;
pub mod render;

pub use framed::{
    BgData, CountedPalette, FramedBody, FramedFile, ObjData, StoredHeader, TilePalettes,
};
pub use framing::{parse_blocks, parse_blocks_cut, write_blocks, Frame};
pub use nc::{NcBlock, NcFile, NcKind};
pub use raw::{
    NbfKind, NbfSet, NbfShape, NtfSet, NtfShape, RawCharacters, RawPalette, RawPaletteIndex,
    RawScreen, RawTexels,
};
