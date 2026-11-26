//! NITRO-System binary file framing.
//!
//! Every NITRO-System runtime binary (graphics, 3D, sound, archives) starts with the same
//! 16-byte file header followed by `dataBlocks` blocks, each with an 8-byte header whose
//! `size` covers the block header itself.
//! Source: NITRO-System `docs/Readme/DataFormatRule.pdf` (§3 binary file rules) and
//! `include/nnsys/g2d/fmt/g2d_Common_data.h` — `NNSG2dBinaryFileHeader`
//! (`signature:u32, byteOrder:u16, version:u16, fileSize:u32, headerSize:u16,
//! dataBlocks:u16`) and `NNSG2dBinaryBlockHeader` (`kind:u32, size:u32`).
//!
//! Signatures are declared as multi-character `u32` constants, so a little-endian file
//! stores `'NCLR'` as the bytes `RLCN`; other families (`BMD0`, `SDAT`) store them in
//! reading order. [`Signature`] keeps the on-disk bytes and exposes both readings.
//! Format crates build on [`NitroFile`]; they never re-parse the framing themselves.
//!
//! The default parse is strict. [`ParseOptions`] opts into three framings found in shipped
//! files, each reported on the parsed [`NitroFile`] so a writer can reproduce it:
//!
//! * **Block-offset table** ([`BlockLayout::OffsetTable`]): G3D files (`BMD0`, `BTX0`,
//!   the animation files) keep `headerSize = 16` and put `u32 offset[dataBlocks]` right
//!   after the header, each offset pointing at a block header (`G3D_BinaryFormat.pdf`
//!   §3.1.1). The sequential walk would read that table as a block header.
//! * **Header-exclusive block sizes** ([`BlockSizes::ExcludeHeader`]): some early files
//!   store each block `size` without its 8-byte block header, and `fileSize` without the
//!   block headers too. `DataFormatRule.pdf` §3 says the size covers the header, so this is
//!   never accepted by default.
//! * **Swapped byte-order mark** ([`BYTE_ORDER_MARK_SWAPPED`]): archives (`NARC`) store the
//!   mark as the bytes `FE FF`, the opposite of other NITRO-System files, while their data
//!   stays little-endian.
//! * **Zero byte-order mark** ([`BYTE_ORDER_MARK_ZERO`]): some version 1.0 G2D files store
//!   `byteOrder = 0x0000`; their data is little-endian like every other DS file
//!   (corpus-derived; `DataFormatRule.pdf` §3 only defines `0xFEFF`).
//! * **Missing trailing blocks** ([`ParseOptions::allow_missing_blocks`]): `dataBlocks`
//!   counts more blocks than the file holds, and the blocks present end exactly at
//!   `fileSize` (corpus-derived: a writer that declares an optional last block it did not
//!   write). [`NitroFile::missing_blocks`] reports the shortfall.
//! * **Header-exclusive file size** ([`BlockSizes::FileSizeExcludesHeaders`]): block
//!   `size` covers the block header as documented, but `fileSize` leaves the block headers
//!   out (corpus-derived: one early converter's cell files).
//! * **Unset sizes** ([`BlockSizes::Unset`], [`ParseOptions::allow_unset_sizes`]): a
//!   one-block file whose `fileSize` is just `headerSize` and whose block `size` is 0, as
//!   if the writer never filled them in; the block runs to the end of the buffer
//!   (corpus-derived: one engine family's animation files).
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

pub mod catalog;

use core::fmt;

/// `byteOrder` value of a little-endian file (all DS data).
pub const BYTE_ORDER_LITTLE: u16 = 0xFEFF;
/// `byteOrder` as read from a file that stores the mark as the bytes `FE FF` (the mark
/// written big-endian) while its data is still little-endian. Archives (`NARC`) built by
/// the SDK archiver are stored this way. Callers opt in with
/// [`ParseOptions::allow_swapped_byte_order`] or [`NitroFile::parse_allowing`].
pub const BYTE_ORDER_MARK_SWAPPED: u16 = 0xFFFE;
/// `byteOrder` value `0x0000`, stored by some version 1.0 G2D files whose data is
/// little-endian. Callers opt in with [`ParseOptions::allow_zero_byte_order`].
pub const BYTE_ORDER_MARK_ZERO: u16 = 0x0000;
/// Size of the common file header.
pub const FILE_HEADER_SIZE: usize = 16;
/// Size of a data block header.
pub const BLOCK_HEADER_SIZE: usize = 8;

