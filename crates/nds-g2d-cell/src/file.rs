//! The file: common NITRO-System framing around one bank block plus the optional
//! common `LABL` and `UEXT` blocks (BinaryFormat tables 3-1, 4-1, 7-1, 8-1).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::label::LabelBlock;
use crate::{Error, Result};
use nds_nitro::{BlockSizes, NitroFile, ParseOptions, BYTE_ORDER_LITTLE, FILE_HEADER_SIZE};

/// A bank block payload (the bytes after the 8-byte block header).
pub trait Bank: Sized {
    /// Block signature in reading order (`CEBK`, `ABNK`, `MCBK`, `ENBK`).
    const BLOCK: [u8; 4];
    /// Parse the payload; offsets inside are relative to its first byte.
    fn parse_payload(payload: &[u8]) -> Result<Self>;
    /// [`Bank::parse_payload`], also accepting the field quirks of the early converter
    /// whose files need [`ParseOptions::lenient_block_sizes`]. Defaults to the strict
    /// parse.
    fn parse_payload_lenient(payload: &[u8]) -> Result<Self> {
        Self::parse_payload(payload)
    }
    /// Write the payload back.
    fn to_payload(&self) -> Result<Vec<u8>>;
}

/// One data block, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileBlock {
    /// The bank block; its content is [`G2dFile::bank`].
    Bank,
    /// `LABL` name label block.
    Labels(LabelBlock),
    /// `UEXT` user extension block. Its content is user-defined (BinaryFormat lists it
    /// as a common optional block without a layout), so it is kept as bytes.
    UserExt(Vec<u8>),
    /// Any other block, kept as bytes. `kind` is in reading order.
    Other { kind: [u8; 4], payload: Vec<u8> },
}

/// A parsed G2D file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct G2dFile<B> {
    /// File signature in reading order (`NCER`, `NANR`, ...).
    pub signature: [u8; 4],
    /// `version` (major in the high byte; all known files are 1.0).
    pub version: u16,
    /// `byteOrder` as stored: `0xFEFF`, or `0x0000` in files read with
    /// [`ParseOptions::allow_zero_byte_order`].
    pub byte_order: u16,
    /// Blocks `dataBlocks` counts that are absent (files read with
    /// [`ParseOptions::allow_missing_blocks`]; normally 0). Written back into `dataBlocks`.
    pub missing_blocks: u16,
    /// Bytes between the 16-byte header and `headerSize` (normally none).
    pub header_extension: Vec<u8>,
    pub bank: B,
    pub blocks: Vec<FileBlock>,
    /// Bytes after the last block and before `fileSize`.
    pub slack: Vec<u8>,
    /// Bytes after `fileSize` in the stored member (archive alignment or leftovers).
    pub trailing: Vec<u8>,
    /// What the stored block sizes and `fileSize` count. Always
    /// [`BlockSizes::IncludeHeader`] (the documented rule) unless the file was read with
    /// [`ParseOptions::lenient_block_sizes`]; [`G2dFile::to_bytes`] writes the same rule.
    pub block_sizes: BlockSizes,
}

fn rev(s: [u8; 4]) -> [u8; 4] {
    [s[3], s[2], s[1], s[0]]
}

impl<B: Bank> G2dFile<B> {
    /// A version 1.0 file holding just `bank` (and `labels`, when given, as `LABL`).
    pub fn new(signature: [u8; 4], bank: B, labels: Option<LabelBlock>) -> Self {
        let mut blocks = vec![FileBlock::Bank];
        blocks.extend(labels.map(FileBlock::Labels));
        Self {
            signature,
            version: 0x0100,
            byte_order: BYTE_ORDER_LITTLE,
            missing_blocks: 0,
            header_extension: Vec::new(),
            bank,
            blocks,
            slack: Vec::new(),
            trailing: Vec::new(),
            block_sizes: BlockSizes::IncludeHeader,
        }
    }

    /// Parse a file whose signature (reading order) must be `signature`. Strict framing.
    pub fn parse(data: &[u8], signature: [u8; 4]) -> Result<Self> {
        Self::parse_with(data, signature, &ParseOptions::strict())
    }

