//! RIFF/WAVE export with an optional `smpl` loop.
//!
//! The 44-byte PCM header comes from `formatkit_core::audio::wav_header_pcm`; this module
//! appends the standard `smpl` chunk (one forward loop, inclusive end sample) after the
//! `data` chunk and fixes the RIFF size.

use crate::WaveError;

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
/// high byte of each sample).
pub fn write(
    rate: u32,
    channels: u16,
    bits: u16,
    interleaved: &[i16],
    lp: Option<Loop>,
) -> Result<Vec<u8>, WaveError> {
    let bytes_per = usize::from(bits / 8);
    let data_len = interleaved.len() * bytes_per;
    let header =
        formatkit_core::audio::wav_header_pcm(rate, channels, bits, data_len as u64).map_err(fk)?;
    let mut out = Vec::with_capacity(44 + data_len + 68);
    out.extend_from_slice(&header);
    match bits {
        8 => out.extend(interleaved.iter().map(|&s| ((s >> 8) as u8) ^ 0x80)),
        _ => out.extend(interleaved.iter().flat_map(|s| s.to_le_bytes())),
    }
    if data_len % 2 == 1 {
        out.push(0); // RIFF chunks are word-aligned
    }
    if let Some(lp) = lp {
        if lp.end > lp.start {
            out.extend_from_slice(b"smpl");
            out.extend_from_slice(&60u32.to_le_bytes());
            let period_ns = if rate == 0 { 0 } else { 1_000_000_000 / rate };
            for v in [0u32, 0, period_ns, 60, 0, 0, 0, 1, 0] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for v in [0u32, 0, lp.start, lp.end - 1, 0, 0] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    let riff = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&riff.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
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
