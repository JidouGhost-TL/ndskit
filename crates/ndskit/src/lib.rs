//! Nintendo DS format toolkit facade: one dependency that re-exports every format crate,
//! plus the whole-image operations the `ndskit` command line drives (asset export,
//! rebuild, static layer, code modules, text and save editing, detection and the
//! capability manifest).
//!
//! The operations need `std` (the default feature). With `default-features = false` the
//! crate is `no_std` and is the re-exports alone: every format crate under one name, each
//! built without its own `std` feature.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

// The operation modules name the format crates through the facade paths.
extern crate self as ndskit;

pub use nds_banner as banner;
pub use nds_compress as compress;
pub use nds_engine_archive as engine_archive;
pub use nds_engine_codec as engine_codec;
pub use nds_engine_gfx as engine_gfx;
pub use nds_enginetext as enginetext;
pub use nds_font as font;
pub use nds_fs as fs;
pub use nds_g2d as g2d;
pub use nds_g2d_cell as g2d_cell;
pub use nds_g2d_legacy as g2d_legacy;
pub use nds_g3d as g3d;
pub use nds_g3d_anim as g3d_anim;
pub use nds_lzma as lzma;
pub use nds_media as media;
pub use nds_narc as narc;
pub use nds_nitro as nitro;
pub use nds_nspace as nspace;
pub use nds_onyx as onyx;
pub use nds_rom as rom;
pub use nds_sad as sad;
pub use nds_save as save;
pub use nds_snd as snd;
pub use nds_snd_wave as snd_wave;
pub use nds_texobj as texobj;
pub use nds_text as text;
#[cfg(feature = "std")]
pub use nitro_sequencer;

#[cfg(feature = "std")]
pub mod assets;
#[cfg(feature = "std")]
pub mod catalog;
#[cfg(feature = "std")]
pub mod code;
#[cfg(feature = "std")]
pub mod detect;
#[cfg(feature = "std")]
pub mod dump;
#[cfg(feature = "std")]
pub mod patch_tool;
#[cfg(feature = "std")]
pub mod rebuild;
#[cfg(feature = "std")]
pub mod rom_tool;
#[cfg(feature = "std")]
pub mod save_tool;
#[cfg(feature = "std")]
pub mod snd_render;
#[cfg(feature = "std")]
pub mod text_edit;

/// What an operation produced: human text, the same facts as JSON, and — for
/// operations that finish their output and then judge it (verification, rebuild
/// comparison, edit proofs) — a failure to report after the output.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub text: String,
    pub json: serde_json::Value,
    pub failure: Option<String>,
}

#[cfg(feature = "std")]
impl Report {
    pub fn new(text: String, json: serde_json::Value) -> Self {
        Self {
            text,
            json,
            failure: None,
        }
    }

    /// A report whose text is its JSON, pretty-printed with a trailing newline.
    pub fn pretty(json: serde_json::Value) -> Self {
        let text = format!(
            "{}\n",
            serde_json::to_string_pretty(&json).unwrap_or_default()
        );
        Self::new(text, json)
    }
}
