//! RIFF/WAVE export with an optional `smpl` loop, through
//! `formatkit_core::audio::wav_bytes_pcm_with_loops` (44-byte PCM header, `data`, then one
//! forward `smpl` loop with an inclusive end sample).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::WaveError;
use formatkit_core::audio::{wav_bytes_pcm_with_loops, WavLoop};

/// A forward loop over decoded samples: `start` inclusive, `end` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loop {
    pub start: u32,
    pub end: u32,
}

fn fk(e: formatkit_core::Error) -> WaveError {
    WaveError::Inconsistent(format!("WAV: {e}"))
}

/// Write interleaved samples as 16-bit signed or 8-bit unsigned PCM (8-bit keeps the
/// high byte of each sample). An empty loop (`end <= start`) is left out.
pub fn write(
    rate: u32,
    channels: u16,
    bits: u16,
    interleaved: &[i16],
    lp: Option<Loop>,
) -> Result<Vec<u8>, WaveError> {
    let data: Vec<u8> = match bits {
        8 => interleaved
            .iter()
            .map(|&s| ((s >> 8) as u8) ^ 0x80)
            .collect(),
        _ => interleaved.iter().flat_map(|s| s.to_le_bytes()).collect(),
    };
    let loops: Vec<WavLoop> = lp
        .filter(|l| l.end > l.start)
        .map(|l| WavLoop::forward(l.start, l.end))
        .into_iter()
        .collect();
    wav_bytes_pcm_with_loops(rate, channels, bits, &data, &loops).map_err(fk)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn smpl_chunk() {
        let w = write(32000, 1, 16, &[1, 2, 3, 4], Some(Loop { start: 1, end: 4 })).unwrap();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize,
            w.len() - 8
        );
        assert_eq!(&w[52..56], b"smpl");
        let lp = &w[52 + 8 + 36..];
        assert_eq!(u32::from_le_bytes(lp[8..12].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(lp[12..16].try_into().unwrap()), 3);
        assert_eq!(w.len(), 44 + 8 + 68);
    }

    #[test]
    fn eight_bit() {
        let w = write(8000, 1, 8, &[-32768, 0, 0x7f00], None).unwrap();
        assert_eq!(&w[44..47], &[0x00, 0x80, 0xff]);
        assert_eq!(w.len(), 48);
    }
}
