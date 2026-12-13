//! Kit extensions of the save-definition engine ([`crate::def`]): the checksum kinds the
//! constraint schema has no parameters for, and the per-checksum rules that decide when a
//! checksum is in force and which copy a loader accepts.
//!
//! Everything here is read from a definition's `checksum_impl` entry (keyed by checksum
//! id), next to the constraint document, so the constraint document itself stays exactly
//! the shape the cross-kit schema fixes.
//!
//! **Kinds** (`"kind"`):
//!
//! - `lfsr` — a bit-serial CRC register fed one data bit at a time, no augmentation:
//!   `{width 1..=32, poly, init, bit_order "msb"|"lsb", mode "divide"|"test_after_shift",
//!   xor_out, nbits?, stored_bit?}`. `divide` is polynomial division (the bit shifted out of
//!   the top selects the XOR: `M(x) mod P`); `test_after_shift` shifts the data bit in and
//!   XORs when the register's top bit is then set (that bit is never cleared). `nbits`
//!   limits the input to the first bits of the covered bytes; `stored_bit` (1..=7) stores
//!   the value at that bit of `stored_offset` in the same bit order, and the bits of that
//!   byte below it are input too (a value written into a packed bit stream).
//! - `weighted_sum` — `{unit 1|4, seed, bits}`: `c = seed`, then over the covered bytes with
//!   `n` = bytes left: for a 4-byte unit while `n >= 4`, `c += (b0+b1+b2+b3) * n`, `n -= 4`;
//!   otherwise `c += b * n`, `n -= 1`; masked to `bits`.
//! - `xor_weighted_sum` — `{key, step, bias, signed_bytes, bits}`:
//!   `acc += (byte + bias) * (u ^ key)`, `u += step` per byte (32-bit wrapping).
//! - `jenkins_lookup2` — `{golden, initval}`: Bob Jenkins' 1996 `hash()` over the covered
//!   bytes, returning `c` (`golden` is the initial `a` and `b`, normally `0x9e3779b9`).
//! - `sha1` / `hmac_sha1` (`{key_hex}`) — a 20-byte digest stored as raw bytes
//!   (`stored_width` 20, or wider with the rest zero).
//! - `stride0_sum` — `{len_from {offset, width, endianness}, bits}`: the value at the covered
//!   range's start counted `len` times by the summing loop's stride-0 read
//!   (`(len >> 2) * u32 + (len & 2 ? u16 : 0) + (len & 1 ? u8 : 0)`, all at that start).
//! - `rotl_xor` — `{bits, rotate, seed}`: `c = rotl(c, rotate) ^ byte`.
//! - `shift_add_xorfold` — `{shift, add, seed, xor_len}`: per byte `t = (h << shift) + byte +
//!   add` in 64 bits, `h = lo32(t) ^ hi32(t)`; then `h ^ len` when `xor_len`.
//! - `shift_addxor` — `{add}`: `v = byte << (i mod 4)`; `!((Σ (v + add)) ^ (⊕ v))`.
//! - `fletcher_ones` — Fletcher-32 over little-endian 16-bit words with both sums seeded
//!   `0xffff` and end-around carry (residues `1..=0xffff`; zero is `0xffff`).
//!
//! **Rules** (in the same entry, with or without a `kind`):
//!
//! - `active_if` — a condition, or a list that must all hold; the checksum is in force only
//!   then (otherwise it is reported as not in force, never as a failure). A condition reads
//!   `{offset, width 1|2|4|8, endianness, mask?, signed?}` and tests one of `equals`,
//!   `not_equals`, `nonzero`, `greater_than`, `less_than`, `equals_hex`, `not_equals_hex`
//!   (bytes, `width` from the hex); `{"all": [...]}`, `{"any": [...]}` and `{"not": c}`
//!   combine them.
//! - `any_of` — a group name: the group passes when any member in force passes (a loader
//!   that falls back to another copy). `newest` (`{offset, width, endianness}`, a counter
//!   per member) reports which passing copy a newest-copy loader takes.
//!   `copy` labels the members of one copy: a copy passes when every member of it in force
//!   passes (a record whose two checksums must both hold).
//! - `requires` — a checksum id (or list): this checksum is in force only when those are in
//!   force and pass (a loader that checks the slots only after the header checks out). In a
//!   repeated entry, `x` means copy `i` of a repeated `x` when there is one.
//! - `reject_computed` — computed values the loader refuses even when stored equals them.
//! - `soft` — a mismatch is reported but does not fail the check: the loader resets that part
//!   to defaults and keeps the save, or writes the value and never checks it. `fix` still
//!   writes it. A group whose members are all soft is soft too.
//! - `covered_end_from` — `{offset, width, endianness, add}`: the last covered range ends at
//!   that stored value plus `add` (a length field).
//! - `relative_to` — `{offset, width, endianness, signed?}`: covered ranges and the stored
//!   field are offsets from that stored pointer (combine with `active_if` for "pointer > 0").
//! - `repeat` — `{count, stride}`: `count` copies of the checksum `stride` bytes apart (ids
//!   `<id>[i]`, group names `<group>[i]`); every offset of the entry moves with the copy.
#[allow(unused_imports)]
use crate::prelude::*;

use core::ops::Range;

use formatkit_core::{Error, Result};
use serde_json::Value as Json;

use crate::field::{json_usize, unhex};

fn bad(msg: impl Into<String>) -> Error {
    Error::Malformed(msg.into())
}

