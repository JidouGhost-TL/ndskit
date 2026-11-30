//! Sound bind lists (`.nbsa`): the wave, bank and sequence ids one engine loads.
//!
//! The layout comes from the engine's three bind passes in our decompiles: each loads
//! the file, scans its u32 words for one tag (`WAVE`, `BANK`, `SEQ\0`), reads the u32
//! byte size after it and binds the `size / 4` u32 ids that follow. Every corpus file
//! holds exactly the three chunks, in that order, with sizes that are multiples of 4
//! and nothing after the last one; the parser requires that shape.
//!
//! ```text
//! "WAVE" u32 size  u32 ids[size / 4]
//! "BANK" u32 size  u32 ids[size / 4]
//! "SEQ\0" u32 size u32 ids[size / 4]
//! ```
//!
//! Files that start with `WAVE_` are the matching text alias lists and are not this
//! format.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, u32le, ArchiveError, Result};
use formatkit_layout::{
    pack_chunk_stream, parse_chunk_stream, ChunkInput, ChunkSizeMode, ChunkStreamSpec,
    IntFieldSpec, PackPolicy,
};

/// The chunk tags, in file order.
pub const TAGS: [&[u8; 4]; 3] = [b"WAVE", b"BANK", b"SEQ\0"];

const SPEC: ChunkStreamSpec =
    ChunkStreamSpec::new(0, 8, IntFieldSpec::u32_le(4), ChunkSizeMode::PayloadOnly, 3)
        .with_tag(0, 4);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundList {
    pub waves: Vec<u32>,
    pub banks: Vec<u32>,
    pub seqs: Vec<u32>,
}

impl SoundList {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 24 && d.starts_with(TAGS[0]) && d[4..8].iter().any(|b| !b.is_ascii_graphic())
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return err("not a sound bind list");
        }
        let chunks = parse_chunk_stream(d, &SPEC)
            .map_err(|e| ArchiveError(format!("sound bind list: {e}")))?;
        if chunks.len() != 3 {
            return err(format!(
                "sound bind list: {} chunks, expected 3",
                chunks.len()
            ));
        }
        let mut lists: [Vec<u32>; 3] = Default::default();
        for (i, c) in chunks.iter().enumerate() {
            if c.tag != TAGS[i] {
                return err(format!("sound bind list: chunk {i} is not {:?}", TAGS[i]));
            }
            let p = c
                .payload(d)
                .ok_or_else(|| ArchiveError("sound bind list: chunk out of range".into()))?;
            if p.len() % 4 != 0 {
                return err("sound bind list: chunk size is not a multiple of 4");
            }
            lists[i] = (0..p.len() / 4)
                .map(|k| u32le(p, 4 * k))
                .collect::<Result<_>>()?;
        }
        let [waves, banks, seqs] = lists;
        Ok(SoundList { waves, banks, seqs })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let pay: Vec<Vec<u8>> = [&self.waves, &self.banks, &self.seqs]
            .iter()
            .map(|ids| ids.iter().flat_map(|x| x.to_le_bytes()).collect())
            .collect();
        let inputs: Vec<ChunkInput> = TAGS
            .iter()
            .zip(&pay)
            .map(|(t, p)| ChunkInput {
                tag: &t[..],
                payload: p,
                header_template: None,
                trailer: None,
            })
            .collect();
        pack_chunk_stream(&SPEC, &PackPolicy::TIGHT, &[], &inputs)
            .map_err(|e| ArchiveError(format!("sound bind list: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::prelude::*;

    #[test]
    fn round_trips_and_rejects_malformed() {
        let s = SoundList {
            waves: vec![1, 2, 3],
            banks: vec![],
            seqs: vec![0x30, 0x31],
        };
        let d = s.to_bytes().unwrap();
        assert_eq!(d.len(), 24 + 20);
        assert_eq!(SoundList::parse(&d).unwrap(), s);
        assert!(SoundList::parse(&d[..d.len() - 1]).is_err());
        let mut extra = d.clone();
        extra.extend_from_slice(&[0; 4]);
        assert!(SoundList::parse(&extra).is_err());
        let mut order = d.clone();
        order[20..24].copy_from_slice(b"WAVE");
        assert!(SoundList::parse(&order).is_err());
        assert!(SoundList::parse(b"WAVE_SE_SYS00 = 1\r\nWAVE_SE_SYS00_DLP = 2\r\n").is_err());
        assert!(SoundList::parse(&[0x57; 40]).is_err());
    }
}
