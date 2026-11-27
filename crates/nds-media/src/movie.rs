//! Mobiclip (`MODS`) and VX (`VXDS`) movie decoding, through the [`mobiclip`] crate.
//!
//! The video comes out as YUV4MPEG2 (`.y4m`): the codec's own YUV 4:2:0 planes, uncompressed,
//! without colour conversion. `MODS` frames are the decoder's output before the player's
//! display deblock (a post filter outside the prediction loop). Each audio track comes out as
//! signed 16-bit mono samples for a WAV file. [`mobiclip`] checks both against the retail
//! decoders in its own golden corpus. `MODS` movies tagged `N1` / `N2` (no retail decoder
//! output to check them against; `N1` does not decode as `N3`) are not decoded; see
//! [`unsupported`].
#[allow(unused_imports)]
use crate::prelude::*;

use crate::MediaError;
use mobiclip::ds::{MovieDecoder, MovieKind};

/// What a decoded movie holds besides its frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieAudioVideo {
    /// The YUV4MPEG2 stream header (each frame then follows as `FRAME\n` + I420 bytes).
    pub y4m_header: String,
    /// Frames decoded.
    pub frames: u32,
    /// Bytes of one I420 frame.
    pub frame_bytes: usize,
    /// Audio sample rate in Hz.
    pub audio_rate: u32,
    /// Audio codec name (`None` without audio).
    pub audio_codec: Option<&'static str>,
    /// Signed 16-bit samples of each audio track.
    pub tracks: Vec<Vec<i16>>,
}

/// Why a movie is not decoded, or `None` when [`decode_movie`] takes it. Only versions whose
/// decoder output is checked against a retail decoder are decoded: every `VXDS` movie and
/// `MODS` movies tagged `N3`.
pub fn unsupported(d: &[u8]) -> Option<&'static str> {
    match d.get(..6) {
        Some(b"MODSN3") => None,
        Some(m) if m.starts_with(b"VXDS") => None,
        Some(b"MODSN1") => {
            Some("MODS N1 video is not decoded (only N3 is checked against a retail decoder)")
        }
        Some(b"MODSN2") => {
            Some("MODS N2 video is not decoded (only N3 is checked against a retail decoder)")
        }
        _ => Some("not a MODS N3 or VXDS movie"),
    }
}

/// The tag that starts each frame of a YUV4MPEG2 stream.
pub const Y4M_FRAME_TAG: &[u8] = b"FRAME\n";

fn err(e: mobiclip::Error) -> MediaError {
    MediaError::Invalid(format!("Mobiclip decode: {e}"))
}

/// Whether `d` starts like a movie [`decode_movie`] reads (`MODS` or `VXDS`).
pub fn is_movie(d: &[u8]) -> bool {
    d.starts_with(b"MODS") || d.starts_with(b"VXDS")
}

/// The YUV4MPEG2 stream header of a `MODS` or `VXDS` movie (from its header alone).
pub fn y4m_header(data: &[u8]) -> Result<String, MediaError> {
    Ok(MovieDecoder::new(data).map_err(err)?.y4m_header())
}

/// Decode a whole `MODS` or `VXDS` movie. `frame` receives every decoded frame's I420 bytes
/// in order (write [`Y4M_FRAME_TAG`] before each one for a `.y4m` stream); the audio tracks
/// are returned.
pub fn decode_movie(
    data: &[u8],
    frame: &mut dyn FnMut(&[u8]) -> Result<(), MediaError>,
) -> Result<MovieAudioVideo, MediaError> {
    if let Some(why) = unsupported(data) {
        return Err(MediaError::Invalid(why.into()));
    }
    let mut m = MovieDecoder::new(data).map_err(err)?;
    let info = *m.info();
    let mut tracks = vec![Vec::new(); info.audio_tracks as usize];
    let mut buf = vec![0u8; m.i420_frame_size()];
    let mut frames = 0u32;
    while let Some(i) = m
        .decode_next(&mut tracks)
        .map_err(|e| MediaError::Invalid(format!("Mobiclip decode, frame {frames}: {e}")))?
    {
        m.write_i420(&mut buf).map_err(err)?;
        frame(&buf).map_err(|e| MediaError::Invalid(format!("frame {i}: {e}")))?;
        frames += 1;
    }
    let audio_codec = info.audio_codec.map(|c| match (info.kind, c.id()) {
        (MovieKind::Vxds, _) => "VX (codebook)",
        (_, 1) => "Standard (codebook)",
        (_, 2) => "FastAudio",
        (_, 3) => "IMA-ADPCM",
        _ => "PCM16",
    });
    Ok(MovieAudioVideo {
        y4m_header: m.y4m_header(),
        frames,
        frame_bytes: buf.len(),
        audio_rate: info.audio_rate,
        audio_codec,
        tracks,
    })
}

/// One decoded track as a 16-bit mono WAV file.
pub fn track_wav(rate: u32, samples: &[i16]) -> Result<Vec<u8>, MediaError> {
    nds_snd_wave::wav::write(rate, 1, 16, samples, None)
        .map_err(|e| MediaError::Invalid(format!("WAV: {e:?}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_other_data() {
        let mut sink = |_: &[u8]| Ok(());
        assert!(!is_movie(b"RIFF"));
        assert!(decode_movie(b"RIFF\0\0\0\0", &mut sink).is_err());
        assert!(decode_movie(b"MODS", &mut sink).is_err());
        assert!(unsupported(b"MODSN1\n\0").is_some());
        assert!(unsupported(b"MODSN2\n\0").is_some());
        assert!(unsupported(b"MODSN3\n\0").is_none());
        assert!(unsupported(b"VXDS\0\0").is_none());
        assert!(decode_movie(b"VXDS\0\0", &mut sink).is_err());
    }
}