/// A four-byte signature exactly as stored on disk.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Signature(pub [u8; 4]);

impl Signature {
    /// The bytes as stored.
    pub fn as_stored(&self) -> [u8; 4] {
        self.0
    }

    /// The bytes reversed: the name a multi-char `u32` constant was written as.
    pub fn reversed(&self) -> [u8; 4] {
        let [a, b, c, d] = self.0;
        [d, c, b, a]
    }

    /// True when `name` matches either the stored or the reversed reading.
    pub fn is(&self, name: &[u8; 4]) -> bool {
        &self.0 == name || &self.reversed() == name
    }
}

impl fmt::Debug for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signature({:?})", String::from_utf8_lossy(&self.0))
    }
}

/// Framing that does not follow the rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NitroError {
    /// Fewer bytes than the structure being read.
    Truncated {
        what: &'static str,
        need: usize,
        have: usize,
    },
    /// `byteOrder` is not `0xFEFF`.
    ByteOrder(u16),
    /// `headerSize` is smaller than the 16-byte file header or past the end.
    HeaderSize(u16),
    /// `fileSize` is larger than the buffer.
    FileSize { declared: u32, have: usize },
    /// A block header's `size` is below 8 or runs past `fileSize`.
    BlockSize {
        index: usize,
        offset: usize,
        size: u32,
    },
    /// The signature is not the one the caller expected.
    UnexpectedSignature { expected: [u8; 4], found: Signature },
    /// An offset-table entry points before the end of the table or the previous block.
    BlockOffset {
        index: usize,
        offset: usize,
        min: usize,
    },
}

impl fmt::Display for NitroError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { what, need, have } => {
                write!(f, "{what}: need {need} bytes, have {have}")
            }
            Self::ByteOrder(v) => write!(f, "byte order mark {v:#06x} is not 0xFEFF"),
            Self::HeaderSize(v) => write!(f, "header size {v} is invalid"),
            Self::FileSize { declared, have } => {
                write!(f, "file size {declared} exceeds buffer of {have}")
            }
            Self::BlockSize {
                index,
                offset,
                size,
            } => {
                write!(f, "block {index} at {offset:#x} has invalid size {size}")
            }
            Self::BlockOffset { index, offset, min } => {
                write!(
                    f,
                    "block {index} offset {offset:#x} is before {min:#x} (table end or previous block)"
                )
            }
            Self::UnexpectedSignature { expected, found } => {
                write!(
                    f,
                    "expected {:?}, found {found:?}",
                    String::from_utf8_lossy(expected)
                )
            }
        }
    }
}

impl core::error::Error for NitroError {}

/// The common 16-byte file header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileHeader {
    pub signature: Signature,
    pub byte_order: u16,
    pub version: u16,
    pub file_size: u32,
    pub header_size: u16,
    pub data_blocks: u16,
}

impl FileHeader {
    /// The header bytes as written.
    pub fn to_bytes(&self) -> [u8; FILE_HEADER_SIZE] {
        let mut b = [0u8; FILE_HEADER_SIZE];
        b[0..4].copy_from_slice(&self.signature.0);
        b[4..6].copy_from_slice(&self.byte_order.to_le_bytes());
        b[6..8].copy_from_slice(&self.version.to_le_bytes());
        b[8..12].copy_from_slice(&self.file_size.to_le_bytes());
        b[12..14].copy_from_slice(&self.header_size.to_le_bytes());
        b[14..16].copy_from_slice(&self.data_blocks.to_le_bytes());
        b
    }
}

/// One data block: its kind and its payload (the bytes after the 8-byte block header).
#[derive(Debug, Clone, Copy)]
pub struct Block<'a> {
    pub kind: Signature,
    /// Offset of the block header within the file.
    pub offset: usize,
    /// Declared size, including the block header.
    pub size: u32,
    pub payload: &'a [u8],
}