    /// [`G2dFile::parse`] with opt-in framing relaxations, such as
    /// [`ParseOptions::with_lenient_block_sizes`] for early files whose block sizes and
    /// `fileSize` leave out the 8-byte block headers. That option also turns on
    /// [`Bank::parse_payload_lenient`]: the same early converter leaves undefined bits set
    /// in `cellBankAttr`, which are then kept verbatim instead of rejected.
    pub fn parse_with(data: &[u8], signature: [u8; 4], options: &ParseOptions) -> Result<Self> {
        let f = NitroFile::parse_with(data, options)?;
        // Multi-char u32 constants: a little-endian file stores 'NCER' as `RECN`.
        if f.header.signature.as_stored() != rev(signature) {
            return Err(Error::Invalid {
                what: "file signature",
                value: u32::from_le_bytes(f.header.signature.as_stored()),
            });
        }
        let early = matches!(f.header.version, crate::EARLY_VERSION | crate::ALT_VERSION)
            && !options.is_strict();
        if f.header.version >> 8 != 1 && !early {
            return Err(Error::Invalid {
                what: "major version",
                value: f.header.version as u32,
            });
        }
        let mut bank = None;
        let mut blocks = Vec::with_capacity(f.blocks.len());
        for b in &f.blocks {
            let kind = rev(b.kind.as_stored());
            if kind == B::BLOCK {
                if bank.is_some() {
                    return Err(Error::Blocks("bank block appears twice"));
                }
                bank = Some(if options.lenient_block_sizes {
                    B::parse_payload_lenient(b.payload)?
                } else {
                    B::parse_payload(b.payload)?
                });
                blocks.push(FileBlock::Bank);
            } else if &kind == b"LABL" {
                blocks.push(FileBlock::Labels(LabelBlock::parse(b.payload)));
            } else if &kind == b"UEXT" {
                blocks.push(FileBlock::UserExt(b.payload.to_vec()));
            } else {
                blocks.push(FileBlock::Other {
                    kind,
                    payload: b.payload.to_vec(),
                });
            }
        }
        let bank = bank.ok_or(Error::Blocks("bank block missing"))?;
        Ok(Self {
            signature,
            version: f.header.version,
            byte_order: f.header.byte_order,
            missing_blocks: f.missing_blocks() as u16,
            header_extension: f.header_extension().to_vec(),
            bank,
            blocks,
            slack: f.slack().to_vec(),
            trailing: f.trailing.to_vec(),
            block_sizes: f.block_sizes,
        })
    }

    /// The label block, if any.
    pub fn labels(&self) -> Option<&LabelBlock> {
        self.blocks.iter().find_map(|b| match b {
            FileBlock::Labels(l) => Some(l),
            _ => None,
        })
    }

    /// Write the file (including `trailing`), recomputing sizes and counts.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut body = Vec::new();
        for b in &self.blocks {
            let (kind, payload) = match b {
                FileBlock::Bank => (B::BLOCK, self.bank.to_payload()?),
                FileBlock::Labels(l) => (*b"LABL", l.to_bytes()),
                FileBlock::UserExt(p) => (*b"UEXT", p.clone()),
                FileBlock::Other { kind, payload } => (*kind, payload.clone()),
            };
            let size =
                u32::try_from(self.block_sizes.stored_size(payload.len())).map_err(|_| {
                    Error::Limit {
                        what: "block size",
                        value: payload.len(),
                    }
                })?;
            body.extend_from_slice(&rev(kind));
            body.extend_from_slice(&size.to_le_bytes());
            body.extend_from_slice(&payload);
        }
        body.extend_from_slice(&self.slack);
        let header_size = FILE_HEADER_SIZE + self.header_extension.len();
        let file_size = self.block_sizes.stored_file_size(
            header_size,
            header_size + body.len(),
            self.blocks.len(),
        );
        let mut out = Vec::with_capacity(file_size + self.trailing.len());
        out.extend_from_slice(&rev(self.signature));
        out.extend_from_slice(&self.byte_order.to_le_bytes());
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(
            &u32::try_from(file_size)
                .map_err(|_| Error::Limit {
                    what: "file size",
                    value: file_size,
                })?
                .to_le_bytes(),
        );
        out.extend_from_slice(&(header_size as u16).to_le_bytes());
        out.extend_from_slice(&(self.blocks.len() as u16 + self.missing_blocks).to_le_bytes());
        out.extend_from_slice(&self.header_extension);
        out.extend_from_slice(&body);
        out.extend_from_slice(&self.trailing);
        Ok(out)
    }
}
