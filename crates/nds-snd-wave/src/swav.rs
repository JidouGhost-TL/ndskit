//! SWAV: one wave file as `waveconv` writes it (SoundToolManual §7).
//!
//! A NITRO-System file (`SWAV`) with one `DATA` block whose payload is an `SNDWaveData`
//! (parameters + sample words).
#[allow(unused_imports)]
use crate::prelude::*;

use nds_nitro::{NitroFile, Signature};

use crate::wave::WaveData;
use crate::WaveError;

pub const SIGNATURE: [u8; 4] = *b"SWAV";
pub const DATA: [u8; 4] = *b"DATA";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swav {
    pub version: u16,
    pub wave: WaveData,
    /// Bytes in the `DATA` block after the wave (normally none).
    pub block_padding: Vec<u8>,
    /// Bytes after `fileSize` in the buffer (container alignment).
    pub trailing: Vec<u8>,
}

/// Require the plain two-part framing used by every NITRO-Composer wave file: a 16-byte
/// header, the listed blocks in order, nothing between or after them.
pub(crate) fn expect_blocks(file: &NitroFile<'_>, kinds: &[[u8; 4]]) -> Result<(), WaveError> {
    if !file.header_extension().is_empty() {
        return Err(WaveError::Blocks(format!(
            "header size {} is not 16",
            file.header.header_size
        )));
    }
    let got: Vec<[u8; 4]> = file.blocks.iter().map(|b| b.kind.as_stored()).collect();
    if got != kinds {
        return Err(WaveError::Blocks(format!(
            "blocks {:?}, expected {:?}",
            got.iter()
                .map(|k| String::from_utf8_lossy(k).into_owned())
                .collect::<Vec<_>>(),
            kinds
                .iter()
                .map(|k| String::from_utf8_lossy(k).into_owned())
                .collect::<Vec<_>>()
        )));
    }
    if !file.slack().is_empty() {
        return Err(WaveError::Blocks(format!(
            "{} bytes after the last block",
            file.slack().len()
        )));
    }
    Ok(())
}

impl Swav {
    pub fn parse(data: &[u8]) -> Result<Self, WaveError> {
        let file = NitroFile::parse(data)?;
        if file.header.signature.as_stored() != SIGNATURE {
            return Err(WaveError::Blocks(format!(
                "signature {:?} is not SWAV",
                file.header.signature
            )));
        }
        expect_blocks(&file, &[DATA])?;
        let payload = file.blocks[0].payload;
        let (wave, used) = WaveData::parse(payload)?;
        Ok(Self {
            version: file.header.version,
            wave,
            block_padding: payload[used..].to_vec(),
            trailing: file.trailing.to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut payload = self.wave.to_bytes();
        payload.extend_from_slice(&self.block_padding);
        crate::write_framed(
            Signature(SIGNATURE),
            self.version,
            &[(Signature(DATA), &payload)],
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

    #[test]
    fn roundtrip() {
        let wave = WaveData {
            param: WaveParam {
                format: WaveFormat::Pcm16,
                loop_flag: false,
                rate: 32000,
                timer: 524,
                loop_start: 0,
                loop_len: 2,
            },
            samples: vec![1, 2, 3, 4, 5, 6, 7, 8],
        };
        let s = Swav {
            version: 0x100,
            wave,
            block_padding: vec![],
            trailing: vec![],
        };
        let b = s.to_bytes();
        assert_eq!(b.len(), 16 + 8 + 12 + 8);
        assert_eq!(Swav::parse(&b).unwrap(), s);
        let mut bad = b.clone();
        bad[0] = b'X';
        assert!(Swav::parse(&bad).is_err());
        assert!(Swav::parse(&b[..b.len() - 1]).is_err());
    }
}
