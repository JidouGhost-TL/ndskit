//! G3D file framing: the NITRO-System 16-byte header followed by `dataBlocks` block
//! offsets.
//!
//! Source: `G3D_BinaryFormat.pdf` §3.1.1–3.1.2 (FileHeader: `HeaderInfo` with
//! `headerSize = 16`, then `u32 offset[dataBlocks]` from the file start) and
//! `res_struct.h` `NNSG3dResFileHeader` / `NNSG3dResDataBlockHeader`. The 16-byte header
//! itself is read with `nds-nitro`; unlike most NITRO-System files, G3D blocks are not
//! chained after `headerSize` but located through the offset table, and both the file and
//! block signatures are stored in reading order (`BCA0`, `JNT0`).
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use nds_nitro::{FileHeader, Signature, BYTE_ORDER_LITTLE, FILE_HEADER_SIZE};

use crate::layout::{Canvas, Claims, Residue};

/// A block after the first one, kept verbatim. The G3D documents give animation files a
/// single block; some corpus files append further blocks (for example `TRG0`) that the
/// G3D runtime does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawBlock {
    /// The whole block, its 8-byte header included.
    pub bytes: Vec<u8>,
}

impl RawBlock {
    /// The block kind as stored.
    pub fn kind(&self) -> [u8; 4] {
        self.bytes[..4].try_into().unwrap()
    }
}

/// The framing of a G3D animation file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct G3dFrame {
    pub header: FileHeader,
    /// `offset[dataBlocks]`: file offsets of the blocks; block 0 is the animation set.
    pub offsets: Vec<u32>,
    /// Blocks 1.. (undocumented extras).
    pub extra: Vec<RawBlock>,
    /// Non-zero bytes outside the header, offset table and blocks (file offsets).
    pub filler: Residue,
    /// Bytes between the end of the last block and `fileSize`.
    pub tail_len: u32,
    /// Bytes after `fileSize` in the buffer, kept verbatim: alignment padding (files
    /// padded to a 512-byte multiple) or further data stored behind the file.
    pub trailing: Vec<u8>,
}

/// The parsed framing plus the block bytes it locates.
pub(crate) struct Framed<'a> {
    pub frame: G3dFrame,
    /// Block 0, from its 8-byte header to `offset + size`.
    pub block: &'a [u8],
}

/// At most this many blocks in one file.
pub const MAX_BLOCKS: usize = 16;

fn block_at(data: &[u8], off: usize) -> Result<usize> {
    if off.checked_add(8).is_none_or(|e| e > data.len()) {
        return Err(Error::InvalidField {
            what: "block offset",
            value: off as u64,
        });
    }
    let size = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap()) as usize;
    off.checked_add(size)
        .filter(|&e| e <= data.len() && size >= 8)
        .ok_or(Error::InvalidField {
            what: "block size",
            value: size as u64,
        })
}