/// Where the data blocks are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlockLayout {
    /// Blocks follow each other from `headerSize` (`DataFormatRule.pdf` §3).
    #[default]
    Sequential,
    /// A `u32 offset[dataBlocks]` table sits at `headerSize` and each entry is the file
    /// offset of a block header (G3D, `G3D_BinaryFormat.pdf` §3.1.1). Blocks must appear in
    /// table order without overlapping; bytes between them are reported by
    /// [`NitroFile::gap_before`].
    OffsetTable,
}

/// What a block header's `size` (and the file header's `fileSize`) counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlockSizes {
    /// `size` includes the 8-byte block header (the documented rule).
    #[default]
    IncludeHeader,
    /// `size` is the payload length only, and `fileSize` leaves out every block header
    /// (`fileSize = headerSize + Σ payload`). Found in one title's early G2D files.
    ExcludeHeader,
    /// `size` includes the 8-byte block header, but `fileSize` leaves out every block
    /// header (`fileSize = headerSize + Σ (size − 8)`).
    FileSizeExcludesHeaders,
    /// Neither field was filled in: `fileSize` equals `headerSize` and the only block's
    /// `size` is 0. The block runs to the end of the buffer.
    Unset,
}

impl BlockSizes {
    /// The `size` value to store for a block with `payload_len` payload bytes.
    pub fn stored_size(self, payload_len: usize) -> usize {
        match self {
            Self::IncludeHeader | Self::FileSizeExcludesHeaders => BLOCK_HEADER_SIZE + payload_len,
            Self::ExcludeHeader => payload_len,
            Self::Unset => 0,
        }
    }

    /// The `fileSize` value to store for a file `physical_len` bytes long, with a
    /// `header_size`-byte file header and `blocks` data blocks.
    pub fn stored_file_size(self, header_size: usize, physical_len: usize, blocks: usize) -> usize {
        match self {
            Self::IncludeHeader => physical_len,
            Self::ExcludeHeader | Self::FileSizeExcludesHeaders => {
                physical_len - BLOCK_HEADER_SIZE * blocks
            }
            Self::Unset => header_size,
        }
    }

    /// Bytes the file occupies beyond `fileSize` (the block headers `fileSize` leaves
    /// out). Not defined for [`BlockSizes::Unset`], which runs to the buffer end.
    fn uncounted(self, blocks: usize) -> usize {
        match self {
            Self::IncludeHeader | Self::Unset => 0,
            Self::ExcludeHeader | Self::FileSizeExcludesHeaders => BLOCK_HEADER_SIZE * blocks,
        }
    }
}

/// Opt-in relaxations of the strict framing. `ParseOptions::default()` is strict and is
/// what [`NitroFile::parse`] uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ParseOptions {
    /// Accept [`BYTE_ORDER_MARK_SWAPPED`] as well as [`BYTE_ORDER_LITTLE`]. The data is
    /// read little-endian either way; [`NitroFile::byte_order_swapped`] reports it.
    pub allow_swapped_byte_order: bool,
    /// How to find the blocks.
    pub layout: BlockLayout,
    /// When the documented (header-inclusive) block sizes do not frame the file exactly
    /// (an error, or slack after the last block), retry with [`BlockSizes::ExcludeHeader`].
    /// The retry must account for every byte up to `fileSize + 8 × dataBlocks` exactly,
    /// otherwise the documented reading (or its error) is returned.
    pub lenient_block_sizes: bool,
    /// Accept [`BYTE_ORDER_MARK_ZERO`] as well (data read little-endian);
    /// [`NitroFile::byte_order_zero`] reports it.
    pub allow_zero_byte_order: bool,
    /// Accept a `dataBlocks` larger than the number of blocks present when the blocks
    /// present end exactly at `fileSize` (no byte is left for another block header).
    /// [`NitroFile::missing_blocks`] reports how many were declared but absent.
    pub allow_missing_blocks: bool,
    /// When the documented reading fails, accept [`BlockSizes::Unset`]: exactly one block,
    /// `fileSize == headerSize` and block `size == 0`; the block runs to the buffer end.
    pub allow_unset_sizes: bool,
}

