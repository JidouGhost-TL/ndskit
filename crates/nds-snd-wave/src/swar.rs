//! SWAR: a wave archive as `wavearc` writes it (SoundToolManual §8).
//!
//! NitroSDK `bank.h` — `SNDWaveArc`: the file header, one `DATA` block header, then
//! `SNDWaveArcLink *topLink` (runtime link, 4 bytes), `u32 reserved[7]`, `u32 waveCount`,
//! `u32 waveOffset[waveCount]`. Each offset is from the start of the file and points at an
//! `SNDWaveData`.
//!
//! Every archive in the corpus stores its waves in table order, back to back from the end
//! of the offset table to `fileSize`; [`Swar::parse`] requires that layout so that
//! [`Swar::to_bytes`] can rebuild the table exactly.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Endian;
use formatkit_layout::{
    parse_counted_offset_array_with_count, CountedOffsetArraySpec, IntWidth, OffsetBase,
};
use nds_nitro::{NitroFile, Signature};

use crate::wave::WaveData;
use crate::{u32_at, WaveError};

pub const SIGNATURE: [u8; 4] = *b"SWAR";
pub const DATA: [u8; 4] = *b"DATA";
/// Offset of `waveOffset[0]` from the file start.
pub const TABLE_OFFSET: usize = 16 + 8 + 4 + 28 + 4;
/// Upper bound on `waveCount` before allocating.
pub const MAX_WAVES: u32 = 65_536;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swar {
    pub version: u16,
    /// `topLink` as stored (a runtime pointer slot, zero in files).
    pub top_link: u32,
    /// `reserved[7]` as stored.
    pub reserved: [u32; 7],
    pub waves: Vec<WaveData>,
    /// Bytes after `fileSize` in the buffer (container alignment).
    pub trailing: Vec<u8>,
}

impl Swar {
    pub fn parse(data: &[u8]) -> Result<Self, WaveError> {
        let file = NitroFile::parse(data)?;
        if file.header.signature.as_stored() != SIGNATURE {
            return Err(WaveError::Blocks(format!(
                "signature {:?} is not SWAR",
                file.header.signature
            )));
        }
        crate::swav::expect_blocks(&file, &[DATA])?;
        let bytes = file.bytes;
        crate::need("SNDWaveArc", bytes, TABLE_OFFSET)?;
        let top_link = u32_at(bytes, 24);
        let mut reserved = [0u32; 7];
        for (i, r) in reserved.iter_mut().enumerate() {
            *r = u32_at(bytes, 28 + 4 * i);
        }
        let count = u32_at(bytes, 56);
        if count > MAX_WAVES {
            return Err(WaveError::InvalidField {
                what: "SWAR wave count",
                value: count.into(),
            });
        }
        let count = count as usize;
        let table_end = TABLE_OFFSET + 4 * count;
        crate::need("SWAR offset table", bytes, table_end)?;
        const SWAR_TOC_SPEC: CountedOffsetArraySpec = CountedOffsetArraySpec {
            array_offset: TABLE_OFFSET,
            count: 0,
            count_adjust: 0,
            entry_width: IntWidth::U32,
            endian: Endian::Little,
            offset_base: OffsetBase::Absolute,
            offset_unit: 1,
            trailing_zero_trim: false,
            has_eof_sentinel: false,
            bit_shift: 0,
            bit_mask: u64::MAX,
            skip_zero_entries: false,
            skip_sentinel: None,
            order_policy: formatkit_layout::OffsetOrderPolicy::RequireMonotonic,
            max_entries: MAX_WAVES as usize,
        };
        let spans = parse_counted_offset_array_with_count(bytes, &SWAR_TOC_SPEC, count)
            .map_err(|e| WaveError::Inconsistent(format!("SWAR offset table: {e}")))?;
        let mut waves = Vec::with_capacity(count);
        let mut pos = table_end;
        for span in spans {
            let off = span.offset as usize;
            if off != pos {
                return Err(WaveError::Inconsistent(format!(
                    "wave {} at {off:#x}, expected {pos:#x} (waves must follow the table in order)",
                    span.index
                )));
            }
            let (w, len) = WaveData::parse(&bytes[off..])
                .map_err(|e| WaveError::Inconsistent(format!("wave {}: {e}", span.index)))?;
            pos += len;
            waves.push(w);
        }
        if pos != bytes.len() {
            return Err(WaveError::Inconsistent(format!(
                "waves end at {pos:#x}, file size is {:#x}",
                bytes.len()
            )));
        }
        Ok(Self {
            version: file.header.version,
            top_link,
            reserved,
            waves,
            trailing: file.trailing.to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&self.top_link.to_le_bytes());
        for r in self.reserved {
            p.extend_from_slice(&r.to_le_bytes());
        }
        p.extend_from_slice(&(self.waves.len() as u32).to_le_bytes());
        let mut off = TABLE_OFFSET + 4 * self.waves.len();
        for w in &self.waves {
            p.extend_from_slice(&(off as u32).to_le_bytes());
            off += w.byte_len();
        }
        for w in &self.waves {
            w.write_to(&mut p);
        }
        crate::write_framed(
            Signature(SIGNATURE),
            self.version,
            &[(Signature(DATA), &p)],
            &self.trailing,
        )
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;
    use crate::wave::{WaveFormat, WaveParam};

    fn wave(n: u32) -> WaveData {
        WaveData {
            param: WaveParam {
                format: WaveFormat::Adpcm,
                loop_flag: false,
                rate: 11025,
                timer: 1519,
                loop_start: 1,
                loop_len: n,
            },
            samples: {
                let mut v = vec![0x10, 0x00, 0x05, 0x00];
                v.extend((0..4 * n).map(|i| i as u8));
                v
            },
        }
    }

    #[test]
    fn roundtrip() {
        let s = Swar {
            version: 0x100,
            top_link: 0,
            reserved: [0; 7],
            waves: vec![wave(2), wave(5)],
            trailing: vec![0; 4],
        };
        let b = s.to_bytes();
        assert_eq!(u32_at(&b, TABLE_OFFSET), (TABLE_OFFSET + 8) as u32);
        assert_eq!(Swar::parse(&b).unwrap(), s);
        let mut bad = b.clone();
        bad[TABLE_OFFSET] += 4;
        assert!(Swar::parse(&bad).is_err());
        let mut bad = b.clone();
        bad[56] = 3;
        assert!(Swar::parse(&bad).is_err());
    }
}
