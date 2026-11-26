//! NITRO-Composer sound data: the SDAT sound archive and the sequence and bank formats
//! inside it.
//!
//! * [`sdat`]: SDAT (`SYMB`/`INFO`/`FAT `/`FILE`) parse, listing, extraction by name,
//!   and a byte-identical writer / repacker;
//! * [`seq`]: the sequence command set as a typed event stream;
//! * [`sseq`] / [`ssar`]: sequence files and sequence archives;
//! * [`sbnk`]: instrument banks;
//! * [`midi`]: Standard MIDI File export of sequences (documented, lossy mapping).
//!
//! Sources: NITRO-System `nnsys/snd/{sndarc,seqdata}.h`, NitroSDK
//! `nitro/snd/common/{bank,data,mml,seq}.h`, and the NITRO-Composer Sound Archive,
//! Sequence Data and Bank Data manuals. Wave data (SWAR/SWAV/STRM) is deliberately out
//! of scope: SDAT extraction hands those files out as opaque bytes.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
    #[cfg(feature = "std")]
    pub(crate) use std::collections::{HashMap, HashSet};
    #[cfg(not(feature = "std"))]
    pub(crate) use alloc::collections::{BTreeMap as HashMap, BTreeSet as HashSet};
}
#[allow(unused_imports)]
use prelude::*;

pub mod catalog;
pub mod error;
pub mod midi;
pub mod sbnk;
pub mod sdat;
pub mod seq;
pub mod ssar;
pub mod sseq;

pub use error::{Result, SndError};
pub use sbnk::Sbnk;
pub use sdat::{Sdat, Section};
pub use seq::{Command, SeqData, SeqItem, Value};
pub use ssar::Ssar;
pub use sseq::Sseq;