impl G3dFrame {
    /// Parse a file whose signature is `sig` and whose first block is `kind`.
    pub(crate) fn parse<'a>(data: &'a [u8], sig: &[u8; 4], kind: &[u8; 4]) -> Result<Framed<'a>> {
        let header = nds_nitro::read_header(data).map_err(|e| Error::Malformed(e.to_string()))?;
        if &header.signature.as_stored() != sig {
            return Err(Error::Malformed(format!(
                "signature {:?} is not {:?}",
                header.signature,
                String::from_utf8_lossy(sig)
            )));
        }
        debug_assert_eq!(header.byte_order, BYTE_ORDER_LITTLE);
        if header.header_size as usize != FILE_HEADER_SIZE {
            return Err(Error::InvalidField {
                what: "headerSize",
                value: header.header_size as u64,
            });
        }
        let nb = header.data_blocks as usize;
        if nb == 0 || nb > MAX_BLOCKS {
            return Err(Error::InvalidField {
                what: "dataBlocks",
                value: nb as u64,
            });
        }
        let fs = header.file_size as usize;
        if fs > data.len() {
            return Err(Error::Truncated {
                offset: 0,
                needed: fs,
                available: data.len(),
            });
        }
        let trailing = data[fs..].to_vec();
        let data = &data[..fs];
        let table_end = FILE_HEADER_SIZE + 4 * nb;
        if fs < table_end {
            return Err(Error::Truncated {
                offset: FILE_HEADER_SIZE,
                needed: 4 * nb,
                available: fs.saturating_sub(FILE_HEADER_SIZE),
            });
        }
        let offsets: Vec<u32> = (0..nb)
            .map(|i| u32::from_le_bytes(data[16 + 4 * i..20 + 4 * i].try_into().unwrap()))
            .collect();
        let mut claims = Claims::default();
        claims.claim(0, table_end);
        let mut ranges = Vec::with_capacity(nb);
        for (i, &o) in offsets.iter().enumerate() {
            let o = o as usize;
            if o < table_end {
                return Err(Error::InvalidField {
                    what: "block offset",
                    value: o as u64,
                });
            }
            let end = block_at(data, o)?;
            if i == 0 && &data[o..o + 4] != kind {
                return Err(Error::Malformed(format!(
                    "block kind {:?} is not {:?}",
                    String::from_utf8_lossy(&data[o..o + 4]),
                    String::from_utf8_lossy(kind)
                )));
            }
            if i > 0 && !data[o..o + 4].iter().all(|c| c.is_ascii_alphanumeric()) {
                return Err(Error::Malformed(format!("block {i} has a non-text kind")));
            }
            claims.claim(o, end - o);
            ranges.push((o, end));
        }
        let mut sorted = ranges.clone();
        sorted.sort_unstable();
        if sorted.windows(2).any(|w| w[1].0 < w[0].1) {
            return Err(Error::Malformed("blocks overlap".into()));
        }
        let last_end = sorted.last().map_or(table_end, |r| r.1);
        let frame = G3dFrame {
            header,
            offsets,
            extra: ranges[1..]
                .iter()
                .map(|&(s, e)| RawBlock {
                    bytes: data[s..e].to_vec(),
                })
                .collect(),
            filler: claims.residue(data),
            tail_len: (fs - last_end) as u32,
            trailing,
        };
        Ok(Framed {
            frame,
            block: &data[ranges[0].0..ranges[0].1],
        })
    }

    /// Assemble the file around block 0; `fileSize` and the block count are recomputed.
    pub(crate) fn write(&self, block: &[u8]) -> Result<Vec<u8>> {
        if self.offsets.len() != self.extra.len() + 1 || self.offsets.len() > MAX_BLOCKS {
            return Err(Error::Malformed(format!(
                "{} block offsets for {} blocks",
                self.offsets.len(),
                self.extra.len() + 1
            )));
        }
        let blocks: Vec<&[u8]> = core::iter::once(block)
            .chain(self.extra.iter().map(|b| b.bytes.as_slice()))
            .collect();
        let mut end = FILE_HEADER_SIZE + 4 * self.offsets.len();
        for (o, b) in self.offsets.iter().zip(&blocks) {
            end = end.max(*o as usize + b.len());
        }
        let total = end + self.tail_len as usize;
        let mut header = self.header;
        header.file_size = u32::try_from(total).map_err(|_| Error::ResourceLimit {
            resource: "file size",
            requested: total as u64,
            limit: u32::MAX as u64,
        })?;
        header.header_size = FILE_HEADER_SIZE as u16;
        header.data_blocks = self.offsets.len() as u16;
        let mut c = Canvas::new(total);
        c.residue(&self.filler)?;
        c.put(0, &header.to_bytes())?;
        for (i, (o, b)) in self.offsets.iter().zip(&blocks).enumerate() {
            c.u32(FILE_HEADER_SIZE + 4 * i, *o)?;
            c.put(*o as usize, b)?;
        }
        let mut out = c.into_bytes();
        out.extend_from_slice(&self.trailing);
        Ok(out)
    }

    /// A fresh frame for a new single-block file of signature `sig` (version 1.0).
    pub fn new(sig: [u8; 4]) -> Self {
        Self {
            header: FileHeader {
                signature: Signature(sig),
                byte_order: BYTE_ORDER_LITTLE,
                version: 0x0100,
                file_size: 0,
                header_size: FILE_HEADER_SIZE as u16,
                data_blocks: 1,
            },
            offsets: vec![(FILE_HEADER_SIZE + 4) as u32],
            extra: Vec::new(),
            filler: Residue::default(),
            tail_len: 0,
            trailing: Vec::new(),
        }
    }
}