impl ParseOptions {
    /// The strict default.
    pub fn strict() -> Self {
        Self::default()
    }

    /// G3D framing: a block-offset table after the 16-byte header.
    pub fn offset_table() -> Self {
        Self {
            layout: BlockLayout::OffsetTable,
            ..Self::default()
        }
    }

    /// Also accept the swapped byte-order mark.
    pub fn with_swapped_byte_order(mut self) -> Self {
        self.allow_swapped_byte_order = true;
        self
    }

    /// Also accept header-exclusive block sizes.
    pub fn with_lenient_block_sizes(mut self) -> Self {
        self.lenient_block_sizes = true;
        self
    }

    /// Also accept the zero byte-order mark.
    pub fn with_zero_byte_order(mut self) -> Self {
        self.allow_zero_byte_order = true;
        self
    }

    /// Also accept declared blocks missing at the end of the file.
    pub fn with_missing_blocks(mut self) -> Self {
        self.allow_missing_blocks = true;
        self
    }

    /// Also accept a one-block file whose sizes were never filled in.
    pub fn with_unset_sizes(mut self) -> Self {
        self.allow_unset_sizes = true;
        self
    }

    /// True when no relaxation is enabled (the [`ParseOptions::strict`] reading).
    pub fn is_strict(&self) -> bool {
        *self == Self::default()
    }

    fn byte_orders(&self) -> &'static [u16] {
        match (self.allow_swapped_byte_order, self.allow_zero_byte_order) {
            (false, false) => &[BYTE_ORDER_LITTLE],
            (true, false) => &[BYTE_ORDER_LITTLE, BYTE_ORDER_MARK_SWAPPED],
            (false, true) => &[BYTE_ORDER_LITTLE, BYTE_ORDER_MARK_ZERO],
            (true, true) => &[
                BYTE_ORDER_LITTLE,
                BYTE_ORDER_MARK_SWAPPED,
                BYTE_ORDER_MARK_ZERO,
            ],
        }
    }
}

impl Block<'_> {
    /// Offset just past the block (header plus payload) within the file.
    pub fn end(&self) -> usize {
        self.offset + BLOCK_HEADER_SIZE + self.payload.len()
    }

    /// The whole block: header and payload.
    pub fn bytes<'f>(&self, file: &NitroFile<'f>) -> &'f [u8] {
        &file.bytes[self.offset..self.end()]
    }
}

/// A framed NITRO-System file borrowed from a buffer.
#[derive(Debug, Clone)]
pub struct NitroFile<'a> {
    pub header: FileHeader,
    pub blocks: Vec<Block<'a>>,
    /// The file bytes: `fileSize` long, `fileSize + 8 × dataBlocks` when `fileSize`
    /// leaves out the block headers, or the whole buffer with [`BlockSizes::Unset`].
    pub bytes: &'a [u8],
    /// Bytes after the file in the buffer (alignment padding, usually empty).
    pub trailing: &'a [u8],
    /// How the blocks were found.
    pub layout: BlockLayout,
    /// What the stored block sizes count.
    pub block_sizes: BlockSizes,
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Read only the file header (cheap sniffing). Strict: `byteOrder` must be 0xFEFF.
pub fn read_header(data: &[u8]) -> Result<FileHeader, NitroError> {
    read_header_allowing(data, &[BYTE_ORDER_LITTLE])
}

/// [`read_header`], accepting any `byteOrder` value in `byte_orders` (for example
/// [`BYTE_ORDER_LITTLE`] and [`BYTE_ORDER_MARK_SWAPPED`]).
pub fn read_header_allowing(data: &[u8], byte_orders: &[u16]) -> Result<FileHeader, NitroError> {
    if data.len() < FILE_HEADER_SIZE {
        return Err(NitroError::Truncated {
            what: "file header",
            need: FILE_HEADER_SIZE,
            have: data.len(),
        });
    }
    let header = FileHeader {
        signature: Signature([data[0], data[1], data[2], data[3]]),
        byte_order: u16_at(data, 4),
        version: u16_at(data, 6),
        file_size: u32_at(data, 8),
        header_size: u16_at(data, 12),
        data_blocks: u16_at(data, 14),
    };
    if !byte_orders.contains(&header.byte_order) {
        return Err(NitroError::ByteOrder(header.byte_order));
    }
    Ok(header)
}