pub(crate) fn num(v: Option<&Json>) -> Option<u64> {
    match v? {
        Json::Number(n) => n.as_u64().or_else(|| n.as_i64().map(|i| i as u64)),
        Json::String(s) => crate::field::parse_uint(s).ok(),
        _ => None,
    }
}

fn mask_of(bits: u32) -> u64 {
    if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    }
}

// ---- stored-field references and conditions -------------------------------------------------

/// An integer stored in the image (a counter, pointer, length or flag).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldRef {
    pub offset: usize,
    pub width: usize,
    pub little: bool,
}

impl FieldRef {
    fn parse(v: &Json, what: &str, little: bool) -> Result<Self> {
        let offset =
            json_usize(v.get("offset")).ok_or_else(|| bad(format!("{what}: missing offset")))?;
        let width = json_usize(v.get("width")).unwrap_or(1);
        if ![1, 2, 4, 8].contains(&width) {
            return Err(bad(format!("{what}: width {width}")));
        }
        let little = match v.get("endianness").and_then(Json::as_str) {
            Some("big") => false,
            Some("little") => true,
            _ => little,
        };
        Ok(Self {
            offset,
            width,
            little,
        })
    }

    /// Parse a little-endian-by-default reference (`{offset, width, endianness}`).
    pub fn parse_pub(v: &Json, what: &str) -> Result<Self> {
        Self::parse(v, what, true)
    }

    pub(crate) fn shifted(&self, by: usize) -> Result<Self> {
        Ok(Self {
            offset: self
                .offset
                .checked_add(by)
                .ok_or_else(|| bad("repeat: a field offset overflows"))?,
            ..self.clone()
        })
    }

    /// The unsigned value.
    pub fn read(&self, data: &[u8]) -> Result<u64> {
        let b = formatkit_core::bytes_at(data, self.offset, self.width)?;
        Ok(if self.little {
            b.iter().rev().fold(0u64, |a, &x| (a << 8) | u64::from(x))
        } else {
            b.iter().fold(0u64, |a, &x| (a << 8) | u64::from(x))
        })
    }

    fn read_signed(&self, data: &[u8]) -> Result<i64> {
        let raw = self.read(data)?;
        let sh = 64 - 8 * self.width as u32;
        Ok(((raw << sh) as i64) >> sh)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Test {
    Equals(u64),
    NotEquals(u64),
    Nonzero(bool),
    Greater(i64),
    Less(i64),
    Bytes(Vec<u8>, bool),
}

/// A condition on the image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cond {
    Leaf {
        at: FieldRef,
        mask: Option<u64>,
        signed: bool,
        test: TestBox,
    },
    All(Vec<Cond>),
    Any(Vec<Cond>),
    Not(Box<Cond>),
}

/// The comparison of a [`Cond::Leaf`] (opaque; built by the parser).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestBox(Test);

impl Cond {
    /// Parse one condition, or a list (all must hold).
    pub fn parse(v: &Json, little: bool) -> Result<Self> {
        if let Some(a) = v.as_array() {
            return Ok(Cond::All(
                a.iter()
                    .map(|c| Cond::parse(c, little))
                    .collect::<Result<_>>()?,
            ));
        }
        if let Some(a) = v.get("all").and_then(Json::as_array) {
            return Ok(Cond::All(
                a.iter()
                    .map(|c| Cond::parse(c, little))
                    .collect::<Result<_>>()?,
            ));
        }
        if let Some(a) = v.get("any").and_then(Json::as_array) {
            return Ok(Cond::Any(
                a.iter()
                    .map(|c| Cond::parse(c, little))
                    .collect::<Result<_>>()?,
            ));
        }
        if let Some(c) = v.get("not") {
            return Ok(Cond::Not(Box::new(Cond::parse(c, little)?)));
        }
        let hex = v
            .get("equals_hex")
            .map(|h| (h, true))
            .or_else(|| v.get("not_equals_hex").map(|h| (h, false)));
        if let Some((h, eq)) = hex {
            let b = unhex(
                h.as_str()
                    .ok_or_else(|| bad("condition: hex must be a string"))?,
            )?;
            if b.is_empty() {
                return Err(bad("condition: empty hex"));
            }
            let offset =
                json_usize(v.get("offset")).ok_or_else(|| bad("condition: missing offset"))?;
            return Ok(Cond::Leaf {
                at: FieldRef {
                    offset,
                    width: b.len(),
                    little,
                },
                mask: None,
                signed: false,
                test: TestBox(Test::Bytes(b, eq)),
            });
        }
        let at = FieldRef::parse(v, "condition", little)?;
        let signed = v.get("signed").and_then(Json::as_bool).unwrap_or(false);
        let test = if let Some(n) = num(v.get("equals")) {
            Test::Equals(n)
        } else if let Some(n) = num(v.get("not_equals")) {
            Test::NotEquals(n)
        } else if let Some(b) = v.get("nonzero").and_then(Json::as_bool) {
            Test::Nonzero(b)
        } else if let Some(n) = v.get("greater_than").and_then(Json::as_i64) {
            Test::Greater(n)
        } else if let Some(n) = v.get("less_than").and_then(Json::as_i64) {
            Test::Less(n)
        } else {
            return Err(bad("condition: no test (equals, not_equals, nonzero, greater_than, less_than, equals_hex, not_equals_hex)"));
        };
        Ok(Cond::Leaf {
            at,
            mask: num(v.get("mask")),
            signed,
            test: TestBox(test),
        })
    }

