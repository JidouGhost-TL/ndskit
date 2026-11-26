//! Capability records for the `formatkit.capabilities.v1` manifest.
//!
//! Every ndskit format crate exports `pub const FORMATS: &[FormatEntry]` from its
//! `catalog` module, describing what the crate does with each format it owns. The
//! facade (`ndskit::catalog`) concatenates them; `ndskit capabilities` prints the
//! result and `CAPABILITIES.md` / `capabilities.json` are generated from it.
//!
//! Claims are kept to what the repository proves:
//!
//! - [`Capability::Parse`]: a strict structural parser into a typed model.
//! - [`Capability::Decode`]: conversion to a neutral representation (pixels, PCM,
//!   MIDI, glTF, decompressed bytes, text, field values).
//! - [`Capability::Reproduce`]: the parsed model is written back byte-identical.
//! - [`Capability::Edit`]: a modified model (members, fields, strings) is written
//!   back as a valid file, recomputing the layout it depends on.
//! - [`Capability::Author`]: a new file is built from neutral input or from parts.
//!
//! Tiers (`formatkit-promotion.md` section 6): `1` synthetic producer tests, `2` the
//! external golden corpus (listed in [`FormatEntry::corpus_keys`]) passes in required
//! mode, `3` an independent native consumer accepts the output. `0` means no recorded
//! acceptance test yet.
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
}
#[allow(unused_imports)]
use prelude::*;

/// One verb a crate supports for a format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Capability {
    Parse,
    Decode,
    Reproduce,
    Edit,
    Author,
}

impl Capability {
    /// Every capability, in manifest order.
    pub const ALL: [Capability; 5] = [
        Capability::Parse,
        Capability::Decode,
        Capability::Reproduce,
        Capability::Edit,
        Capability::Author,
    ];

    /// The manifest spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Capability::Parse => "parse",
            Capability::Decode => "decode",
            Capability::Reproduce => "reproduce",
            Capability::Edit => "edit",
            Capability::Author => "author",
        }
    }
}

/// Manifest category of a format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category {
    Rom,
    Archive,
    Compression,
    Gfx,
    Model,
    Animation,
    Font,
    Audio,
    Video,
    Text,
    Save,
    Data,
}

impl Category {
    /// The manifest spelling (also the prefix of every [`FormatEntry::id`]).
    pub const fn as_str(self) -> &'static str {
        match self {
            Category::Rom => "rom",
            Category::Archive => "archive",
            Category::Compression => "compression",
            Category::Gfx => "gfx",
            Category::Model => "model",
            Category::Animation => "animation",
            Category::Font => "font",
            Category::Audio => "audio",
            Category::Video => "video",
            Category::Text => "text",
            Category::Save => "save",
            Category::Data => "data",
        }
    }
}

/// What one crate supports for one format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatEntry {
    /// `<category>.<name>`, lowercase, stable (e.g. `gfx.nitro-nclr`).
    pub id: &'static str,
    pub category: Category,
    /// Owning crate.
    pub crate_name: &'static str,
    /// Sorted, deduplicated, drawn from [`Capability::ALL`].
    pub capabilities: &'static [Capability],
    /// Highest verified acceptance tier (0..=3).
    pub tier: u8,
    /// Signatures in reading order, as the asset walker names them (`NCLR`, `NARC`,
    /// `SDAT`); empty for headerless formats.
    pub signatures: &'static [&'static str],
    /// Golden-corpus keys whose suites cover this format (required for tier 2).
    pub corpus_keys: &'static [&'static str],
    /// One neutral sentence.
    pub notes: &'static str,
}

impl FormatEntry {
    /// Whether the entry supports `c`.
    pub fn has(&self, c: Capability) -> bool {
        self.capabilities.contains(&c)
    }

    /// Problems with the entry (empty when it is well formed).
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        let prefix = format!("{}.", self.category.as_str());
        if !self.id.starts_with(&prefix) || self.id.len() == prefix.len() {
            p.push(format!("{}: id must start with {prefix:?}", self.id));
        }
        if !self
            .id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        {
            p.push(format!("{}: id must be lowercase [a-z0-9.-]", self.id));
        }
        if self.capabilities.is_empty() {
            p.push(format!("{}: no capabilities", self.id));
        }
        if self.capabilities.windows(2).any(|w| w[0] >= w[1]) {
            p.push(format!(
                "{}: capabilities must be sorted and unique",
                self.id
            ));
        }
        if self.tier > 3 {
            p.push(format!("{}: tier {} out of range", self.id, self.tier));
        }
        if self.tier >= 2 && self.corpus_keys.is_empty() {
            p.push(format!("{}: tier {} needs corpus keys", self.id, self.tier));
        }
        if self.notes.trim().is_empty() {
            p.push(format!("{}: empty notes", self.id));
        }
        p
    }
}

/// Shorthand used by the crate catalogs.
pub mod caps {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::Capability::{self, *};

    pub const P: &[Capability] = &[Parse];
    pub const PD: &[Capability] = &[Parse, Decode];
    pub const PR: &[Capability] = &[Parse, Reproduce];
    pub const PDR: &[Capability] = &[Parse, Decode, Reproduce];
    pub const PRE: &[Capability] = &[Parse, Reproduce, Edit];
    pub const PDE: &[Capability] = &[Parse, Decode, Edit];
    pub const PDRE: &[Capability] = &[Parse, Decode, Reproduce, Edit];
    pub const PRA: &[Capability] = &[Parse, Reproduce, Author];
    pub const PDRA: &[Capability] = &[Parse, Decode, Reproduce, Author];
    pub const PREA: &[Capability] = &[Parse, Reproduce, Edit, Author];
    pub const PDREA: &[Capability] = &[Parse, Decode, Reproduce, Edit, Author];
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn well_formed_entry_has_no_problems() {
        let e = FormatEntry {
            id: "gfx.example",
            category: Category::Gfx,
            crate_name: "nds-example",
            capabilities: caps::PDR,
            tier: 1,
            signatures: &["EXMP"],
            corpus_keys: &[],
            notes: "Example.",
        };
        assert!(e.problems().is_empty());
        assert!(e.has(Capability::Decode));
        assert!(!e.has(Capability::Edit));
    }

    #[test]
    fn tier_two_needs_corpus_keys_and_ids_need_their_category() {
        let e = FormatEntry {
            id: "audio.example",
            category: Category::Gfx,
            crate_name: "nds-example",
            capabilities: &[Capability::Decode, Capability::Parse],
            tier: 2,
            signatures: &[],
            corpus_keys: &[],
            notes: "x",
        };
        assert_eq!(e.problems().len(), 3);
    }
}
