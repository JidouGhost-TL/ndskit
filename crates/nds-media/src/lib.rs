//! Middleware audio/video containers found on Nintendo DS cartridges.
//!
//! | Module | Signature | Source of the layout |
//! |---|---|---|
//! | [`mods`] | `MODS` (`.mods`) Mobiclip | Mobiclip SDK headers, man pages and QuickStart (semantics); corpus + SDK demo movies (byte layout) |
//! | [`vx`] | `VXDS` (`.vx`) Actimagine VX | libVX headers, man pages and QuickStart (semantics); corpus + SDK demo movies with their source AVIs (byte layout) |
//! | [`sadl`] | `#define` (`.sadl`, `.sbdl`) | NITRO-Composer SoundArchiveManual (purpose, `#define` labels); corpus (line format) |
//! | [`adx`] | `0x8000` + `(c)CRI` (`.adx`, `.ahx`) | corpus only |
//! | [`bink`] | `BIKi` (`.bik`) | corpus only |
//! | [`ogg`] | `OggS` (Vorbis, Speex) | RFC 3533, Vorbis I spec, Speex manual |
//! | [`riff`] | `RIFF` (WAVE and engine forms) | RIFF/WAVE specification, IMA ADPCM recommended practice |
//! | [`fmv`] | `FMV!` (`.fmv`) engine movie container | the engine's movie opener and chunk reader in our decompiles; corpus |
//!
//! Every parser is strict (identities between header fields and the stored data are
//! checked) and every model writes back byte-identically. Decoded: linear PCM, IMA-ADPCM and
//! MS-ADPCM WAVE, Ogg Vorbis (via `lewton`), and Mobiclip (`MODS`) and VX (`VXDS`) video and
//! audio ([`movie`], via the `mobiclip` crate). ADX/AHX, Bink and Speex audio/video stay opaque.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    #[cfg(not(feature = "std"))]
    pub(crate) use crate::float::FloatExt;
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    #[cfg(not(feature = "std"))]
    pub(crate) use alloc::collections::{BTreeMap as HashMap, BTreeSet as HashSet};
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
    #[cfg(feature = "std")]
    pub(crate) use std::collections::{HashMap, HashSet};
}
#[allow(unused_imports)]
use prelude::*;

mod float;

use core::fmt;

pub mod adx;
pub mod bink;
mod bytes;
pub mod catalog;
pub mod fmv;
pub mod mods;
pub mod movie;
pub mod ogg;
pub mod riff;
pub mod sadl;
pub mod vx;

pub use adx::Adx;
pub use bink::Bink;
pub use fmv::Fmv;
pub use mods::Mods;
pub use ogg::Ogg;
pub use riff::Riff;
pub use sadl::LabelFile;
pub use vx::Vx;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaError {
    BadMagic,
    Truncated {
        what: &'static str,
        need: usize,
        have: usize,
    },
    Invalid(String),
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MediaError::BadMagic => write!(f, "not this format"),
            MediaError::Truncated { what, need, have } => {
                write!(f, "{what}: need {need} bytes, have {have}")
            }
            MediaError::Invalid(s) => f.write_str(s),
        }
    }
}

impl core::error::Error for MediaError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Mods,
    Vx,
    Labels,
    Adx,
    Bink,
    Ogg,
    Riff,
    Fmv,
}

impl Kind {
    pub const ALL: [Kind; 8] = [
        Kind::Mods,
        Kind::Vx,
        Kind::Labels,
        Kind::Adx,
        Kind::Bink,
        Kind::Ogg,
        Kind::Riff,
        Kind::Fmv,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Mods => "MODS",
            Kind::Vx => "VXDS",
            Kind::Labels => "SADL",
            Kind::Adx => "ADX",
            Kind::Bink => "Bink",
            Kind::Ogg => "Ogg",
            Kind::Riff => "RIFF",
            Kind::Fmv => "FMV!",
        }
    }
}

