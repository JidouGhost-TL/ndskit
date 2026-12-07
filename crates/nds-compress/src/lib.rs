//! Nintendo DS compressed-data streams.
//!
//! DS data compressed for the hardware decompressors begins with a 32-bit header whose
//! low byte selects the method and whose upper 24 bits give the decoded size.
//! Source: NitroSDK 3.0 `include/nitro/mi/uncompress.h` — `MICompressionHeader`
//! (`compParam:4, compType:4, destSize:24`) and `MICompressionType` (LZ `0x10`, Huffman
//! `0x20`, run-length `0x30`, differential filter `0x80`). The algorithms themselves are
//! formatkit's platform-neutral tagged codecs; this crate only maps DS tag bytes onto them
//! and plugs them into [`nds_fs::Decompressor`].
//!
//! Overlays and the ARM9 static module use a different, backward-running scheme with a
//! footer at the end of the packed image (`MIi_UncompressBackward`); see [`backward`].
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

use formatkit_codec::{
    decode_tagged_delta, decode_tagged_huffman, decode_tagged_lz77, decode_tagged_lz77_extended,
    decode_tagged_rle, DecodeOutcome,
};
use nds_fs::{Decompressor, FileInfo, FsError, OverlayEntry};

/// Largest decoded size accepted by default (the DS main RAM is 4 MiB; DSi 16 MiB).
pub const DEFAULT_MAX_OUTPUT: usize = 16 * 1024 * 1024;

/// A recognized compression method, from the header's low byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `0x10` — LZ77.
    Lz77,
    /// `0x11` — LZ77 with extended match lengths.
    Lz77Extended,
    /// `0x24` / `0x28` — Huffman with 4- or 8-bit symbols.
    Huffman,
    /// `0x30` — run-length.
    RunLength,
    /// `0x81` / `0x82` — 8- or 16-bit differential filter.
    Delta,
}

impl Method {
    /// The method selected by a stream's first byte, if it is one we decode.
    pub fn from_tag(tag: u8) -> Option<Self> {
        Some(match tag {
            0x10 => Self::Lz77,
            0x11 => Self::Lz77Extended,
            0x24 | 0x28 => Self::Huffman,
            0x30 => Self::RunLength,
            0x81 | 0x82 => Self::Delta,
            _ => return None,
        })
    }
}

/// A stream that could not be decoded.
#[derive(Debug)]
pub enum CompressError {
    /// The input is empty or its tag byte is not a supported method.
    UnknownMethod(Option<u8>),
    /// The codec rejected the stream.
    Codec(formatkit_core::Error),
}

impl fmt::Display for CompressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownMethod(None) => f.write_str("empty input"),
            Self::UnknownMethod(Some(t)) => write!(f, "unsupported compression tag 0x{t:02x}"),
            Self::Codec(e) => write!(f, "{e}"),
        }
    }
}

impl core::error::Error for CompressError {}

/// Decode one tagged stream from the start of `input`.
pub fn decode(input: &[u8], max_output: usize) -> Result<DecodeOutcome, CompressError> {
    let tag = *input.first().ok_or(CompressError::UnknownMethod(None))?;
    let method = Method::from_tag(tag).ok_or(CompressError::UnknownMethod(Some(tag)))?;
    let out = match method {
        Method::Lz77 => decode_tagged_lz77(input, max_output),
        Method::Lz77Extended => decode_tagged_lz77_extended(input, max_output),
        Method::Huffman => decode_tagged_huffman(input, max_output),
        Method::RunLength => decode_tagged_rle(input, max_output),
        Method::Delta => decode_tagged_delta(input, max_output),
    };
    out.map_err(CompressError::Codec)
}

/// Decode `input` only if it is *entirely* one tagged stream: a supported tag, a clean
/// decode of exactly the declared size, and nothing after the stream but up to 3 bytes of
/// zero alignment padding. Files carry no "compressed" flag, so this strict check keeps
/// raw data that merely starts with a tag-like byte from being misread.
pub fn probe(input: &[u8], max_output: usize) -> Option<DecodeOutcome> {
    let out = decode(input, max_output).ok()?;
    let tail = input.get(out.consumed..)?;
    (tail.len() < 4 && tail.iter().all(|&b| b == 0)).then_some(out)
}

pub mod backward;
pub mod catalog;
pub mod deflate;
pub mod huffman;
pub mod lz;
pub mod lzo1x;
pub mod reproduce;
pub mod wrapped;