/// True when `data` starts with a well-formed little-endian NITRO-System file header.
pub fn looks_like_nitro(data: &[u8]) -> bool {
    match read_header(data) {
        Ok(h) => {
            (h.header_size as usize) >= FILE_HEADER_SIZE
                && h.header_size as u32 <= h.file_size
                && h.file_size as usize <= data.len()
                && h.signature
                    .0
                    .iter()
                    .all(|c| c.is_ascii_alphanumeric() || *c == b' ')
        }
        Err(_) => false,
    }
}

impl<'a> NitroFile<'a> {
    /// Parse the framing: file header, then `dataBlocks` blocks starting at `headerSize`.
    /// Strict; see [`NitroFile::parse_with`] for the opt-in relaxations.
    pub fn parse(data: &'a [u8]) -> Result<Self, NitroError> {
        Self::parse_with(data, &ParseOptions::strict())
    }

    /// [`NitroFile::parse`], accepting any `byteOrder` value in `byte_orders` (for
    /// example [`BYTE_ORDER_MARK_SWAPPED`]); the data is little-endian either way.
    pub fn parse_allowing(data: &'a [u8], byte_orders: &[u16]) -> Result<Self, NitroError> {
        let header = read_header_allowing(data, byte_orders)?;
        Self::frame(
            data,
            header,
            BlockLayout::Sequential,
            BlockSizes::IncludeHeader,
            false,
        )
    }

    /// Parse with opt-in relaxations of the framing rules.
    pub fn parse_with(data: &'a [u8], options: &ParseOptions) -> Result<Self, NitroError> {
        let header = read_header_allowing(data, options.byte_orders())?;
        let missing = options.allow_missing_blocks;
        let strict = Self::frame(
            data,
            header,
            options.layout,
            BlockSizes::IncludeHeader,
            missing,
        );
        if options.allow_unset_sizes && strict.is_err() {
            if let Ok(f) = Self::frame_unset(data, header) {
                return Ok(f);
            }
        }
        if !options.lenient_block_sizes {
            return strict;
        }
        // The documented reading wins when it frames the file exactly. Otherwise take a
        // header-exclusive reading if it frames the file exactly: a header-exclusive file
        // can also pass the documented walk by accident, with slack left over.
        if let Ok(f) = &strict {
            if f.slack().is_empty() {
                return strict;
            }
        }
        for sizes in [
            BlockSizes::ExcludeHeader,
            BlockSizes::FileSizeExcludesHeaders,
        ] {
            if let Ok(f) = Self::frame(data, header, options.layout, sizes, missing) {
                if f.slack().is_empty() {
                    return Ok(f);
                }
            }
        }
        strict
    }

    /// [`BlockSizes::Unset`]: one block from `headerSize` to the end of `data`.
    fn frame_unset(data: &'a [u8], header: FileHeader) -> Result<Self, NitroError> {
        let hs = header.header_size as usize;
        let unset = header.data_blocks == 1
            && header.file_size as usize == hs
            && hs >= FILE_HEADER_SIZE
            && hs + BLOCK_HEADER_SIZE <= data.len()
            && u32_at(data, hs + 4) == 0;
        if !unset {
            return Err(NitroError::FileSize {
                declared: header.file_size,
                have: data.len(),
            });
        }
        let kind = Signature([data[hs], data[hs + 1], data[hs + 2], data[hs + 3]]);
        Ok(Self {
            header,
            blocks: vec![Block {
                kind,
                offset: hs,
                size: 0,
                payload: &data[hs + BLOCK_HEADER_SIZE..],
            }],
            bytes: data,
            trailing: &[],
            layout: BlockLayout::Sequential,
            block_sizes: BlockSizes::Unset,
        })
    }