    fn shifted(&self, by: usize) -> Result<Self> {
        Ok(match self {
            Cond::Leaf {
                at,
                mask,
                signed,
                test,
            } => Cond::Leaf {
                at: at.shifted(by)?,
                mask: *mask,
                signed: *signed,
                test: test.clone(),
            },
            Cond::All(v) => Cond::All(v.iter().map(|c| c.shifted(by)).collect::<Result<_>>()?),
            Cond::Any(v) => Cond::Any(v.iter().map(|c| c.shifted(by)).collect::<Result<_>>()?),
            Cond::Not(c) => Cond::Not(Box::new(c.shifted(by)?)),
        })
    }

    /// Whether the condition holds on `data`.
    pub fn eval(&self, data: &[u8]) -> Result<bool> {
        Ok(match self {
            Cond::All(v) => {
                for c in v {
                    if !c.eval(data)? {
                        return Ok(false);
                    }
                }
                true
            }
            Cond::Any(v) => {
                for c in v {
                    if c.eval(data)? {
                        return Ok(true);
                    }
                }
                false
            }
            Cond::Not(c) => !c.eval(data)?,
            Cond::Leaf {
                at,
                mask,
                signed,
                test,
            } => match &test.0 {
                Test::Bytes(want, eq) => {
                    let got = formatkit_core::bytes_at(data, at.offset, want.len())?;
                    (got == want.as_slice()) == *eq
                }
                t => {
                    let raw = at.read(data)?;
                    let v = mask.map_or(raw, |m| raw & m);
                    let sv = if *signed && mask.is_none() {
                        at.read_signed(data)?
                    } else {
                        v as i64
                    };
                    match t {
                        Test::Equals(n) => v == *n,
                        Test::NotEquals(n) => v != *n,
                        Test::Nonzero(b) => (v != 0) == *b,
                        Test::Greater(n) => sv > *n,
                        Test::Less(n) => sv < *n,
                        Test::Bytes(..) => unreachable!(),
                    }
                }
            },
        })
    }
}

/// The per-checksum rules of a definition entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckRules {
    pub active_if: Option<Cond>,
    pub group: Option<String>,
    pub newest: Option<FieldRef>,
    pub reject_computed: Vec<u64>,
    /// Copy label inside an any-of group: a copy passes when all its members in force pass.
    pub copy: Option<String>,
    /// Checksums that must be in force and pass before this one is in force.
    pub requires: Vec<String>,
    /// A mismatch is reported but does not reject the save (the loader falls back to
    /// defaults for that part, or never checks the value).
    pub soft: bool,
    pub covered_end_from: Option<(FieldRef, i64)>,
    pub relative_to: Option<(FieldRef, bool)>,
    /// Bit (1..=7) of the stored byte the value starts at (an `lfsr` packed stream).
    pub stored_bit: u8,
}

// ---- unknown-key rejection ----------------------------------------------------------------------
//
// `CheckRules::parse` and `parse_impl`'s `kind` arms only ever read keys they know by
// name (`e.get("...")`), so a misspelled key (`"relativ_to"`, `"activ_if"`) used to be
// silently ignored: the rule simply never applied, and the entry still loaded. These
// validators reject any key outside the fixed set a `checksum_impl` entry (or one of its
// nested, fixed-shape objects) accepts — `formatkit-schema`'s `deny_unknown_fields`
// equivalent for this engine's own extension document.

/// Rule keys every `checksum_impl` entry accepts regardless of `kind`.
const RULE_KEYS: &[&str] = &[
    "kind",
    "active_if",
    "any_of",
    "copy",
    "soft",
    "requires",
    "newest",
    "reject_computed",
    "covered_end_from",
    "relative_to",
    "stored_bit",
    "repeat",
];

/// Extra keys one `kind` consumes, beyond [`RULE_KEYS`].
fn kind_keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "lfsr" => &["width", "poly", "init", "bit_order", "mode", "xor_out", "nbits"],
        "weighted_sum" => &["unit", "seed", "bits"],
        "xor_weighted_sum" => &["key", "step", "bias", "signed_bytes", "bits"],
        "jenkins_lookup2" => &["golden", "initval"],
        "hmac_sha1" => &["key_hex"],
        "stride0_sum" => &["len_from", "bits"],
        "rotl_xor" => &["bits", "rotate", "seed"],
        "shift_add_xorfold" => &["shift", "add", "seed", "xor_len"],
        "shift_addxor" => &["add"],
        "fold" => &["unit", "bits", "endianness", "op", "fold", "post", "seed"],
        "crc16" | "crc32" => &["poly", "init", "xor_out", "reflected"],
        // "sha1", "fletcher_ones" and "container" take no extra keys.
        _ => &[],
    }
}

/// The offset-reference shape (`{offset, width, endianness}`), optionally with `extra`
/// keys the caller also reads from the same object (`relative_to`'s `signed`,
/// `covered_end_from`'s `add`).
fn field_ref_keys(extra: &[&'static str]) -> Vec<&'static str> {
    let mut v = vec!["offset", "width", "endianness"];
    v.extend_from_slice(extra);
    v
}

/// `v`'s keys (when it is a JSON object) must all be in `allowed`; otherwise a `what`
/// error names the first one that is not.
fn deny_unknown_keys(v: &Json, allowed: &[&str], what: &str) -> Result<()> {
    let Some(obj) = v.as_object() else {
        return Ok(());
    };
    for k in obj.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(bad(format!("{what}: unknown key {k:?}")));
        }
    }
    Ok(())
}

