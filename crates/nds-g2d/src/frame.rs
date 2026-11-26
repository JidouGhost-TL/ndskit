//! The NITRO-System framing shared by every G2D file, kept exact for byte-identical writes.
#[allow(unused_imports)]
use crate::prelude::*;

use nds_nitro::{
    NitroError, NitroFile, ParseOptions, Signature, BLOCK_HEADER_SIZE, BYTE_ORDER_LITTLE,
    FILE_HEADER_SIZE,
};

use crate::error::{G2dError, Result};

/// `NNS_G2D_BLKSIG_NAMELABEL`.
pub const BLOCK_LABL: [u8; 4] = *b"LABL";
/// `NNS_G2D_BLKSIG_USEREXT`.
pub const BLOCK_UEXT: [u8; 4] = *b"UEXT";

/// A block this crate keeps as bytes: `UEXT` user extension, `LABL` name labels, or any
/// block kind the format does not define.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawBlock {
    pub kind: Signature,
    /// Bytes after the 8-byte block header.
    pub payload: Vec<u8>,
}

impl RawBlock {
    /// True for a `UEXT` user extension block.
    pub fn is_user_extension(&self) -> bool {
        self.kind.is(&BLOCK_UEXT)
    }

    /// True for a `LABL` name label block.
    pub fn is_name_label(&self) -> bool {
        self.kind.is(&BLOCK_LABL)
    }
}

/// File-level framing around the blocks: signature, version and every byte the block
/// list does not account for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Signature as stored (little-endian G2D files store `'NCLR'` as `RLCN`).
    pub signature: Signature,
    /// `version`: major in the high byte, minor in the low byte.
    pub version: u16,
    /// `byteOrder` as stored: [`BYTE_ORDER_LITTLE`], or `0x0000` in files read with
    /// [`ParseOptions::allow_zero_byte_order`].
    pub byte_order: u16,
    /// Blocks `dataBlocks` counts that the file does not hold (files read with
    /// [`ParseOptions::allow_missing_blocks`]; normally 0). Written back into
    /// `dataBlocks`.
    pub missing_blocks: u16,
    /// Bytes between the 16-byte header and `headerSize` (normally empty).
    pub header_extension: Vec<u8>,
    /// Bytes after the last block inside `fileSize` (normally empty).
    pub slack: Vec<u8>,
    /// Bytes after `fileSize` in the buffer, such as alignment padding.
    pub trailing: Vec<u8>,
    /// The `fileSize` field when it does not match the bytes it frames (non-SDK writer
    /// quirks: a size that leaves out a leading block, or one a few bytes past the end
    /// of the file). `None` when consistent.
    pub declared_file_size: Option<u32>,
    /// Set when the last block's `size` field disagrees with its data (non-SDK writer
    /// quirks): shorter than the data, which then continues into the slack and the
    /// bytes after `fileSize`, or running past `fileSize`.
    pub overrun: Option<Overrun>,
}

/// How a short last block was extended to cover its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overrun {
    /// The block `size` field as stored.
    pub block_size: u32,
    /// How many of the absorbed bytes lay after `fileSize`.
    pub from_trailing: u32,
}

impl Frame {
    /// A plain frame: 16-byte header, no slack, nothing trailing.
    pub fn new(signature: [u8; 4], version: u16) -> Self {
        let [a, b, c, d] = signature;
        Self {
            signature: Signature([d, c, b, a]),
            version,
            byte_order: BYTE_ORDER_LITTLE,
            missing_blocks: 0,
            header_extension: Vec::new(),
            slack: Vec::new(),
            trailing: Vec::new(),
            declared_file_size: None,
            overrun: None,
        }
    }

    /// Extend the last block's `payload` by `extra` bytes taken from the slack and then
    /// the trailing bytes, recording the stored block size. False (and nothing changed)
    /// when not enough bytes follow.
    pub(crate) fn absorb(&mut self, payload: &mut Vec<u8>, extra: usize, block_size: u32) -> bool {
        if extra == 0 || self.overrun.is_some() || self.slack.len() + self.trailing.len() < extra {
            return false;
        }
        let from_slack = extra.min(self.slack.len());
        payload.extend(self.slack.drain(..from_slack));
        let from_trailing = extra - from_slack;
        payload.extend(self.trailing.drain(..from_trailing));
        self.overrun = Some(Overrun {
            block_size,
            from_trailing: from_trailing as u32,
        });
        true
    }

    /// Major version (high byte).
    pub fn major(&self) -> u8 {
        (self.version >> 8) as u8
    }

    /// Minor version (low byte).
    pub fn minor(&self) -> u8 {
        self.version as u8
    }
}

