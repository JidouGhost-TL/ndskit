//! NITRO-System G3D animation resources.
//!
//! | File | Signature | Block | Contents |
//! |---|---|---|---|
//! | `.nsbca` | `BCA0` | `JNT0` | joint (skeletal) SRT animation — [`bca`] |
//! | `.nsbtp` | `BTP0` | `PAT0` | texture pattern animation — [`btp`] |
//! | `.nsbta` | `BTA0` | `SRT0` | texture SRT animation — [`bta`] |
//! | `.nsbma` | `BMA0` | `MAT0` | material color animation — [`bma`] |
//! | `.nsbva` | `BVA0` | `VIS0` | visibility animation — [`bva`] |
//!
//! Every file is a G3D file header with one block offset ([`file`]), then an animation
//! set: a name dictionary ([`dict`], a typed view of `nds_g3d::dict`) whose entries locate
//! the animations. Each format
//! parses into a typed model with strict validation and writes back byte-identically
//! ([`layout`] explains how offsets and padding are preserved). Animations sample every
//! frame with the documented frame-format rule ([`frame`]) for the JSON export, and joint
//! animations export as glTF 2.0 animation channels ([`gltf`]).
//!
//! Sources: NITRO-System `G3D_BinaryFormat.pdf` (§3.1, §3.3–3.7), `g3dcvtr_UsersManual.pdf`,
//! `NNS_IntermediateFileFormat` §5 (frame-format and FV-key playback), and the headers
//! `nnsys/g3d/binres/res_struct.h`, `res_struct_accessor_anm.h`, `nnsys/g3d/anm.h`,
//! `nnsys/g3d/anm/*.h`; NitroSDK `MTX_MultVec33` for the row-vector matrix convention.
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

pub mod anmset;
pub mod bca;
pub mod bma;
pub mod bta;
pub mod btp;
pub mod bva;
pub mod catalog;
pub mod dict;
pub mod file;
pub mod frame;
pub mod gltf;
pub mod layout;

use formatkit_core::{Error, Result};
use serde_json::{json, Value};

pub use anmset::{Anim, AnimFile, AnmHeader};
pub use bca::{JntAnm, Nsbca};
pub use bma::{MatCAnm, Nsbma};
pub use bta::{Nsbta, TexSrtAnm};
pub use btp::{Nsbtp, TexPatAnm};
pub use bva::{Nsbva, VisAnm};
pub use dict::{ResDict, ResName};
pub use layout::Residue;

/// The five animation kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Joint,
    TexPattern,
    TexSrt,
    MatColor,
    Visibility,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Self::Joint,
        Self::TexPattern,
        Self::TexSrt,
        Self::MatColor,
        Self::Visibility,
    ];

    /// The file signature as stored.
    pub fn signature(self) -> [u8; 4] {
        match self {
            Self::Joint => *b"BCA0",
            Self::TexPattern => *b"BTP0",
            Self::TexSrt => *b"BTA0",
            Self::MatColor => *b"BMA0",
            Self::Visibility => *b"BVA0",
        }
    }

    /// The conventional extension.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Joint => "nsbca",
            Self::TexPattern => "nsbtp",
            Self::TexSrt => "nsbta",
            Self::MatColor => "nsbma",
            Self::Visibility => "nsbva",
        }
    }

    /// The kind a file's first four bytes name.
    pub fn sniff(data: &[u8]) -> Option<Self> {
        let head = data.get(..4)?;
        Self::ALL.into_iter().find(|k| k.signature() == head)
    }
}

/// Any parsed animation file.
#[derive(Debug, Clone, PartialEq)]
pub enum AnyAnim {
    Joint(Nsbca),
    TexPattern(Nsbtp),
    TexSrt(Nsbta),
    MatColor(Nsbma),
    Visibility(Nsbva),
}

impl AnyAnim {
    /// Parse whichever kind the signature names.
    pub fn parse(data: &[u8]) -> Result<Self> {
        Ok(match Kind::sniff(data) {
            Some(Kind::Joint) => Self::Joint(Nsbca::parse(data)?),
            Some(Kind::TexPattern) => Self::TexPattern(Nsbtp::parse(data)?),
            Some(Kind::TexSrt) => Self::TexSrt(Nsbta::parse(data)?),
            Some(Kind::MatColor) => Self::MatColor(Nsbma::parse(data)?),
            Some(Kind::Visibility) => Self::Visibility(Nsbva::parse(data)?),
            None => {
                return Err(Error::Unsupported(
                    "not a G3D animation signature".to_string(),
                ))
            }
        })
    }

    pub fn kind(&self) -> Kind {
        match self {
            Self::Joint(_) => Kind::Joint,
            Self::TexPattern(_) => Kind::TexPattern,
            Self::TexSrt(_) => Kind::TexSrt,
            Self::MatColor(_) => Kind::MatColor,
            Self::Visibility(_) => Kind::Visibility,
        }
    }

    /// Write back.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        match self {
            Self::Joint(f) => f.to_bytes(),
            Self::TexPattern(f) => f.to_bytes(),
            Self::TexSrt(f) => f.to_bytes(),
            Self::MatColor(f) => f.to_bytes(),
            Self::Visibility(f) => f.to_bytes(),
        }
    }

    /// Residue left uncovered by the typed model.
    pub fn residue(&self) -> &Residue {
        match self {
            Self::Joint(f) => &f.residue,
            Self::TexPattern(f) => &f.residue,
            Self::TexSrt(f) => &f.residue,
            Self::MatColor(f) => &f.residue,
            Self::Visibility(f) => &f.residue,
        }
    }

    /// Number of animations in the file.
    pub fn len(&self) -> usize {
        match self {
            Self::Joint(f) => f.anims.len(),
            Self::TexPattern(f) => f.anims.len(),
            Self::TexSrt(f) => f.anims.len(),
            Self::MatColor(f) => f.anims.len(),
            Self::Visibility(f) => f.anims.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Neutral JSON export: file info plus every animation with per-frame samples.
    pub fn to_json(&self) -> Value {
        fn wrap<A>(f: &AnimFile<A>, kind: Kind, each: impl Fn(&A) -> Value) -> Value {
            let anims: Vec<Value> = f
                .dict
                .entries
                .iter()
                .zip(&f.anims)
                .map(|((name, _), a)| {
                    let mut v = each(a);
                    if let Value::Object(m) = &mut v {
                        m.insert("name".into(), json!(name.as_str_lossy()));
                    }
                    v
                })
                .collect();
            let ver = f.frame.header.version;
            json!({
                "format": String::from_utf8_lossy(&kind.signature()),
                "version": format!("{}.{}", ver >> 8, ver & 0xFF),
                "animations": anims,
            })
        }
        match self {
            Self::Joint(f) => wrap(f, Kind::Joint, JntAnm::to_json),
            Self::TexPattern(f) => wrap(f, Kind::TexPattern, TexPatAnm::to_json),
            Self::TexSrt(f) => wrap(f, Kind::TexSrt, TexSrtAnm::to_json),
            Self::MatColor(f) => wrap(f, Kind::MatColor, MatCAnm::to_json),
            Self::Visibility(f) => wrap(f, Kind::Visibility, VisAnm::to_json),
        }
    }
}
