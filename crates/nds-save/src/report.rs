//! Verification reports.
#[allow(unused_imports)]
use crate::prelude::*;

use core::ops::Range;

use serde_json::{json, Value as Json};

use crate::checksum::{Algorithm, Site};
use crate::field::hex;

/// What a check guards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckKind {
    Checksum(Algorithm),
    /// A fixed signature the reader compares.
    Magic,
    /// A version value the reader requires.
    Version,
    /// A generation marker and its complement.
    Toggle,
    /// A cross-reference between structures (an index, a map entry, a count).
    Structure,
}

impl CheckKind {
    pub fn label(&self) -> String {
        match self {
            Self::Checksum(a) => a.label(),
            Self::Magic => "magic".into(),
            Self::Version => "version".into(),
            Self::Toggle => "toggle".into(),
            Self::Structure => "structure".into(),
        }
    }
}

/// One evaluated check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub kind: CheckKind,
    /// Absolute offset of the checked value.
    pub at: usize,
    /// Absolute byte ranges whose content the check depends on.
    pub covers: Vec<Range<usize>>,
    pub stored: String,
    pub expected: String,
    pub ok: bool,
}

impl Check {
    pub(crate) fn checksum(name: &str, site: &Site, data: &[u8]) -> Self {
        let w = site.algorithm.width();
        let stored = formatkit_core::bytes_at(data, site.field, w)
            .map(hex)
            .unwrap_or_default();
        let expected = site
            .expected_bytes(data)
            .map(|b| hex(&b))
            .unwrap_or_default();
        Self {
            name: name.into(),
            kind: CheckKind::Checksum(site.algorithm),
            at: site.field,
            covers: vec![site.covers.clone()],
            ok: site.verify(data).unwrap_or(false),
            stored,
            expected,
        }
    }

    pub(crate) fn value(
        name: &str,
        kind: CheckKind,
        at: usize,
        len: usize,
        stored: String,
        expected: String,
        ok: bool,
    ) -> Self {
        Self {
            name: name.into(),
            kind,
            at,
            covers: core::iter::once(at..at + len).collect(),
            stored,
            expected,
            ok,
        }
    }

    pub(crate) fn bytes(name: &str, kind: CheckKind, at: usize, data: &[u8], want: &[u8]) -> Self {
        let got = formatkit_core::bytes_at(data, at, want.len()).ok();
        Self::value(
            name,
            kind,
            at,
            want.len(),
            got.map(hex).unwrap_or_default(),
            hex(want),
            got == Some(want),
        )
    }

    pub fn is_checksum(&self) -> bool {
        matches!(self.kind, CheckKind::Checksum(_))
    }

    pub fn to_json(&self) -> Json {
        json!({
            "name": self.name,
            "kind": self.kind.label(),
            "at": self.at,
            "covers": self.covers.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>(),
            "stored": self.stored,
            "expected": self.expected,
            "ok": self.ok,
        })
    }
}

/// How the reader treats a unit (a block, slot, record copy or directory).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitState {
    /// Every check passes.
    Valid,
    /// In use but a check fails: the reader rejects it.
    Invalid,
    /// Marked unused; the reader treats it as empty and checks nothing.
    Empty,
    /// Erased media (all `0xFF`) or never written.
    Erased,
}

impl UnitState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Invalid => "invalid",
            Self::Empty => "empty",
            Self::Erased => "erased",
        }
    }
}

/// One checked structural unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub name: String,
    pub span: Range<usize>,
    pub state: UnitState,
    /// Whether the reader would load this unit (the newest generation, the copy picked
    /// by the redundancy rule, ...).
    pub selected: bool,
    pub checks: Vec<Check>,
}

impl Unit {
    pub(crate) fn new(name: &str, span: Range<usize>, checks: Vec<Check>) -> Self {
        let state = if checks.iter().all(|c| c.ok) {
            UnitState::Valid
        } else {
            UnitState::Invalid
        };
        Self {
            name: name.into(),
            span,
            state,
            selected: true,
            checks,
        }
    }

    pub fn to_json(&self) -> Json {
        json!({
            "name": self.name,
            "span": [self.span.start, self.span.end],
            "state": self.state.label(),
            "selected": self.selected,
            "checks": self.checks.iter().map(Check::to_json).collect::<Vec<_>>(),
        })
    }
}

/// Overall outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Every unit the reader loads is valid (or legitimately empty).
    Valid,
    /// A unit is damaged, but the family's redundancy supplies a valid one; the reader
    /// loads that and normally repairs the other.
    Recoverable,
    /// The reader rejects the save (or the part it needs).
    Invalid,
    /// Nothing in the image belongs to this layout.
    Unrecognised,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Recoverable => "recoverable",
            Self::Invalid => "invalid",
            Self::Unrecognised => "unrecognised",
        }
    }
}

/// The result of [`crate::SaveFormat::verify`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub family: &'static str,
    pub verdict: Verdict,
    pub units: Vec<Unit>,
    pub notes: Vec<String>,
}

impl Report {
    pub fn ok(&self) -> bool {
        matches!(self.verdict, Verdict::Valid | Verdict::Recoverable)
    }

    /// Every check, in unit order.
    pub fn checks(&self) -> impl Iterator<Item = (&Unit, &Check)> {
        self.units
            .iter()
            .flat_map(|u| u.checks.iter().map(move |c| (u, c)))
    }

    /// Checks that failed in units that are in use.
    pub fn failures(&self) -> Vec<String> {
        self.checks()
            .filter(|(u, c)| !c.ok && u.state == UnitState::Invalid)
            .map(|(u, c)| format!("{}: {}", u.name, c.name))
            .collect()
    }

    /// Names of checksum checks (in units the reader checks) whose covered range overlaps
    /// `range`. Empty means a change there needs no checksum update.
    pub fn checksums_over(&self, range: Range<usize>) -> Vec<String> {
        self.checks()
            .filter(|(u, c)| {
                c.is_checksum()
                    && u.state != UnitState::Empty
                    && u.state != UnitState::Erased
                    && c.covers
                        .iter()
                        .any(|r| r.start < range.end && range.start < r.end)
            })
            .map(|(u, c)| format!("{}: {}", u.name, c.name))
            .collect()
    }

    pub fn to_json(&self) -> Json {
        json!({
            "family": self.family,
            "verdict": self.verdict.label(),
            "units": self.units.iter().map(Unit::to_json).collect::<Vec<_>>(),
            "notes": self.notes,
        })
    }
}