/// Parse the framing and require one of `signatures`.
///
/// When `fileSize` disagrees with the buffer (too small for the blocks, or larger than
/// the bytes present) and the whole buffer frames correctly, the buffer length is used
/// and the stored value kept in [`Frame::declared_file_size`].
pub(crate) fn parse_frame(
    data: &[u8],
    signatures: &[&[u8; 4]],
    options: &ParseOptions,
) -> Result<(Frame, OwnedFile)> {
    // Image files keep the documented block layout; header-exclusive block sizes are
    // not modelled here (the writer could not reproduce them).
    let options = &ParseOptions {
        lenient_block_sizes: false,
        layout: nds_nitro::BlockLayout::Sequential,
        ..*options
    };
    let first = match NitroFile::parse_with(data, options) {
        Ok(f) => return finish(OwnedFile::from_file(&f), None, None, signatures),
        Err(e) => e,
    };
    if matches!(first, NitroError::ByteOrder(_)) {
        return Err(first.into());
    }
    // The mark was accepted by the framing parse above; read the rest of the header.
    let header = nds_nitro::read_header_allowing(data, &[read_bom(data)])?;
    // A `fileSize` that disagrees with the bytes framed: use the buffer length.
    if matches!(
        first,
        NitroError::BlockSize { .. } | NitroError::FileSize { .. }
    ) {
        let mut patched = data.to_vec();
        patched[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
        if let Ok(f) = NitroFile::parse_with(&patched, options) {
            return finish(
                OwnedFile::from_file(&f),
                Some(header.file_size),
                None,
                signatures,
            );
        }
    }
    // A stored file cut short inside a block (lenient only): `fileSize` and that block's
    // `size` count bytes the buffer does not have, and any later declared blocks are
    // absent. Frame the cut block up to the buffer end and keep the declared values; the
    // block's own content must still be whole, which the format parsers check.
    if let NitroError::FileSize { declared, have } = first {
        if options.allow_missing_blocks && declared as usize > have {
            if let Some(r) = cut_short(data, &header, options, signatures) {
                return r;
            }
        }
    }
    // A last block whose size runs past `fileSize`: frame it up to `fileSize` and keep
    // the stored size.
    if let NitroError::BlockSize {
        index,
        offset,
        size,
    } = first
    {
        let fs = header.file_size as usize;
        if index + 1 == header.data_blocks as usize && fs <= data.len() && offset + 8 <= fs {
            let mut patched = data.to_vec();
            patched[offset + 4..offset + 8].copy_from_slice(&((fs - offset) as u32).to_le_bytes());
            if let Ok(f) = NitroFile::parse_with(&patched, options) {
                let over = Overrun {
                    block_size: size,
                    from_trailing: 0,
                };
                return finish(OwnedFile::from_file(&f), None, Some(over), signatures);
            }
        }
        // The same, lenient only, when blocks declared after it are absent (the file ends
        // at `fileSize` inside the declared extent of an earlier block).
        let n = header.data_blocks as usize;
        if options.allow_missing_blocks
            && index + 1 < n
            && fs <= data.len()
            && offset + 8 <= fs
            && offset + size as usize > fs
        {
            let mut patched = data.to_vec();
            patched[14..16].copy_from_slice(&((index + 1) as u16).to_le_bytes());
            patched[offset + 4..offset + 8].copy_from_slice(&((fs - offset) as u32).to_le_bytes());
            if let Ok(f) = NitroFile::parse_with(&patched, options) {
                let mut file = OwnedFile::from_file(&f);
                file.missing_blocks = (n - index - 1) as u16;
                let over = Overrun {
                    block_size: size,
                    from_trailing: 0,
                };
                return finish(file, None, Some(over), signatures);
            }
        }
    }
    Err(first.into())
}

/// [`parse_frame`]'s reading of a file cut short inside block `k`: blocks before `k` whole,
/// block `k` running past the buffer end (but declared to end within `fileSize`), and
/// every block after `k` absent.
fn cut_short(
    data: &[u8],
    header: &nds_nitro::FileHeader,
    options: &ParseOptions,
    signatures: &[&[u8; 4]],
) -> Option<Result<(Frame, OwnedFile)>> {
    let (hs, n, declared) = (
        header.header_size as usize,
        header.data_blocks as usize,
        header.file_size as usize,
    );
    let mut off = hs;
    let mut cut = None;
    for k in 0..n {
        if off + BLOCK_HEADER_SIZE > data.len() {
            return None;
        }
        let size = u32::from_le_bytes(data[off + 4..off + 8].try_into().ok()?) as usize;
        if size < BLOCK_HEADER_SIZE {
            return None;
        }
        if off + size > data.len() {
            cut = Some((k, off, size));
            break;
        }
        off += size;
    }
    let (k, at, size) = cut?;
    // The cut block must end within `fileSize`, exactly at it when it is the last block.
    if at + size > declared || (k + 1 == n && at + size != declared) {
        return None;
    }
    let mut patched = data.to_vec();
    patched[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
    patched[14..16].copy_from_slice(&((k + 1) as u16).to_le_bytes());
    patched[at + 4..at + 8].copy_from_slice(&((data.len() - at) as u32).to_le_bytes());
    let strict_walk = ParseOptions {
        allow_missing_blocks: false,
        ..*options
    };
    let f = NitroFile::parse_with(&patched, &strict_walk).ok()?;
    let mut file = OwnedFile::from_file(&f);
    file.missing_blocks = (n - k - 1) as u16;
    let over = Overrun {
        block_size: size as u32,
        from_trailing: 0,
    };
    Some(finish(file, Some(header.file_size), Some(over), signatures))
}

fn finish(
    file: OwnedFile,
    declared: Option<u32>,
    overrun: Option<Overrun>,
    signatures: &[&[u8; 4]],
) -> Result<(Frame, OwnedFile)> {
    if !signatures.iter().any(|s| file.signature.is(s)) {
        return Err(G2dError::Signature(file.signature));
    }
    let frame = Frame {
        signature: file.signature,
        version: file.version,
        byte_order: file.byte_order,
        missing_blocks: file.missing_blocks,
        header_extension: file.header_extension.clone(),
        slack: file.slack.clone(),
        trailing: file.trailing.clone(),
        declared_file_size: declared,
        overrun,
    };
    Ok((frame, file))
}

/// The parts of a framed file the format parsers consume.
pub(crate) struct OwnedFile {
    signature: Signature,
    version: u16,
    byte_order: u16,
    missing_blocks: u16,
    header_extension: Vec<u8>,
    slack: Vec<u8>,
    trailing: Vec<u8>,
    pub blocks: Vec<OwnedBlock>,
}

pub(crate) struct OwnedBlock {
    pub kind: Signature,
    pub size: u32,
    pub payload: Vec<u8>,
}

impl OwnedFile {
    fn from_file(f: &NitroFile<'_>) -> Self {
        Self {
            signature: f.header.signature,
            version: f.header.version,
            byte_order: f.header.byte_order,
            missing_blocks: f.missing_blocks() as u16,
            header_extension: f.header_extension().to_vec(),
            slack: f.slack().to_vec(),
            trailing: f.trailing.to_vec(),
            blocks: f
                .blocks
                .iter()
                .map(|b| OwnedBlock {
                    kind: b.kind,
                    size: b.size,
                    payload: b.payload.to_vec(),
                })
                .collect(),
        }
    }
}

/// Write a frame around already-encoded `(kind, payload)` blocks.
pub(crate) fn write_frame(frame: &Frame, blocks: &[(Signature, Vec<u8>)]) -> Vec<u8> {
    let header_size = FILE_HEADER_SIZE + frame.header_extension.len();
    let body: usize = blocks
        .iter()
        .map(|(_, p)| BLOCK_HEADER_SIZE + p.len())
        .sum();
    let from_trailing = frame.overrun.map_or(0, |o| o.from_trailing as usize);
    let file_size = header_size + body + frame.slack.len() - from_trailing;
    let mut out = Vec::with_capacity(file_size + frame.trailing.len());
    out.extend_from_slice(&frame.signature.0);
    out.extend_from_slice(&frame.byte_order.to_le_bytes());
    out.extend_from_slice(&frame.version.to_le_bytes());
    let stored_size = frame.declared_file_size.unwrap_or(file_size as u32);
    out.extend_from_slice(&stored_size.to_le_bytes());
    out.extend_from_slice(&(header_size as u16).to_le_bytes());
    out.extend_from_slice(&(blocks.len() as u16 + frame.missing_blocks).to_le_bytes());
    out.extend_from_slice(&frame.header_extension);
    for (i, (kind, payload)) in blocks.iter().enumerate() {
        let size = match frame.overrun {
            Some(o) if i + 1 == blocks.len() => o.block_size,
            _ => (BLOCK_HEADER_SIZE + payload.len()) as u32,
        };
        out.extend_from_slice(&kind.0);
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(payload);
    }
    out.extend_from_slice(&frame.slack);
    out.extend_from_slice(&frame.trailing);
    out
}

/// The stored form of a block signature for a little-endian G2D file (`'CHAR'` -> `RAHC`).
pub(crate) fn stored(name: &[u8; 4]) -> Signature {
    let [a, b, c, d] = *name;
    Signature([d, c, b, a])
}

/// The stored `byteOrder` (only meaningful after a framing parse accepted it).
fn read_bom(data: &[u8]) -> u16 {
    data.get(4..6)
        .map_or(BYTE_ORDER_LITTLE, |b| u16::from_le_bytes([b[0], b[1]]))
}