    fn frame(
        data: &'a [u8],
        header: FileHeader,
        layout: BlockLayout,
        sizes: BlockSizes,
        allow_missing: bool,
    ) -> Result<Self, NitroError> {
        let hs = header.header_size as usize;
        if hs < FILE_HEADER_SIZE || hs > data.len() {
            return Err(NitroError::HeaderSize(header.header_size));
        }
        let n = header.data_blocks as usize;
        let extra = sizes.uncounted(n);
        let fs = header.file_size as usize + extra;
        if fs > data.len() || (header.file_size as usize) < hs {
            return Err(NitroError::FileSize {
                declared: header.file_size,
                have: data.len(),
            });
        }
        let bytes = &data[..fs];
        let table_end = match layout {
            BlockLayout::Sequential => hs,
            BlockLayout::OffsetTable => hs + 4 * n,
        };
        if table_end > fs {
            return Err(NitroError::Truncated {
                what: "block offset table",
                need: table_end,
                have: fs,
            });
        }
        let mut blocks = Vec::with_capacity(n);
        let mut off = table_end;
        for index in 0..n {
            if layout == BlockLayout::OffsetTable {
                let at = u32_at(bytes, hs + 4 * index) as usize;
                if at < off {
                    return Err(NitroError::BlockOffset {
                        index,
                        offset: at,
                        min: off,
                    });
                }
                off = at;
            }
            if allow_missing && index > 0 && off == fs && layout == BlockLayout::Sequential {
                break;
            }
            if off.checked_add(BLOCK_HEADER_SIZE).is_none_or(|e| e > fs) {
                return Err(NitroError::Truncated {
                    what: "block header",
                    need: off.saturating_add(BLOCK_HEADER_SIZE),
                    have: fs,
                });
            }
            let kind = Signature([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
            let size = u32_at(bytes, off + 4);
            let extent = match sizes {
                BlockSizes::IncludeHeader
                | BlockSizes::FileSizeExcludesHeaders
                | BlockSizes::Unset
                    if (size as usize) < BLOCK_HEADER_SIZE =>
                {
                    None
                }
                BlockSizes::IncludeHeader
                | BlockSizes::FileSizeExcludesHeaders
                | BlockSizes::Unset => Some(size as usize),
                BlockSizes::ExcludeHeader => (size as usize).checked_add(BLOCK_HEADER_SIZE),
            };
            let end = match extent.and_then(|x| off.checked_add(x)).filter(|&e| e <= fs) {
                Some(e) => e,
                None => {
                    return Err(NitroError::BlockSize {
                        index,
                        offset: off,
                        size,
                    })
                }
            };
            blocks.push(Block {
                kind,
                offset: off,
                size,
                payload: &bytes[off + BLOCK_HEADER_SIZE..end],
            });
            off = end;
        }
        Ok(Self {
            header,
            blocks,
            bytes,
            trailing: &data[fs..],
            layout,
            block_sizes: sizes,
        })
    }

    /// Parse and require a signature (either reading).
    pub fn parse_expecting(data: &'a [u8], signature: &[u8; 4]) -> Result<Self, NitroError> {
        let file = Self::parse(data)?;
        if !file.header.signature.is(signature) {
            return Err(NitroError::UnexpectedSignature {
                expected: *signature,
                found: file.header.signature,
            });
        }
        Ok(file)
    }

    /// The first block of a kind (either reading).
    pub fn block(&self, kind: &[u8; 4]) -> Option<&Block<'a>> {
        self.blocks.iter().find(|b| b.kind.is(kind))
    }

    /// Bytes between the 16-byte header and `headerSize` (extended header, if any).
    pub fn header_extension(&self) -> &'a [u8] {
        &self.bytes[FILE_HEADER_SIZE..self.header.header_size as usize]
    }