/// A condition's own keys, recursively (mirrors [`Cond::parse`]'s branching exactly, so
/// every key that parser reads is accepted and nothing else is).
fn deny_unknown_cond_keys(v: &Json) -> Result<()> {
    if let Some(a) = v.as_array() {
        return a.iter().try_for_each(deny_unknown_cond_keys);
    }
    if let Some(a) = v.get("all").and_then(Json::as_array) {
        deny_unknown_keys(v, &["all"], "condition")?;
        return a.iter().try_for_each(deny_unknown_cond_keys);
    }
    if let Some(a) = v.get("any").and_then(Json::as_array) {
        deny_unknown_keys(v, &["any"], "condition")?;
        return a.iter().try_for_each(deny_unknown_cond_keys);
    }
    if let Some(c) = v.get("not") {
        deny_unknown_keys(v, &["not"], "condition")?;
        return deny_unknown_cond_keys(c);
    }
    if v.get("equals_hex").is_some() {
        return deny_unknown_keys(v, &["offset", "equals_hex"], "condition");
    }
    if v.get("not_equals_hex").is_some() {
        return deny_unknown_keys(v, &["offset", "not_equals_hex"], "condition");
    }
    deny_unknown_keys(
        v,
        &[
            "offset",
            "width",
            "endianness",
            "mask",
            "signed",
            "equals",
            "not_equals",
            "nonzero",
            "greater_than",
            "less_than",
        ],
        "condition",
    )
}

/// Reject a `checksum_impl` entry carrying a key outside the fixed set its `kind` (if
/// any) and the per-checksum rules accept, including the nested fixed-shape objects
/// (`relative_to`, `covered_end_from`, `newest`, `len_from`, `repeat`, `active_if`).
pub(crate) fn deny_unknown_entry_keys(e: Option<&Json>) -> Result<()> {
    let Some(e) = e else {
        return Ok(());
    };
    let mut allowed = RULE_KEYS.to_vec();
    if let Some(k) = e.get("kind").and_then(Json::as_str) {
        allowed.extend_from_slice(kind_keys(k));
    }
    deny_unknown_keys(e, &allowed, "checksum_impl")?;
    if let Some(v) = e.get("relative_to") {
        deny_unknown_keys(v, &field_ref_keys(&["signed"]), "relative_to")?;
    }
    if let Some(v) = e.get("covered_end_from") {
        deny_unknown_keys(v, &field_ref_keys(&["add"]), "covered_end_from")?;
    }
    if let Some(v) = e.get("newest") {
        deny_unknown_keys(v, &field_ref_keys(&[]), "newest")?;
    }
    if let Some(v) = e.get("len_from") {
        deny_unknown_keys(v, &field_ref_keys(&[]), "len_from")?;
    }
    if let Some(v) = e.get("repeat") {
        deny_unknown_keys(v, &["count", "stride"], "repeat")?;
    }
    if let Some(v) = e.get("active_if") {
        deny_unknown_cond_keys(v)?;
    }
    Ok(())
}

/// `repeat` of an entry: `(count, stride)`.
pub(crate) fn parse_repeat(e: Option<&Json>) -> Result<Option<(usize, usize)>> {
    let Some(r) = e.and_then(|e| e.get("repeat")) else {
        return Ok(None);
    };
    let count = json_usize(r.get("count")).ok_or_else(|| bad("repeat: missing count"))?;
    let stride = json_usize(r.get("stride")).ok_or_else(|| bad("repeat: missing stride"))?;
    if count == 0 || count > 65_536 || stride == 0 {
        return Err(bad(format!("repeat: count {count}, stride {stride}")));
    }
    Ok(Some((count, stride)))
}

