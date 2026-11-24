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
#![forbid(unsafe_code)]

use std::fmt;

/// `byteOrder` value of a little-endian file (all DS data).
pub const BYTE_ORDER_LITTLE: u16 = 0xFEFF;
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

impl std::error::Error for NitroError {}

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

/// A framed NITRO-System file borrowed from a buffer.
#[derive(Debug, Clone)]
pub struct NitroFile<'a> {
    pub header: FileHeader,
    pub blocks: Vec<Block<'a>>,
    /// The file bytes, `fileSize` long.
    pub bytes: &'a [u8],
    /// Bytes after `fileSize` in the buffer (alignment padding, usually empty).
    pub trailing: &'a [u8],
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Read only the file header (cheap sniffing).
pub fn read_header(data: &[u8]) -> Result<FileHeader, NitroError> {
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
    if header.byte_order != BYTE_ORDER_LITTLE {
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
    pub fn parse(data: &'a [u8]) -> Result<Self, NitroError> {
        let header = read_header(data)?;
        let hs = header.header_size as usize;
        if hs < FILE_HEADER_SIZE || hs > data.len() {
            return Err(NitroError::HeaderSize(header.header_size));
        }
        let fs = header.file_size as usize;
        if fs > data.len() || fs < hs {
            return Err(NitroError::FileSize {
                declared: header.file_size,
                have: data.len(),
            });
        }
        let bytes = &data[..fs];
        let mut blocks = Vec::with_capacity(header.data_blocks as usize);
        let mut off = hs;
        for index in 0..header.data_blocks as usize {
            if off + BLOCK_HEADER_SIZE > fs {
                return Err(NitroError::Truncated {
                    what: "block header",
                    need: off + BLOCK_HEADER_SIZE,
                    have: fs,
                });
            }
            let kind = Signature([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
            let size = u32_at(bytes, off + 4);
            let end = off.checked_add(size as usize).filter(|&e| e <= fs);
            let end = match end {
                Some(e) if size as usize >= BLOCK_HEADER_SIZE => e,
                _ => {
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

    /// Bytes after the last block and before `fileSize` (normally empty).
    pub fn slack(&self) -> &'a [u8] {
        let end = self
            .blocks
            .last()
            .map(|b| b.offset + b.size as usize)
            .unwrap_or(self.header.header_size as usize);
        &self.bytes[end..]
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