    /// Bytes after the last block and before the end of the file (normally empty).
    pub fn slack(&self) -> &'a [u8] {
        let end = self
            .blocks
            .last()
            .map(Block::end)
            .unwrap_or(self.blocks_start());
        &self.bytes[end..]
    }

    /// True when the file stores [`BYTE_ORDER_MARK_ZERO`].
    pub fn byte_order_zero(&self) -> bool {
        self.header.byte_order == BYTE_ORDER_MARK_ZERO
    }

    /// Blocks counted by `dataBlocks` but absent (only with
    /// [`ParseOptions::allow_missing_blocks`]; otherwise always 0).
    pub fn missing_blocks(&self) -> usize {
        (self.header.data_blocks as usize).saturating_sub(self.blocks.len())
    }

    /// True when the file stores the byte-order mark as [`BYTE_ORDER_MARK_SWAPPED`].
    pub fn byte_order_swapped(&self) -> bool {
        self.header.byte_order == BYTE_ORDER_MARK_SWAPPED
    }

    /// Where block data may start: `headerSize`, plus the offset table in
    /// [`BlockLayout::OffsetTable`].
    pub fn blocks_start(&self) -> usize {
        let hs = self.header.header_size as usize;
        match self.layout {
            BlockLayout::Sequential => hs,
            BlockLayout::OffsetTable => hs + 4 * self.blocks.len(),
        }
    }

    /// Bytes before block `index`: after the offset table (or the previous block) and before
    /// the block header. Always empty in [`BlockLayout::Sequential`].
    pub fn gap_before(&self, index: usize) -> &'a [u8] {
        let start = match index {
            0 => self.blocks_start(),
            i => self.blocks[i - 1].end(),
        };
        &self.bytes[start..self.blocks[index].offset]
    }
}

/// Write a file from a signature, version and `(kind, payload)` blocks, with a 16-byte
/// header and recomputed sizes. Byte-exact for files whose header is exactly 16 bytes and
/// whose blocks are contiguous; formats with extended headers or slack write their own.
pub fn write_file(signature: Signature, version: u16, blocks: &[(Signature, &[u8])]) -> Vec<u8> {
    let body: usize = blocks
        .iter()
        .map(|(_, p)| BLOCK_HEADER_SIZE + p.len())
        .sum();
    let header = FileHeader {
        signature,
        byte_order: BYTE_ORDER_LITTLE,
        version,
        file_size: (FILE_HEADER_SIZE + body) as u32,
        header_size: FILE_HEADER_SIZE as u16,
        data_blocks: blocks.len() as u16,
    };
    let mut out = Vec::with_capacity(FILE_HEADER_SIZE + body);
    out.extend_from_slice(&header.to_bytes());
    for (kind, payload) in blocks {
        out.extend_from_slice(&kind.0);
        out.extend_from_slice(&((BLOCK_HEADER_SIZE + payload.len()) as u32).to_le_bytes());
        out.extend_from_slice(payload);
    }
    out
}

/// Write a file in [`BlockLayout::OffsetTable`] framing: the 16-byte `header` (with
/// `fileSize` and `dataBlocks` recomputed and `headerSize` set to 16), the block-offset
/// table, then for each block its leading gap and its whole bytes (block header included),
/// then `slack`. Byte-exact for any file [`NitroFile::parse_with`] reads with
/// [`ParseOptions::offset_table`] and a 16-byte header.
pub fn write_offset_table_file(
    header: FileHeader,
    blocks: &[(&[u8], &[u8])],
    slack: &[u8],
) -> Vec<u8> {
    let n = blocks.len();
    let base = FILE_HEADER_SIZE + 4 * n;
    let mut body = Vec::new();
    let mut offsets = Vec::with_capacity(n);
    for (gap, block) in blocks {
        body.extend_from_slice(gap);
        offsets.push((base + body.len()) as u32);
        body.extend_from_slice(block);
    }
    body.extend_from_slice(slack);
    let mut h = header;
    h.header_size = FILE_HEADER_SIZE as u16;
    h.data_blocks = n as u16;
    h.file_size = (base + body.len()) as u32;
    let mut out = Vec::with_capacity(base + body.len());
    out.extend_from_slice(&h.to_bytes());
    for o in offsets {
        out.extend_from_slice(&o.to_le_bytes());
    }
    out.extend_from_slice(&body);
    out
}