impl CheckRules {
    pub(crate) fn parse(e: Option<&Json>, little: bool) -> Result<Self> {
        let Some(e) = e else {
            return Ok(Self::default());
        };
        let fref = |k: &str| -> Result<Option<FieldRef>> {
            e.get(k).map(|v| FieldRef::parse(v, k, little)).transpose()
        };
        let stored_bit = json_usize(e.get("stored_bit")).unwrap_or(0);
        if stored_bit > 7 {
            return Err(bad(format!("stored_bit {stored_bit}")));
        }
        Ok(Self {
            active_if: e
                .get("active_if")
                .map(|c| Cond::parse(c, little))
                .transpose()?,
            group: e.get("any_of").and_then(Json::as_str).map(str::to_string),
            copy: e.get("copy").and_then(Json::as_str).map(str::to_string),
            soft: e.get("soft").and_then(Json::as_bool).unwrap_or(false),
            requires: match e.get("requires") {
                None => Vec::new(),
                Some(Json::String(s)) => vec![s.clone()],
                Some(Json::Array(a)) => a
                    .iter()
                    .map(|x| {
                        x.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| bad("requires: checksum ids"))
                    })
                    .collect::<Result<_>>()?,
                Some(_) => return Err(bad("requires: a checksum id or a list")),
            },
            newest: fref("newest")?,
            reject_computed: e
                .get("reject_computed")
                .and_then(Json::as_array)
                .map(|a| a.iter().filter_map(|x| num(Some(x))).collect())
                .unwrap_or_default(),
            covered_end_from: match e.get("covered_end_from") {
                Some(v) => Some((
                    FieldRef::parse(v, "covered_end_from", little)?,
                    v.get("add").and_then(Json::as_i64).unwrap_or(0),
                )),
                None => None,
            },
            relative_to: match e.get("relative_to") {
                Some(v) => Some((
                    FieldRef::parse(v, "relative_to", little)?,
                    v.get("signed").and_then(Json::as_bool).unwrap_or(false),
                )),
                None => None,
            },
            stored_bit: stored_bit as u8,
        })
    }

    /// The rules of copy `i` of a repeated entry (every offset moved by `by`).
    pub(crate) fn shifted(&self, by: usize, i: usize) -> Result<Self> {
        Ok(Self {
            active_if: self.active_if.as_ref().map(|c| c.shifted(by)).transpose()?,
            group: self.group.as_ref().map(|g| format!("{g}[{i}]")),
            copy: self.copy.clone(),
            soft: self.soft,
            // a requirement on another repeated checksum means the same copy of it
            requires: self.requires.iter().map(|r| format!("{r}[{i}]")).collect(),
            newest: self.newest.as_ref().map(|f| f.shifted(by)).transpose()?,
            reject_computed: self.reject_computed.clone(),
            covered_end_from: self
                .covered_end_from
                .as_ref()
                .map(|(f, a)| -> Result<_> {
                    let by_i64 = i64::try_from(by)
                        .map_err(|_| bad("repeat: shift does not fit in covered_end_from"))?;
                    let add = a
                        .checked_add(by_i64)
                        .ok_or_else(|| bad("repeat: covered_end_from add overflows"))?;
                    Ok((f.shifted(by)?, add))
                })
                .transpose()?,
            relative_to: self
                .relative_to
                .as_ref()
                .map(|(f, s)| -> Result<_> { Ok((f.shifted(by)?, *s)) })
                .transpose()?,
            stored_bit: self.stored_bit,
        })
    }

    /// Whether the checksum is in force on `data`.
    pub fn active(&self, data: &[u8]) -> Result<bool> {
        match &self.active_if {
            Some(c) => c.eval(data),
            None => Ok(true),
        }
    }

    /// Covered ranges and stored offset after the length-field and pointer rules.
    pub(crate) fn resolve(
        &self,
        data: &[u8],
        covered: &[Range<usize>],
        stored: usize,
    ) -> Result<(Vec<Range<usize>>, usize)> {
        let mut cov = covered.to_vec();
        let mut st = stored;
        if let Some((f, add)) = &self.covered_end_from {
            let end = f.read(data)? as i64 + add;
            let last = cov.last_mut().ok_or_else(|| bad("no covered range"))?;
            if end < last.start as i64 || end as usize > data.len() {
                return Err(bad(format!(
                    "length field at 0x{:x} gives covered end {end}",
                    f.offset
                )));
            }
            last.end = end as usize;
        }
        if let Some((f, signed)) = &self.relative_to {
            let pointer_overflow =
                || bad(format!("pointer at 0x{:x} does not fit this target", f.offset));
            let base = if *signed {
                let v = f.read_signed(data)?;
                if v < 0 {
                    return Err(bad(format!("pointer at 0x{:x} is negative", f.offset)));
                }
                usize::try_from(v).map_err(|_| pointer_overflow())?
            } else {
                usize::try_from(f.read(data)?).map_err(|_| pointer_overflow())?
            };
            for r in &mut cov {
                let start = r.start.checked_add(base).ok_or_else(|| {
                    bad(format!(
                        "pointer at 0x{:x} overflows a covered range",
                        f.offset
                    ))
                })?;
                let end = r.end.checked_add(base).ok_or_else(|| {
                    bad(format!(
                        "pointer at 0x{:x} overflows a covered range",
                        f.offset
                    ))
                })?;
                *r = start..end;
            }
            st = st.checked_add(base).ok_or_else(|| {
                bad(format!(
                    "pointer at 0x{:x} overflows the stored offset",
                    f.offset
                ))
            })?;
        }
        Ok((cov, st))
    }
}

// ---- arithmetic -------------------------------------------------------------------------------

/// How an `lfsr` register steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfsrMode {
    /// Polynomial division: the bit shifted out of the top selects the XOR.
    Divide,
    /// Shift the data bit in, then XOR when the (kept) top bit is set.
    TestAfterShift,
}

/// A bit-serial, non-augmented CRC register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lfsr {
    pub width: u8,
    pub poly: u32,
    pub init: u32,
    pub lsb_first: bool,
    pub mode: LfsrMode,
    pub xor_out: u32,
    pub nbits: Option<usize>,
}

impl Lfsr {
    pub(crate) fn parse(e: &Json) -> Result<Self> {
        let width = json_usize(e.get("width")).unwrap_or(32);
        if !(1..=32).contains(&width) {
            return Err(bad(format!("lfsr width {width}")));
        }
        Ok(Self {
            width: width as u8,
            poly: num(e.get("poly")).ok_or_else(|| bad("lfsr needs poly"))? as u32,
            init: num(e.get("init")).unwrap_or(0) as u32,
            lsb_first: match e.get("bit_order").and_then(Json::as_str) {
                Some("lsb") => true,
                None | Some("msb") => false,
                Some(o) => return Err(bad(format!("lfsr bit_order {o:?}"))),
            },
            mode: match e.get("mode").and_then(Json::as_str) {
                None | Some("divide") => LfsrMode::Divide,
                Some("test_after_shift") => LfsrMode::TestAfterShift,
                Some(m) => return Err(bad(format!("lfsr mode {m:?}"))),
            },
            xor_out: num(e.get("xor_out")).unwrap_or(0) as u32,
            nbits: json_usize(e.get("nbits")),
        })
    }

