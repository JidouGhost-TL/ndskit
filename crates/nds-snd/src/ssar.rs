//! SSAR: a sequence archive, several sequences sharing one command stream.
//!
//! Layout from `nnsys/snd/seqdata.h` (`NNSSndSeqArc`, `NNSSndSeqArcSeqInfo`): the NITRO
//! file header (`'SSAR'`), one `'DATA'` block with `baseOffset` (file offset of the
//! shared sequence data), `count`, then `count` records of `offset` (relative to
//! `baseOffset`; `0xFFFFFFFF` = no sequence, `NNS_SND_SEQ_ARC_INVALID_OFFSET`) and an
//! `NNSSndSeqParam`. The command stream follows up to the end of the block.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::error::{count_at, put_u16, put_u32, slice, u32_at, Result, SndError};
use crate::seq::SeqData;
use nds_nitro::{NitroFile, Signature, BLOCK_HEADER_SIZE, FILE_HEADER_SIZE};

/// `NNS_SND_SEQ_ARC_INVALID_OFFSET`.
pub const INVALID_OFFSET: u32 = 0xffff_ffff;

/// `NNSSndSeqParam`: playback parameters of one sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SeqParam {
    pub bank_no: u16,
    pub volume: u8,
    pub channel_prio: u8,
    pub player_prio: u8,
    pub player_no: u8,
    pub reserved: u16,
}

impl SeqParam {
    pub const SIZE: usize = 8;

    pub fn parse(b: &[u8], off: usize) -> Result<Self> {
        let s = slice(b, off, Self::SIZE, "NNSSndSeqParam")?;
        Ok(Self {
            bank_no: u16::from_le_bytes([s[0], s[1]]),
            volume: s[2],
            channel_prio: s[3],
            player_prio: s[4],
            player_no: s[5],
            reserved: u16::from_le_bytes([s[6], s[7]]),
        })
    }

    pub fn write(&self, out: &mut Vec<u8>) {
        put_u16(out, self.bank_no);
        out.extend_from_slice(&[
            self.volume,
            self.channel_prio,
            self.player_prio,
            self.player_no,
        ]);
        put_u16(out, self.reserved);
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "bank": self.bank_no, "volume": self.volume, "channel_prio": self.channel_prio,
            "player_prio": self.player_prio, "player": self.player_no, "reserved": self.reserved,
        })
    }
}

/// One sequence record of the archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SsarEntry {
    /// Start of track 0 in [`Ssar::data`]; `None` for an empty slot.
    pub offset: Option<u32>,
    pub param: SeqParam,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ssar {
    pub version: u16,
    pub entries: Vec<SsarEntry>,
    /// The shared command stream, decoded from every entry's offset.
    pub data: SeqData,
    /// Bytes between the record table and the data (normally none).
    pub gap: Vec<u8>,
    /// Bytes after the file's `fileSize` (alignment padding added by the archive).
    pub trailing: Vec<u8>,
}

impl Ssar {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let file = NitroFile::parse_expecting(bytes, b"SSAR")?;
        if file.header.header_size as usize != FILE_HEADER_SIZE
            || file.blocks.len() != 1
            || !file.blocks[0].kind.is(b"DATA")
            || !file.slack().is_empty()
        {
            return Err(SndError::Malformed(
                "SSAR must hold exactly one DATA block".into(),
            ));
        }
        let block = &file.blocks[0];
        let p = block.payload;
        let base = u32_at(p, 0, "SSAR baseOffset")? as usize;
        let count = count_at(p, 4, "SSAR count")? as usize;
        let table_end = block.offset + BLOCK_HEADER_SIZE + 8 + count * 12;
        let end = block.offset + block.size as usize;
        if base < table_end || base > end {
            return Err(SndError::InvalidField {
                what: "SSAR baseOffset",
                offset: block.offset + BLOCK_HEADER_SIZE,
                value: base as u64,
            });
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let o = 8 + i * 12;
            let offset = u32_at(p, o, "SSAR record")?;
            entries.push(SsarEntry {
                offset: (offset != INVALID_OFFSET).then_some(offset),
                param: SeqParam::parse(p, o + 4)?,
            });
        }
        let starts: Vec<u32> = entries.iter().filter_map(|e| e.offset).collect();
        let data = SeqData::decode(&file.bytes[base..end], &starts)?;
        Ok(Self {
            version: file.header.version,
            entries,
            data,
            gap: file.bytes[table_end..base].to_vec(),
            trailing: file.trailing.to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut payload = Vec::new();
        let base =
            FILE_HEADER_SIZE + BLOCK_HEADER_SIZE + 8 + self.entries.len() * 12 + self.gap.len();
        put_u32(&mut payload, crate::error::to_u32(base, "SSAR size")?);
        put_u32(&mut payload, self.entries.len() as u32);
        for e in &self.entries {
            put_u32(&mut payload, e.offset.unwrap_or(INVALID_OFFSET));
            e.param.write(&mut payload);
        }
        payload.extend_from_slice(&self.gap);
        payload.extend_from_slice(&self.data.encode()?);
        let mut out = nds_nitro::write_file(
            Signature(*b"SSAR"),
            self.version,
            &[(Signature(*b"DATA"), &payload)],
        );
        out.extend_from_slice(&self.trailing);
        Ok(out)
    }

    /// JSON summary of the sequence table.
    pub fn to_json(&self, names: Option<&[Option<String>]>) -> serde_json::Value {
        let seqs: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let mut v = e.param.to_json();
                v["index"] = i.into();
                v["offset"] = e.offset.into();
                if let Some(n) = names.and_then(|n| n.get(i)).and_then(|n| n.as_deref()) {
                    v["name"] = n.into();
                }
                v
            })
            .collect();
        serde_json::json!({ "format": "SSAR", "version": self.version, "sequences": seqs })
    }
}