/// Which container `d` claims to be (by its signature only).
pub fn probe(d: &[u8]) -> Option<Kind> {
    if Mods::probe(d) {
        Some(Kind::Mods)
    } else if Vx::probe(d) {
        Some(Kind::Vx)
    } else if LabelFile::probe(d) {
        Some(Kind::Labels)
    } else if Adx::probe(d) {
        Some(Kind::Adx)
    } else if Bink::probe(d) {
        Some(Kind::Bink)
    } else if Ogg::probe(d) {
        Some(Kind::Ogg)
    } else if Riff::probe(d) {
        Some(Kind::Riff)
    } else if Fmv::probe(d) {
        Some(Kind::Fmv)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Media {
    Mods(Mods),
    Vx(Vx),
    Labels(LabelFile),
    Adx(Adx),
    Bink(Bink),
    Ogg(Ogg),
    Riff(Riff),
    Fmv(Fmv),
}

impl Media {
    /// Probe and parse. `Ok(None)` when no signature matches.
    pub fn parse(d: &[u8]) -> Result<Option<Media>, MediaError> {
        let Some(k) = probe(d) else { return Ok(None) };
        Ok(Some(match k {
            Kind::Mods => Media::Mods(Mods::parse(d)?),
            Kind::Vx => Media::Vx(Vx::parse(d)?),
            Kind::Labels => Media::Labels(LabelFile::parse(d)?),
            Kind::Adx => Media::Adx(Adx::parse(d)?),
            Kind::Bink => Media::Bink(Bink::parse(d)?),
            Kind::Ogg => Media::Ogg(Ogg::parse(d)?),
            Kind::Riff => Media::Riff(Riff::parse(d)?),
            Kind::Fmv => Media::Fmv(Fmv::parse(d)?),
        }))
    }

    pub fn kind(&self) -> Kind {
        match self {
            Media::Mods(_) => Kind::Mods,
            Media::Vx(_) => Kind::Vx,
            Media::Labels(_) => Kind::Labels,
            Media::Adx(_) => Kind::Adx,
            Media::Bink(_) => Kind::Bink,
            Media::Ogg(_) => Kind::Ogg,
            Media::Riff(_) => Kind::Riff,
            Media::Fmv(_) => Kind::Fmv,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Media::Mods(m) => m.to_bytes(),
            Media::Vx(m) => m.to_bytes(),
            Media::Labels(m) => m.to_bytes(),
            Media::Adx(m) => m.to_bytes(),
            Media::Bink(m) => m.to_bytes(),
            Media::Ogg(m) => m.to_bytes(),
            Media::Riff(m) => m.to_bytes(),
            Media::Fmv(m) => m.to_bytes(),
        }
    }

    /// Container metadata as JSON.
    pub fn info(&self) -> serde_json::Value {
        match self {
            Media::Mods(m) => m.info(),
            Media::Vx(m) => m.info(),
            Media::Labels(m) => m.info(),
            Media::Adx(m) => m.info(),
            Media::Bink(m) => m.info(),
            Media::Ogg(m) => m.info(),
            Media::Riff(m) => m.info(),
            Media::Fmv(m) => m.info(),
        }
    }

    /// Decoded audio as a WAV file, for the formats whose codec is a published standard
    /// (WAVE PCM / IMA-ADPCM / MS-ADPCM, Ogg Vorbis). `None` for everything else.
    pub fn to_wav(&self) -> Option<Result<Vec<u8>, MediaError>> {
        let (r, ch, s, lp) = match self {
            Media::Riff(r) if r.is_wave() => match r.decode() {
                Ok((rate, ch, s)) => {
                    let lp = r.loops().first().map(|&(a, b)| nds_snd_wave::wav::Loop {
                        start: a,
                        end: b + 1,
                    });
                    (rate, ch, s, lp)
                }
                Err(e) => return Some(Err(e)),
            },
            // Vorbis decoding needs `std` (lewton); without it Ogg is not decoded here.
            #[cfg(feature = "std")]
            Media::Ogg(o) => {
                let st = o.streams();
                if st.len() != 1 || !matches!(st[0].codec, ogg::Codec::Vorbis { .. }) {
                    return None;
                }
                let lp = st[0]
                    .comment("LOOPSTART")
                    .and_then(|a| a.parse::<u32>().ok())
                    .and_then(|a| {
                        let len = st[0]
                            .comment("LOOPLENGTH")
                            .and_then(|l| l.parse::<u32>().ok());
                        let end = st[0].comment("LOOPEND").and_then(|l| l.parse::<u32>().ok());
                        end.or(len.map(|l| a + l))
                            .map(|e| nds_snd_wave::wav::Loop { start: a, end: e })
                    });
                match o.decode_vorbis() {
                    Ok((rate, ch, s)) => (rate, ch, s, lp),
                    Err(e) => return Some(Err(e)),
                }
            }
            _ => return None,
        };
        Some(
            nds_snd_wave::wav::write(r, ch, 16, &s, lp)
                .map_err(|e| MediaError::Invalid(format!("WAV: {e:?}"))),
        )
    }
}