    fn bit(&self, byte: u8, k: u32) -> u32 {
        let sh = if self.lsb_first { k } else { 7 - k };
        u32::from((byte >> sh) & 1)
    }

    /// The register after `bytes` (all bits, or the first `nbits`) and then the first
    /// `tail_bits` bits of `tail`.
    pub fn compute(&self, bytes: &[u8], tail: u8, tail_bits: u8) -> u64 {
        let mask = mask_of(u32::from(self.width)) as u32;
        let top = 1u32 << (self.width - 1);
        let poly = self.poly & mask;
        let mut reg = self.init & mask;
        let mut step = |bit: u32| match self.mode {
            LfsrMode::Divide => {
                let carry = reg & top;
                reg = ((reg << 1) | bit) & mask;
                if carry != 0 {
                    reg ^= poly;
                }
            }
            LfsrMode::TestAfterShift => {
                reg = ((reg << 1) | bit) & mask;
                if reg & top != 0 {
                    reg ^= poly;
                }
            }
        };
        let limit = self.nbits.unwrap_or(usize::MAX);
        let mut n = 0usize;
        'outer: for &b in bytes {
            for k in 0..8 {
                if n == limit {
                    break 'outer;
                }
                step(self.bit(b, k));
                n += 1;
            }
        }
        for k in 0..u32::from(tail_bits) {
            step(self.bit(tail, k));
        }
        u64::from((reg ^ self.xor_out) & mask)
    }
}

/// Position-weighted sum (see the module docs).
pub fn weighted_sum(b: &[u8], unit: usize, seed: u64, bits: u32) -> u64 {
    let mut c = seed;
    let mut n = b.len();
    let mut p = 0;
    while n > 0 {
        if unit == 4 && n >= 4 {
            let s: u64 = b[p..p + 4].iter().map(|&x| u64::from(x)).sum();
            c = c.wrapping_add(s.wrapping_mul(n as u64));
            n -= 4;
            p += 4;
        } else {
            c = c.wrapping_add(u64::from(b[p]).wrapping_mul(n as u64));
            n -= 1;
            p += 1;
        }
    }
    c & mask_of(bits)
}

/// Keyed position-weighted sum (see the module docs).
pub fn xor_weighted_sum(b: &[u8], key: u32, step: u32, bias: i64, signed: bool, bits: u32) -> u64 {
    let mut u = 0u32;
    let mut acc = 0u32;
    for &x in b {
        let v = if signed {
            i64::from(x as i8)
        } else {
            i64::from(x)
        };
        acc = acc.wrapping_add(((v + bias) as u32).wrapping_mul(u ^ key));
        u = u.wrapping_add(step);
    }
    u64::from(acc) & mask_of(bits)
}

fn lookup2_mix(a: &mut u32, b: &mut u32, c: &mut u32) {
    *a = a.wrapping_sub(*b).wrapping_sub(*c) ^ (*c >> 13);
    *b = b.wrapping_sub(*c).wrapping_sub(*a) ^ (*a << 8);
    *c = c.wrapping_sub(*a).wrapping_sub(*b) ^ (*b >> 13);
    *a = a.wrapping_sub(*b).wrapping_sub(*c) ^ (*c >> 12);
    *b = b.wrapping_sub(*c).wrapping_sub(*a) ^ (*a << 16);
    *c = c.wrapping_sub(*a).wrapping_sub(*b) ^ (*b >> 5);
    *a = a.wrapping_sub(*b).wrapping_sub(*c) ^ (*c >> 3);
    *b = b.wrapping_sub(*c).wrapping_sub(*a) ^ (*a << 10);
    *c = c.wrapping_sub(*a).wrapping_sub(*b) ^ (*b >> 15);
}

/// Bob Jenkins' 1996 `hash()` ("lookup2") of `k`.
pub fn jenkins_lookup2(k: &[u8], golden: u32, initval: u32) -> u32 {
    let w = |s: &[u8]| u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
    let (mut a, mut b, mut c) = (golden, golden, initval);
    let mut p = k;
    while p.len() >= 12 {
        a = a.wrapping_add(w(&p[0..4]));
        b = b.wrapping_add(w(&p[4..8]));
        c = c.wrapping_add(w(&p[8..12]));
        lookup2_mix(&mut a, &mut b, &mut c);
        p = &p[12..];
    }
    c = c.wrapping_add(k.len() as u32);
    // the tail: bytes 0..3 into a, 4..7 into b, 8..10 into c's upper three bytes
    for (i, &x) in p.iter().enumerate() {
        let v = u32::from(x);
        match i {
            0..=3 => a = a.wrapping_add(v << (8 * i)),
            4..=7 => b = b.wrapping_add(v << (8 * (i - 4))),
            _ => c = c.wrapping_add(v << (8 * (i - 7))),
        }
    }
    lookup2_mix(&mut a, &mut b, &mut c);
    c
}

