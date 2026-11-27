//! The outcome of reproducing one stored compression layer from its decoded bytes.
//!
//! A whole-image rebuild that re-encodes every layer (level 2) keeps a re-encoded
//! stream only when it is byte-identical to the stored one. A stream no encoder policy
//! reproduces is carried as stored, and the rebuild records it with a [`PassThrough`]
//! reason so the level-2 figure never counts it as re-encoded.
#[allow(unused_imports)]
use crate::prelude::*;

use core::fmt;

/// Why a stored stream was carried as stored instead of re-encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Reason {
    /// Every encoder policy tried decodes back to the data but none gives the stored
    /// bytes.
    NoPolicyMatch,
    /// The stream's encoder is identified, but its engine is a pluggable hook and none
    /// is registered (see [`crate::deflate`]).
    EngineNotSelected,
    /// The stream's encoder family has an engine, but the engine does not cover the
    /// release class that made this stream (for zlib: the 1.0.x early-cut class until
    /// zlib-historic's own deflate core covers it).
    EngineUnsupported,
    /// No encoder for the stream's family is available here.
    NoEncoder,
    /// The stored stream did not parse as its layer (it should have at unpack).
    Unparsed,
}

impl Reason {
    /// Stable name for logs and summaries.
    pub fn name(self) -> &'static str {
        match self {
            Self::NoPolicyMatch => "no-policy-match",
            Self::EngineNotSelected => "engine-not-selected",
            Self::EngineUnsupported => "engine-unsupported",
            Self::NoEncoder => "no-encoder",
            Self::Unparsed => "unparsed",
        }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A stream carried as stored, with why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassThrough {
    pub reason: Reason,
    /// Free-form detail: the policies tried, the first difference, the identified
    /// encoder.
    pub detail: String,
}

/// How one stored layer was reproduced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Re-encoded bytes equal to the stored stream; `variant` names the encoder policy.
    Exact { bytes: Vec<u8>, variant: String },
    /// Not reproduced; the stored stream is to be carried.
    PassThrough(PassThrough),
}

impl Outcome {
    pub fn pass(reason: Reason, detail: impl Into<String>) -> Self {
        Self::PassThrough(PassThrough {
            reason,
            detail: detail.into(),
        })
    }

    /// Pick the first candidate equal to `stored`; else a [`Reason::NoPolicyMatch`]
    /// pass-through naming the policies tried and where the first one differs.
    pub fn first_exact(
        stored: &[u8],
        candidates: impl IntoIterator<Item = (String, Option<Vec<u8>>)>,
    ) -> Self {
        let mut tried = Vec::new();
        let mut first_diff = None;
        for (variant, bytes) in candidates {
            match bytes {
                Some(b) if b == stored => return Self::Exact { bytes: b, variant },
                Some(b) => {
                    first_diff.get_or_insert_with(|| (variant.clone(), diff_at(&b, stored)));
                }
                None => {}
            }
            tried.push(variant);
        }
        let at = first_diff
            .map(|(v, at)| format!("; {v} differs at 0x{at:x}"))
            .unwrap_or_default();
        Self::pass(
            Reason::NoPolicyMatch,
            format!("tried {}{at}", tried.join(", ")),
        )
    }
}

/// Offset of the first differing byte (the shorter length when one is a prefix).
pub fn diff_at(a: &[u8], b: &[u8]) -> usize {
    a.iter()
        .zip(b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn first_exact_picks_the_matching_policy() {
        let o = Outcome::first_exact(
            b"abc",
            [
                ("one".to_string(), Some(b"abd".to_vec())),
                ("none".to_string(), None),
                ("two".to_string(), Some(b"abc".to_vec())),
            ],
        );
        assert_eq!(
            o,
            Outcome::Exact {
                bytes: b"abc".to_vec(),
                variant: "two".into()
            }
        );
        let Outcome::PassThrough(p) =
            Outcome::first_exact(b"abc", [("one".to_string(), Some(b"ab".to_vec()))])
        else {
            panic!("expected a pass-through");
        };
        assert_eq!(p.reason, Reason::NoPolicyMatch);
        assert_eq!(p.detail, "tried one; one differs at 0x2");
    }
}
