//! SSEQ: one binary sequence file.
//!
//! Layout from `nnsys/snd/seqdata.h` (`NNSSndSeqData`): the NITRO file header
//! (`'SSEQ'`), one `'DATA'` block whose payload starts with `baseOffset` (the file
//! offset of the sequence data), then the command stream up to the end of the block.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::error::{put_u32, u32_at, Result, SndError};
use crate::seq::SeqData;
use nds_nitro::{NitroFile, Signature, BLOCK_HEADER_SIZE, FILE_HEADER_SIZE};

/// Offset of the sequence data in a file with the standard layout.
pub const STANDARD_BASE: u32 = (FILE_HEADER_SIZE + BLOCK_HEADER_SIZE + 4) as u32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sseq {
    pub version: u16,
    /// The command stream, decoded from track 0 at offset 0.
    pub data: SeqData,
    /// Bytes between the `baseOffset` field and the data (normally none).
    pub gap: Vec<u8>,
    /// Bytes after the file's `fileSize` (alignment padding added by the archive).
    pub trailing: Vec<u8>,
}

impl Sseq {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let file = NitroFile::parse_expecting(bytes, b"SSEQ")?;
        if file.header.header_size as usize != FILE_HEADER_SIZE
            || file.blocks.len() != 1
            || !file.blocks[0].kind.is(b"DATA")
            || !file.slack().is_empty()
        {
            return Err(SndError::Malformed(
                "SSEQ must hold exactly one DATA block".into(),
            ));
        }
        let block = &file.blocks[0];
        let base = u32_at(block.payload, 0, "SSEQ baseOffset")?;
        let data_start = block.offset + BLOCK_HEADER_SIZE + 4;
        let end = block.offset + block.size as usize;
        if (base as usize) < data_start || base as usize > end {
            return Err(SndError::InvalidField {
                what: "SSEQ baseOffset",
                offset: block.offset + BLOCK_HEADER_SIZE,
                value: base.into(),
            });
        }
        let data = SeqData::decode(&file.bytes[base as usize..end], &[0])?;
        Ok(Self {
            version: file.header.version,
            data,
            gap: file.bytes[data_start..base as usize].to_vec(),
            trailing: file.trailing.to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut payload = Vec::new();
        put_u32(&mut payload, STANDARD_BASE + self.gap.len() as u32);
        payload.extend_from_slice(&self.gap);
        payload.extend_from_slice(&self.data.encode()?);
        let mut out = nds_nitro::write_file(
            Signature(*b"SSEQ"),
            self.version,
            &[(Signature(*b"DATA"), &payload)],
        );
        out.extend_from_slice(&self.trailing);
        Ok(out)
    }
}
