//! NITRO-Composer wave data: single waves (SWAV), wave archives (SWAR) and streams (STRM).
//!
//! Every file uses the common NITRO-System framing (`SNDBinaryFileHeader` +
//! `SNDBinaryBlockHeader`, NitroSDK `include/nitro/snd/common/data.h`), parsed by
//! [`nds_nitro`].
//!
//! Sources (official only):
//! - NitroSDK `include/nitro/snd/common/exchannel.h` — `SNDWaveParam` (format, loopflag, rate,
//!   timer, loopstart and looplen in 32-bit words); `bank.h` — `SNDWaveData`, `SNDWaveArc`
//!   (`topLink`, `reserved[7]`, `waveCount`, `waveOffset[]`); `channel.h` — `SNDWaveFormat`
//!   and `SND_TIMER_CLOCK = HW_CPU_CLOCK_ARM7 / 2`.
//! - NitroSDK man `SNDWaveData` — field units, `samples` is `loopstart + looplen` words, and
//!   the one-word IMA-ADPCM header (`s16 prevsample, u8 previndex, u8 padding`).
//! - NitroSDK man `SND_SetupChannelPcm` — `timer = SND_TIMER_CLOCK / rate`; repeat loops
//!   restart at `loopStart` after `dataLen`.
//! - NITRO Programming Manual 1.44 §13.1.1 — PCM8/PCM16/IMA-ADPCM data layouts (samples
//!   packed low to high within each word; the ADPCM header word; a repeat pointer
//!   points at ADPCM data, not at the header).
//! - NITRO-System `include/nnsys/snd/stream.h` — `NNS_SND_STRM_TIMER_CLOCK = SND_TIMER_CLOCK
//!   / 32` and `NNS_SND_STRM_CHANNEL_MAX`.
//! - NITRO-Composer SoundToolManual §7–9 — `waveconv`, `wavearc`, `strmconv`: SWAV is
//!   mono, STRM has any channel count, one loop each.
//!
//! The STRM `HEAD` block layout is not given in the official documents; its fields
//! (see [`strm::StrmHead`]) were established from the corpus and are cross-checked by
//! internal identities (sample count, block sizes, timer/rate) on every parse.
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
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

mod float;

use core::fmt;

pub mod adpcm;
pub mod catalog;
pub mod preview;
pub mod strm;
pub mod swar;
pub mod swav;
pub mod voice;
mod voice_tables;
pub mod wav;
pub mod wave;

pub use strm::{Strm, StrmFraming, StrmHead};
pub use swar::Swar;
pub use swav::Swav;
pub use voice::VoiceStream;
pub use wave::{WaveData, WaveFormat, WaveParam};

/// `HW_CPU_CLOCK_ARM7` (NitroSDK `channel.h`).
pub const HW_CPU_CLOCK_ARM7: u32 = 33_513_982;
/// `SND_TIMER_CLOCK`: channel timer ticks per second.
pub const SND_TIMER_CLOCK: u32 = HW_CPU_CLOCK_ARM7 / 2;
/// `NNS_SND_STRM_TIMER_CLOCK`: stream timer ticks per second.
pub const NNS_SND_STRM_TIMER_CLOCK: u32 = SND_TIMER_CLOCK / 32;
/// `NNS_SND_STRM_CHANNEL_MAX`.
pub const NNS_SND_STRM_CHANNEL_MAX: u8 = 16;

/// Sample rate a channel timer actually plays at, rounded to the nearest hertz.
pub fn rate_from_timer(clock: u32, timer: u16) -> Option<u32> {
    (timer != 0).then(|| (clock + u32::from(timer) / 2) / u32::from(timer))
}

/// A file that does not follow the format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaveError {
    /// Framing error from `nds-nitro`.
    Nitro(nds_nitro::NitroError),
    /// Fewer bytes than a structure needs.
    Truncated {
        what: &'static str,
        need: usize,
        have: usize,
    },
    /// A field holds a value the format does not allow.
    InvalidField { what: &'static str, value: u64 },
    /// The block list is not the one the format defines.
    Blocks(String),
    /// Sizes or offsets disagree with each other.
    Inconsistent(String),
}

impl fmt::Display for WaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nitro(e) => write!(f, "{e}"),
            Self::Truncated { what, need, have } => {
                write!(f, "{what}: need {need} bytes, have {have}")
            }
            Self::InvalidField { what, value } => write!(f, "{what}: invalid value {value}"),
            Self::Blocks(s) | Self::Inconsistent(s) => f.write_str(s),
        }
    }
}

impl core::error::Error for WaveError {}

impl From<nds_nitro::NitroError> for WaveError {
    fn from(e: nds_nitro::NitroError) -> Self {
        Self::Nitro(e)
    }
}

pub(crate) fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

pub(crate) fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

pub(crate) fn need(what: &'static str, b: &[u8], n: usize) -> Result<(), WaveError> {
    if b.len() < n {
        Err(WaveError::Truncated {
            what,
            need: n,
            have: b.len(),
        })
    } else {
        Ok(())
    }
}

/// Write a framed file whose header is exactly 16 bytes, then `trailing`.
pub(crate) fn write_framed(
    signature: nds_nitro::Signature,
    version: u16,
    blocks: &[(nds_nitro::Signature, &[u8])],
    trailing: &[u8],
) -> Vec<u8> {
    let mut out = nds_nitro::write_file(signature, version, blocks);
    out.extend_from_slice(trailing);
    out
}