/// The value at `start` counted `len` times by a stride-0 summing loop.
pub fn stride0_sum(data: &[u8], start: usize, len: u64, bits: u32) -> Result<u64> {
    let b = formatkit_core::bytes_at(data, start, 4)?;
    let w32 = u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let w16 = u64::from(u16::from_le_bytes([b[0], b[1]]));
    let mut c = (len >> 2).wrapping_mul(w32);
    if len & 2 != 0 {
        c = c.wrapping_add(w16);
    }
    if len & 1 != 0 {
        c = c.wrapping_add(u64::from(b[0]));
    }
    Ok(c & mask_of(bits))
}

/// `c = rotl(c, rotate) ^ byte` over `bits` bits.
pub fn rotl_xor(b: &[u8], bits: u32, rotate: u32, seed: u64) -> u64 {
    let mask = mask_of(bits);
    let r = rotate % bits;
    let mut c = seed & mask;
    for &x in b {
        if r != 0 {
            c = ((c << r) | (c >> (bits - r))) & mask;
        }
        c ^= u64::from(x);
    }
    c & mask
}

/// Per byte `t = (h << shift) + byte + add` (64-bit), `h = lo32(t) ^ hi32(t)`; then `^ len`.
pub fn shift_add_xorfold(b: &[u8], shift: u32, add: u32, seed: u32, xor_len: bool) -> u64 {
    let mut h = seed;
    for &x in b {
        let t = (u64::from(h) << shift) + u64::from(x) + u64::from(add);
        h = (t as u32) ^ ((t >> 32) as u32);
    }
    if xor_len {
        h ^= b.len() as u32;
    }
    u64::from(h)
}

/// `!((Σ (v + add)) ^ (⊕ v))` with `v = byte << (i mod 4)`.
pub fn shift_addxor(b: &[u8], add: u32) -> u64 {
    let (mut s, mut x) = (0u32, 0u32);
    for (i, &byte) in b.iter().enumerate() {
        let v = u32::from(byte) << (i % 4);
        s = s.wrapping_add(v.wrapping_add(add));
        x ^= v;
    }
    u64::from(!(s ^ x))
}

/// Fletcher-32 with both sums seeded `0xffff` and end-around carry.
pub fn fletcher_ones(b: &[u8]) -> u64 {
    let fold = |v: u32| {
        let v = (v & 0xffff) + (v >> 16);
        (v & 0xffff) + (v >> 16)
    };
    let (mut a, mut c) = (0xffffu32, 0xffffu32);
    for w in b.chunks(2) {
        let v = u32::from(w[0]) | (u32::from(*w.get(1).unwrap_or(&0)) << 8);
        a = fold(a + v);
        c = fold(c + a);
    }
    u64::from((c << 16) | a)
}

// ---- SHA-1 (FIPS 180-4) and HMAC (RFC 2104) -----------------------------------------------------
//
// Backed by RustCrypto's `sha1` / `hmac` (`default-features = false`, no_std + alloc, the
// same family as the workspace's `sha2`) instead of a hand-rolled compression function.

use hmac::{Hmac, Mac};
use sha1::{Digest, Sha1};

/// SHA-1 digest of `msg`.
pub fn sha1(msg: &[u8]) -> [u8; 20] {
    Sha1::digest(msg).into()
}

/// HMAC-SHA1 of `msg` under `key`. HMAC accepts a key of any length (RFC 2104 pads a
/// short key and hashes down a long one internally), so this never fails.
pub fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut mac =
        <Hmac<Sha1> as Mac>::new_from_slice(key).expect("HMAC-SHA1 accepts any key length");
    mac.update(msg);
    mac.finalize().into_bytes().into()
}

/// Pluggable digest provider, in the shape `formatkit_core::DigestProvider` has from
/// formatkit-core 0.2.2 (this workspace is pinned to `=0.2.0`, so the real trait is not
/// yet available; adopting it is then a type-only change, not a rewrite).
pub trait DigestProvider {
    /// An unkeyed digest identified by `algorithm` over `data`.
    fn digest(&self, algorithm: &str, data: &[u8]) -> Result<Vec<u8>>;
    /// A keyed digest (such as an HMAC) identified by `algorithm` over `data` under `key`.
    fn keyed_digest(&self, algorithm: &str, key: &[u8], data: &[u8]) -> Result<Vec<u8>>;
}

/// [`DigestProvider`] for this crate's digest kinds (`"sha1"`, `"hmac_sha1"`), the
/// pattern gbakit's `GbaDigestProvider` implements: a provider seam a future
/// `formatkit-schema` bridge can reuse unchanged. [`Impl::digest`] calls
/// [`sha1`]/[`hmac_sha1`] directly today; this type exists so that reuse needs no new
/// digest code.
#[derive(Debug, Default, Clone, Copy)]
pub struct NdsDigestProvider;

impl DigestProvider for NdsDigestProvider {
    fn digest(&self, algorithm: &str, data: &[u8]) -> Result<Vec<u8>> {
        match algorithm {
            "sha1" => Ok(sha1(data).to_vec()),
            other => Err(bad(format!("unsupported digest algorithm {other:?}"))),
        }
    }