/// Re-encode `data` with the method (and parameter) named by `tag`, the first byte of
/// an existing stream, so a modified file goes back in the form it came out in. LZ77
/// back-references keep a distance of at least 2 (safe for 16-bit-unit decoders).
pub fn encode(tag: u8, data: &[u8]) -> Result<Vec<u8>, CompressError> {
    use formatkit_codec::{
        encode_tagged_delta, encode_tagged_huffman, encode_tagged_lz77_extended,
        encode_tagged_lz77_with_min_distance, encode_tagged_rle, TaggedDeltaWidth,
        TaggedHuffmanWidth,
    };
    let out = match tag {
        0x10 => encode_tagged_lz77_with_min_distance(data, 2),
        0x11 => encode_tagged_lz77_extended(data),
        0x24 => encode_tagged_huffman(data, TaggedHuffmanWidth::Bits4),
        0x28 => encode_tagged_huffman(data, TaggedHuffmanWidth::Bits8),
        0x30 => encode_tagged_rle(data),
        0x81 => encode_tagged_delta(data, TaggedDeltaWidth::Bits8),
        0x82 => encode_tagged_delta(data, TaggedDeltaWidth::Bits16),
        t => return Err(CompressError::UnknownMethod(Some(t))),
    };
    out.map_err(CompressError::Codec)
}

/// [`Decompressor`] for `nds-fs`: tagged streams for plain files (strict [`probe`]).
/// Compressed overlays are expanded with [`backward::decode_overlay`].
#[derive(Debug, Clone, Copy)]
pub struct TaggedDecompressor {
    /// Upper bound on any decoded size.
    pub max_output: usize,
}

impl Default for TaggedDecompressor {
    fn default() -> Self {
        Self {
            max_output: DEFAULT_MAX_OUTPUT,
        }
    }
}

impl Decompressor for TaggedDecompressor {
    fn decompress_overlay(&self, entry: &OverlayEntry, stored: &[u8]) -> Result<Vec<u8>, FsError> {
        backward::decode_overlay(
            entry.compressed_size,
            entry.ram_size,
            stored,
            self.max_output,
        )
        .map_err(|e| {
            FsError::Decompress(format!(
                "overlay {} (file {}): {e}",
                entry.id, entry.file_id
            ))
        })
    }

    fn decompress_file(&self, _file: &FileInfo, stored: &[u8]) -> Option<Result<Vec<u8>, FsError>> {
        probe(stored, self.max_output).map(|out| Ok(out.bytes))
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;
    use formatkit_codec::{encode_tagged_lz77, encode_tagged_lz77_extended, encode_tagged_rle};

    fn sample() -> Vec<u8> {
        b"abcabcabcabcabcabc-ndskit-ndskit-ndskit".repeat(8)
    }

    #[test]
    fn decodes_each_tag() {
        for enc in [
            encode_tagged_lz77(&sample()).unwrap(),
            encode_tagged_lz77_extended(&sample()).unwrap(),
            encode_tagged_rle(&sample()).unwrap(),
        ] {
            let out = decode(&enc, DEFAULT_MAX_OUTPUT).unwrap();
            assert_eq!(out.bytes, sample());
        }
    }

    #[test]
    fn probe_accepts_padding_and_rejects_trailing_data() {
        let mut enc = encode_tagged_lz77(&sample()).unwrap();
        while !enc.len().is_multiple_of(4) {
            enc.push(0);
        }
        assert!(probe(&enc, DEFAULT_MAX_OUTPUT).is_some());
        enc.extend_from_slice(&[1, 2, 3, 4, 5]);
        assert!(probe(&enc, DEFAULT_MAX_OUTPUT).is_none());
    }

    #[test]
    fn raw_data_with_tag_like_first_byte_is_not_misread() {
        let raw = [0x10u8, 0xFF, 0xFF, 0x7F, 1, 2, 3, 4];
        assert!(probe(&raw, DEFAULT_MAX_OUTPUT).is_none());
        assert!(matches!(
            decode(&[0x42], 1024),
            Err(CompressError::UnknownMethod(Some(0x42)))
        ));
        assert!(matches!(
            decode(&[], 1024),
            Err(CompressError::UnknownMethod(None))
        ));
    }

    #[test]
    fn never_panics_on_truncation() {
        let enc = encode_tagged_lz77_extended(&sample()).unwrap();
        for n in 0..enc.len() {
            let _ = decode(&enc[..n], DEFAULT_MAX_OUTPUT);
            let _ = probe(&enc[..n], DEFAULT_MAX_OUTPUT);
        }
    }
}
