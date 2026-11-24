//! The NITRO-System framing shared by every G2D file, kept exact for byte-identical writes.

use nds_nitro::{NitroFile, Signature, BLOCK_HEADER_SIZE, BYTE_ORDER_LITTLE, FILE_HEADER_SIZE};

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
    /// Bytes between the 16-byte header and `headerSize` (normally empty).
    pub header_extension: Vec<u8>,
    /// Bytes after the last block inside `fileSize` (normally empty).
    pub slack: Vec<u8>,
    /// Bytes after `fileSize` in the buffer, such as alignment padding.
    pub trailing: Vec<u8>,
}

impl Frame {
    /// A plain frame: 16-byte header, no slack, nothing trailing.
    pub fn new(signature: [u8; 4], version: u16) -> Self {
        let [a, b, c, d] = signature;
        Self {
            signature: Signature([d, c, b, a]),
            version,
            header_extension: Vec::new(),
            slack: Vec::new(),
            trailing: Vec::new(),
        }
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
pub(crate) fn parse_frame<'a>(
    data: &'a [u8],
    signatures: &[&[u8; 4]],
) -> Result<(Frame, NitroFile<'a>)> {
    let file = NitroFile::parse(data)?;
    if !signatures.iter().any(|s| file.header.signature.is(s)) {
        return Err(G2dError::Signature(file.header.signature));
    }
    let frame = Frame {
        signature: file.header.signature,
        version: file.header.version,
        header_extension: file.header_extension().to_vec(),
        slack: file.slack().to_vec(),
        trailing: file.trailing.to_vec(),
    };
    Ok((frame, file))
}

/// Write a frame around already-encoded `(kind, payload)` blocks.
pub(crate) fn write_frame(frame: &Frame, blocks: &[(Signature, Vec<u8>)]) -> Vec<u8> {
    let header_size = FILE_HEADER_SIZE + frame.header_extension.len();
    let body: usize = blocks
        .iter()
        .map(|(_, p)| BLOCK_HEADER_SIZE + p.len())
        .sum();
    let file_size = header_size + body + frame.slack.len();
    let mut out = Vec::with_capacity(file_size + frame.trailing.len());
    out.extend_from_slice(&frame.signature.0);
    out.extend_from_slice(&BYTE_ORDER_LITTLE.to_le_bytes());
    out.extend_from_slice(&frame.version.to_le_bytes());
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&(header_size as u16).to_le_bytes());
    out.extend_from_slice(&(blocks.len() as u16).to_le_bytes());
    out.extend_from_slice(&frame.header_extension);
    for (kind, payload) in blocks {
        out.extend_from_slice(&kind.0);
        out.extend_from_slice(&((BLOCK_HEADER_SIZE + payload.len()) as u32).to_le_bytes());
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