    fn keyed_digest(&self, algorithm: &str, key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
        match algorithm {
            "hmac_sha1" => Ok(hmac_sha1(key, data).to_vec()),
            other => Err(bad(format!("unsupported keyed digest algorithm {other:?}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hx(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha1_vectors() {
        assert_eq!(
            hx(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(hx(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hx(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }

    #[test]
    fn hmac_sha1_vectors() {
        assert_eq!(
            hx(&hmac_sha1(&[0x0b; 20], b"Hi There")),
            "b617318655057264e28bc0b6fb378c8ef146be00"
        );
        assert_eq!(
            hx(&hmac_sha1(b"Jefe", b"what do ya want for nothing?")),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
    }

    #[test]
    fn digest_provider_matches_the_plain_functions() {
        let p = NdsDigestProvider;
        assert_eq!(p.digest("sha1", b"abc").unwrap(), sha1(b"abc").to_vec());
        assert_eq!(
            p.keyed_digest("hmac_sha1", b"Jefe", b"what do ya want for nothing?")
                .unwrap(),
            hmac_sha1(b"Jefe", b"what do ya want for nothing?").to_vec()
        );
        assert!(p.digest("sha256", b"abc").is_err());
        assert!(p.keyed_digest("hmac_sha256", b"k", b"abc").is_err());
    }

    #[test]
    fn lfsr_divide_is_the_remainder() {
        // M(x) mod P with P = x^16 + x^12 + x^5 + 1: XMODEM CRC of the message with the
        // last two bytes appended equals the division of the whole by P.
        let l = Lfsr {
            width: 16,
            poly: 0x1021,
            init: 0,
            lsb_first: false,
            mode: LfsrMode::Divide,
            xor_out: 0,
            nbits: None,
        };
        let msg = b"123456789";
        let mut aug = msg.to_vec();
        aug.extend_from_slice(&[0, 0]);
        // augmented by 16 zero bits, the division is the plain (augmented) CRC-16/XMODEM
        assert_eq!(l.compute(&aug, 0, 0), 0x31C3);
    }

    #[test]
    fn weighted_sum_units_agree_on_whole_words() {
        let b: Vec<u8> = (0u8..32).map(|i| i.wrapping_mul(37)).collect();
        // unit 1: Σ b[j] * (n - j)
        let n = b.len() as u64;
        let want: u64 = b
            .iter()
            .enumerate()
            .map(|(j, &x)| u64::from(x) * (n - j as u64))
            .sum();
        assert_eq!(weighted_sum(&b, 1, 7, 64), want + 7);
        assert_eq!(weighted_sum(&b, 1, 7, 16), (want + 7) & 0xffff);
        // unit 4 weighs each word by the bytes left at its start
        let w4: u64 = b
            .chunks(4)
            .enumerate()
            .map(|(k, c)| c.iter().map(|&x| u64::from(x)).sum::<u64>() * (n - 4 * k as u64))
            .sum();
        assert_eq!(weighted_sum(&b, 4, 0x13, 64), w4 + 0x13);
    }

    #[test]
    fn lookup2_changes_with_every_byte() {
        let base: Vec<u8> = (0u8..29).collect();
        let h = jenkins_lookup2(&base, 0, 0);
        for i in 0..base.len() {
            let mut m = base.clone();
            m[i] ^= 1;
            assert_ne!(jenkins_lookup2(&m, 0, 0), h, "byte {i}");
        }
        assert_ne!(jenkins_lookup2(&base, 0x9e37_79b9, 0), h);
    }

    #[test]
    fn small_kinds() {
        assert_eq!(rotl_xor(&[1, 2], 16, 1, 0), ((1 << 1) ^ 2));
        assert_eq!(stride0_sum(&[1, 0, 0, 0], 0, 9, 32).unwrap(), 2 + 1);
        assert_eq!(shift_addxor(&[], 0), u64::from(u32::MAX));
        assert_eq!(fletcher_ones(&[]), 0xffff_ffff);
        assert_eq!(fletcher_ones(&[0xff, 0xff]), 0xffff_ffff);
        assert_eq!(shift_add_xorfold(&[0], 5, 1, 0, true), 1 ^ 1);
        assert_eq!(xor_weighted_sum(&[1, 1], 0, 1, 0, false, 32), 1);
    }

    #[test]
    fn conditions() {
        let d = [0x5A, 0x00, 0x34, 0x12, 0xff, 0xff];
        let c = |v: serde_json::Value| Cond::parse(&v, true).unwrap().eval(&d).unwrap();
        assert!(c(serde_json::json!({"offset": 0, "equals": 0x5a})));
        assert!(!c(serde_json::json!({"offset": 1, "nonzero": true})));
        assert!(c(
            serde_json::json!({"offset": 2, "width": 2, "equals": 0x1234})
        ));
        assert!(c(
            serde_json::json!({"offset": 2, "width": 2, "mask": 4, "nonzero": true})
        ));
        assert!(c(
            serde_json::json!({"offset": 4, "width": 2, "signed": true, "less_than": 0})
        ));
        assert!(c(serde_json::json!({"offset": 0, "equals_hex": "5a00"})));
        assert!(c(
            serde_json::json!({"offset": 4, "not_equals_hex": "0000"})
        ));
        assert!(c(
            serde_json::json!({"any": [{"offset": 1, "nonzero": true}, {"offset": 0, "nonzero": true}]})
        ));
        assert!(!c(
            serde_json::json!({"not": {"offset": 0, "nonzero": true}})
        ));
        assert!(
            Cond::parse(&serde_json::json!({"offset": 9, "nonzero": true}), true)
                .unwrap()
                .eval(&d)
                .is_err()
        );
    }
}
