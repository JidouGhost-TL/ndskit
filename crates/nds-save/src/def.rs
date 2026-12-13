//! Declarative save definitions (`ndskit.save-def/1`): one generic engine for every
//! program's layout.
//!
//! A definition is a data file with two parts:
//!
//! - **`constraints`** — the cross-kit save-constraint document (`schema_version` `"1.0"`,
//!   the shape GameTL's `save-constraint-schema.json` fixes and its `validate_constraints.py`
//!   / `gametl.saves audit` check): `media` (kind, exact byte size, wrong-media guards),
//!   `slots` (primary / backup / mirror copies), `checksums` (algorithm, covered ranges,
//!   stored field), typed `fields` with value `constraints` (min / max / allowed values /
//!   bit mask), certainty tiers and evidence. Offsets are absolute in the device image.
//! - **kit extensions** — `checksum_impl` (exact parameters of a checksum when the
//!   schema's algorithm id needs them: summing unit, seed, final XOR, complement,
//!   ones'-complement fold, CRC polynomial; the kinds and per-checksum rules of
//!   [`crate::def_ext`]: bit-serial LFSR CRCs, weighted sums, lookup2, SHA-1 / HMAC-SHA1,
//!   stride-0 sums, conditions that put a checksum in force, any-of copy groups,
//!   newest-copy counters, length fields, pointers and repeats), and an optional `container`: a
//!   [`FieldMap`](crate::FieldMap) whose family codec relocates units (journals,
//!   directories, copy pairs) and owns their structural checks.
//!
//! ```json
//! {
//!   "schema": "ndskit.save-def/1",
//!   "constraints": { "schema_version": "1.0", "platform": "nds", "title_key": "...",
//!                    "media": {...}, "slots": [...], "checksums": [...], "fields": [...] },
//!   "checksum_impl": { "<checksum id>": {"kind": "fold", "unit": 2, "bits": 16, "op": "sum",
//!                                         "fold": "ones", "post": "complement"} },
//!   "container": { "family": "...", "device": {...}, "layout": {...}, "fields": [...] },
//!   "binding": { "natural_save_sha256": "..." }
//! }
//! ```
//!
//! A bare constraints document (no wrapper) is a definition with no extensions, so a
//! pipeline's `constraints.json` loads directly.
//!
//! The engine ([`SaveDef`]) evaluates guards (the implicit wrong-size guard, magic /
//! version / header-flag bytes, mirror-slot equality, the device class implied by the
//! size), every declared checksum, every field's value constraints and the container's
//! own report; reads and writes fields (writes respect value constraints unless forced);
//! recomputes checksums; and synthesizes edited saves that must re-verify.
#[allow(unused_imports)]
use crate::prelude::*;

use alloc::collections::BTreeMap;
use core::ops::Range;

use formatkit_core::checksum::{FoldChecksum, FoldOp, FoldUnit};
use formatkit_core::{Crc16Params, Crc32Params, Crc8Params, Endian, Error, Result};
use serde_json::{json, Value as Json};

use crate::def_ext::{self as ext, CheckRules, Lfsr};
use crate::field::{hex, json_usize, unhex};
use crate::map::FieldMap;
use crate::{device_classes, FieldId, SaveFormat, Value};

/// The schema tag of a wrapped definition.
pub const SCHEMA: &str = "ndskit.save-def/1";
/// The constraint-document version this engine reads.
pub const CONSTRAINTS_VERSION: &str = "1.0";

/// Media kinds of the constraint schema.
pub const MEDIA_KINDS: [&str; 6] = ["sram", "flash", "eeprom", "memcard", "file", "other"];
/// Checksum algorithm ids of the constraint schema.
pub const ALGORITHMS: [&str; 22] = [
    "sum8",
    "sum16",
    "sum32",
    "twos_comp8",
    "twos_comp16",
    "twos_comp32",
    "xor8",
    "xor16",
    "xor32",
    "crc8",
    "crc16_ccitt",
    "crc16_ibm",
    "crc16_xmodem",
    "crc32_ieee",
    "fletcher16",
    "fletcher32",
    "adler32",
    "md5",
    "sha1",
    "sha256",
    "hmac_sha1",
    "custom_decomp",
];

fn bad(msg: impl Into<String>) -> Error {
    Error::Malformed(msg.into())
}

fn req_str<'a>(v: &'a Json, key: &str, what: &str) -> Result<&'a str> {
    v.get(key)
        .and_then(Json::as_str)
        .ok_or_else(|| bad(format!("{what}: missing {key}")))
}

fn req_usize(v: &Json, key: &str, what: &str) -> Result<usize> {
    json_usize(v.get(key)).ok_or_else(|| bad(format!("{what}: bad or missing {key}")))
}

fn opt_u64(v: &Json, key: &str) -> Option<u64> {
    match v.get(key)? {
        Json::Number(n) => n.as_u64().or_else(|| n.as_i64().map(|i| i as u64)),
        Json::String(s) => crate::field::parse_uint(s).ok(),
        _ => None,
    }
}

fn opt_i64(v: &Json, key: &str) -> Option<i64> {
    match v.get(key)? {
        Json::Number(n) => n.as_i64(),
        Json::String(s) => crate::field::parse_uint(s).ok().map(|u| u as i64),
        _ => None,
    }
}

fn little(v: &Json, key: &str, default: bool) -> bool {
    match v.get(key).and_then(Json::as_str) {
        Some("big") => false,
        Some("little") => true,
        _ => default,
    }
}

// ---- model ------------------------------------------------------------------------------------

/// One wrong-media / wrong-size guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guard {
    /// `magic`, `version`, `size_check`, `mirror_match` or `header_flag`.
    pub kind: String,
    pub offset: Option<usize>,
    pub expected: Option<Vec<u8>>,
    pub description: String,
}

/// One slot (record copy) of the image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub id: String,
    pub offset: usize,
    pub length: usize,
    /// `primary`, `backup`, `global`, `settings` or `replay`.
    pub role: String,
    pub mirror_of: Option<String>,
}

/// How a checksum is computed, in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Impl {
    /// Fold over `unit`-byte words (sum or xor) masked to `bits`, then an optional
    /// ones'-complement end-around fold, negation or complement.
    Fold {
        unit: usize,
        big: bool,
        xor: bool,
        bits: u8,
        seed: u64,
        ones_fold: bool,
        post: Post,
    },
    Crc16 {
        poly: u16,
        init: u16,
        xor_out: u16,
        reflected: bool,
    },
    Crc32 {
        poly: u32,
        init: u32,
        xor_out: u32,
        reflected: bool,
    },
    Crc8 {
        poly: u8,
        init: u8,
    },
    Fletcher16,
    Fletcher32,
    Adler32,
    /// Owned by the container family codec (checked by its report, recomputed by its fix).
    Container,
    /// Bit-serial, non-augmented CRC register (see [`crate::def_ext`]).
    Lfsr(Lfsr),
    /// Position-weighted byte sum.
    WeightedSum {
        unit: usize,
        seed: u64,
        bits: u8,
    },
    /// Keyed position-weighted sum.
    XorWeightedSum {
        key: u32,
        step: u32,
        bias: i64,
        signed: bool,
        bits: u8,
    },
    /// Jenkins lookup2 `hash()`.
    Lookup2 {
        golden: u32,
        initval: u32,
    },
    /// SHA-1 digest (stored as raw bytes).
    Sha1,
    /// HMAC-SHA1 digest under `key` (stored as raw bytes).
    HmacSha1 {
        key: Vec<u8>,
    },
    /// The value at the covered start, counted `len` (a stored field) times by a stride-0 loop.
    Stride0Sum {
        len_from: ext::FieldRef,
        bits: u8,
    },
    /// `c = rotl(c, rotate) ^ byte`.
    RotlXor {
        bits: u8,
        rotate: u8,
        seed: u64,
    },
    /// Shift-add with a 64-to-32 XOR fold, optionally `^ len`.
    ShiftAddXorFold {
        shift: u8,
        add: u32,
        seed: u32,
        xor_len: bool,
    },
    /// `!(Σ (v + add) ^ ⊕ v)` with `v = byte << (i mod 4)`.
    ShiftAddXor {
        add: u32,
    },
    /// Fletcher-32 seeded `0xffff` with end-around carry.
    FletcherOnes,
}

impl Impl {
    /// Width of a digest the kind produces (raw bytes), or `None` for an integer value.
    pub fn digest_len(&self) -> Option<usize> {
        match self {
            Impl::Sha1 | Impl::HmacSha1 { .. } => Some(20),
            _ => None,
        }
    }
}

/// The final step of a fold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Post {
    None,
    /// Two's complement (`-s`).
    Negate,
    /// One's complement (`!s`).
    Complement,
}

/// One declared checksum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checksum {
    pub id: String,
    pub algorithm: String,
    pub imp: Impl,
    pub covered: Vec<Range<usize>>,
    pub stored_offset: usize,
    pub stored_width: usize,
    pub little: bool,
    pub final_xor: u64,
    pub certainty: String,
    /// When the checksum is in force and how its copies are accepted (kit extension).
    pub rules: CheckRules,
}

/// Field encodings of the constraint schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    U8,
    U16,
    U32,
    I8,
    I16,
    I32,
    Bcd,
    Bitfield,
    Ascii,
    ShiftJis,
    Bytes,
}

impl Encoding {
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "u8" => Self::U8,
            "u16" => Self::U16,
            "u32" => Self::U32,
            "i8" => Self::I8,
            "i16" => Self::I16,
            "i32" => Self::I32,
            "bcd" => Self::Bcd,
            "bitfield" => Self::Bitfield,
            "ascii" => Self::Ascii,
            "shift_jis" => Self::ShiftJis,
            "bytes" => Self::Bytes,
            _ => return Err(bad(format!("unknown encoding {s:?}"))),
        })
    }

    fn fixed_width(self) -> Option<usize> {
        match self {
            Self::U8 | Self::I8 => Some(1),
            Self::U16 | Self::I16 => Some(2),
            Self::U32 | Self::I32 => Some(4),
            _ => None,
        }
    }

    fn signed(self) -> bool {
        matches!(self, Self::I8 | Self::I16 | Self::I32)
    }

    fn integer(self) -> bool {
        !matches!(self, Self::Ascii | Self::ShiftJis | Self::Bytes)
    }
}

/// Value rules a reader enforces on one field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules {
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub allowed: Option<Vec<i64>>,
    pub invariant: Option<String>,
}

/// One declared field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub slot_id: Option<String>,
    pub offset: usize,
    pub width: usize,
    pub encoding: Encoding,
    pub little: bool,
    pub bit_mask: Option<u64>,
    pub rules: Rules,
    pub unlock_candidate: bool,
    pub certainty: String,
}

impl Field {
    /// Absolute bytes the field occupies.
    pub fn range(&self) -> Range<usize> {
        self.offset..self.offset + self.width
    }
}

/// A loaded definition.
pub struct SaveDef {
    pub title_key: String,
    pub platform: String,
    pub media_kind: String,
    pub byte_size: usize,
    pub guards: Vec<Guard>,
    pub slots: Vec<Slot>,
    pub checksums: Vec<Checksum>,
    pub fields: Vec<Field>,
    pub open_questions: Vec<String>,
    /// The container family codec, if the definition carries one.
    pub container: Option<Box<dyn SaveFormat>>,
    /// The container map as given (for re-serialisation).
    pub container_map: Option<FieldMap>,
    /// The constraint document exactly as given.
    pub constraints: Json,
    pub binding: Json,
    pub checksum_impl: Json,
}

impl core::fmt::Debug for SaveDef {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SaveDef")
            .field("title_key", &self.title_key)
            .field("byte_size", &self.byte_size)
            .field("checksums", &self.checksums.len())
            .field("fields", &self.fields.len())
            .field(
                "container",
                &self.container.as_ref().map(|c| c.family().name()),
            )
            .finish()
    }
}

// ---- parsing ----------------------------------------------------------------------------------

fn parse_impl(algorithm: &str, decl: &Json, ext: Option<&Json>) -> Result<Impl> {
    let init = opt_u64(decl, "init_value");
    let bits_of = |e: &Json, default: usize| -> Result<u8> {
        let b = json_usize(e.get("bits")).unwrap_or(default);
        if !(1..=64).contains(&b) {
            return Err(bad(format!("checksum_impl: bits {b}")));
        }
        Ok(b as u8)
    };
    // an entry with only rules (no kind) keeps the algorithm's own computation
    if let Some(e) = ext.filter(|e| e.get("kind").is_some()) {
        let kind = req_str(e, "kind", "checksum_impl")?;
        return Ok(match kind {
            "lfsr" => Impl::Lfsr(Lfsr::parse(e)?),
            "weighted_sum" => {
                let unit = json_usize(e.get("unit")).unwrap_or(1);
                if unit != 1 && unit != 4 {
                    return Err(bad(format!("weighted_sum unit {unit}")));
                }
                Impl::WeightedSum {
                    unit,
                    seed: opt_u64(e, "seed").or(init).unwrap_or(0),
                    bits: bits_of(e, 16)?,
                }
            }
            "xor_weighted_sum" => Impl::XorWeightedSum {
                key: opt_u64(e, "key").ok_or_else(|| bad("xor_weighted_sum needs key"))? as u32,
                step: opt_u64(e, "step").ok_or_else(|| bad("xor_weighted_sum needs step"))? as u32,
                bias: e.get("bias").and_then(Json::as_i64).unwrap_or(0),
                signed: e
                    .get("signed_bytes")
                    .and_then(Json::as_bool)
                    .unwrap_or(false),
                bits: bits_of(e, 32)?,
            },
            "jenkins_lookup2" => Impl::Lookup2 {
                golden: opt_u64(e, "golden").unwrap_or(0x9e37_79b9) as u32,
                initval: opt_u64(e, "initval").or(init).unwrap_or(0) as u32,
            },
            "sha1" => Impl::Sha1,
            "hmac_sha1" => Impl::HmacSha1 {
                key: unhex(req_str(e, "key_hex", "hmac_sha1")?)?,
            },
            "stride0_sum" => Impl::Stride0Sum {
                len_from: ext::FieldRef::parse_pub(
                    e.get("len_from")
                        .ok_or_else(|| bad("stride0_sum needs len_from"))?,
                    "len_from",
                )?,
                bits: bits_of(e, 32)?,
            },
            "rotl_xor" => {
                let bits = bits_of(e, 16)?;
                Impl::RotlXor {
                    bits,
                    rotate: (json_usize(e.get("rotate")).unwrap_or(1) % usize::from(bits)) as u8,
                    seed: opt_u64(e, "seed").or(init).unwrap_or(0),
                }
            }
            "shift_add_xorfold" => Impl::ShiftAddXorFold {
                shift: json_usize(e.get("shift")).unwrap_or(5).min(32) as u8,
                add: opt_u64(e, "add").unwrap_or(1) as u32,
                seed: opt_u64(e, "seed").or(init).unwrap_or(0) as u32,
                xor_len: e.get("xor_len").and_then(Json::as_bool).unwrap_or(true),
            },
            "shift_addxor" => Impl::ShiftAddXor {
                add: opt_u64(e, "add").unwrap_or(0) as u32,
            },
            "fletcher_ones" => Impl::FletcherOnes,
            "fold" => {
                let unit = json_usize(e.get("unit")).unwrap_or(1);
                if ![1, 2, 4].contains(&unit) {
                    return Err(bad(format!("checksum_impl: fold unit {unit}")));
                }
                let bits = json_usize(e.get("bits")).unwrap_or(unit * 8);
                if !(1..=64).contains(&bits) {
                    return Err(bad(format!("checksum_impl: fold bits {bits}")));
                }
                Impl::Fold {
                    unit,
                    big: e.get("endianness").and_then(Json::as_str) == Some("big"),
                    xor: e.get("op").and_then(Json::as_str) == Some("xor"),
                    bits: bits as u8,
                    seed: opt_u64(e, "seed").or(init).unwrap_or(0),
                    ones_fold: e.get("fold").and_then(Json::as_str) == Some("ones"),
                    post: match e.get("post").and_then(Json::as_str) {
                        Some("negate") => Post::Negate,
                        Some("complement") => Post::Complement,
                        None | Some("none") => Post::None,
                        Some(p) => return Err(bad(format!("checksum_impl: post {p:?}"))),
                    },
                }
            }
            "crc16" => Impl::Crc16 {
                poly: opt_u64(e, "poly").ok_or_else(|| bad("crc16 needs poly"))? as u16,
                init: opt_u64(e, "init").or(init).unwrap_or(0) as u16,
                xor_out: opt_u64(e, "xor_out").unwrap_or(0) as u16,
                reflected: e.get("reflected").and_then(Json::as_bool).unwrap_or(false),
            },
            "crc32" => Impl::Crc32 {
                poly: opt_u64(e, "poly").ok_or_else(|| bad("crc32 needs poly"))? as u32,
                init: opt_u64(e, "init").or(init).unwrap_or(0xFFFF_FFFF) as u32,
                xor_out: opt_u64(e, "xor_out").unwrap_or(0xFFFF_FFFF) as u32,
                reflected: e.get("reflected").and_then(Json::as_bool).unwrap_or(true),
            },
            "container" => Impl::Container,
            other => return Err(bad(format!("checksum_impl: unknown kind {other:?}"))),
        });
    }
    let fold = |unit: usize, bits: u8, xor: bool, post: Post| Impl::Fold {
        unit,
        big: false,
        xor,
        bits,
        seed: init.unwrap_or(0),
        ones_fold: false,
        post,
    };
    Ok(match algorithm {
        "sum8" => fold(1, 8, false, Post::None),
        "sum16" => fold(1, 16, false, Post::None),
        "sum32" => fold(1, 32, false, Post::None),
        "twos_comp8" => fold(1, 8, false, Post::Negate),
        "twos_comp16" => fold(1, 16, false, Post::Negate),
        "twos_comp32" => fold(1, 32, false, Post::Negate),
        "xor8" => fold(1, 8, true, Post::None),
        "xor16" => fold(2, 16, true, Post::None),
        "xor32" => fold(4, 32, true, Post::None),
        "crc8" => Impl::Crc8 {
            poly: 0x07,
            init: init.unwrap_or(0) as u8,
        },
        "crc16_ccitt" => Impl::Crc16 {
            poly: 0x1021,
            init: init.unwrap_or(0xFFFF) as u16,
            xor_out: 0,
            reflected: false,
        },
        "crc16_xmodem" => Impl::Crc16 {
            poly: 0x1021,
            init: init.unwrap_or(0) as u16,
            xor_out: 0,
            reflected: false,
        },
        "crc16_ibm" => Impl::Crc16 {
            poly: 0x8005,
            init: init.unwrap_or(0) as u16,
            xor_out: 0,
            reflected: true,
        },
        "crc32_ieee" => Impl::Crc32 {
            poly: 0x04C1_1DB7,
            init: init.unwrap_or(0xFFFF_FFFF) as u32,
            xor_out: 0xFFFF_FFFF,
            reflected: true,
        },
        "fletcher16" => Impl::Fletcher16,
        "fletcher32" => Impl::Fletcher32,
        "adler32" => Impl::Adler32,
        "sha1" => Impl::Sha1,
        "hmac_sha1" => {
            return Err(bad(
                "hmac_sha1 checksum needs a checksum_impl entry with its key_hex",
            ))
        }
        "custom_decomp" => {
            return Err(bad(
                "custom_decomp checksum needs a checksum_impl entry (its exact parameters)",
            ))
        }
        other => {
            return Err(bad(format!(
                "checksum algorithm {other:?} is not implemented"
            )))
        }
    })
}

impl SaveDef {
    pub fn from_json_str(text: &str) -> Result<Self> {
        let v: Json =
            serde_json::from_str(text).map_err(|e| bad(format!("save definition: {e}")))?;
        Self::from_json(&v)
    }

    /// Load a wrapped definition or a bare constraint document.
    pub fn from_json(v: &Json) -> Result<Self> {
        let (constraints, ext, container, binding) = match v.get("schema").and_then(Json::as_str) {
            Some(SCHEMA) => (
                v.get("constraints")
                    .cloned()
                    .ok_or_else(|| bad("save definition without constraints"))?,
                v.get("checksum_impl").cloned().unwrap_or(Json::Null),
                v.get("container").cloned(),
                v.get("binding").cloned().unwrap_or(Json::Null),
            ),
            Some(other) => {
                return Err(bad(format!(
                    "save definition schema {other:?}, expected {SCHEMA:?}"
                )))
            }
            None => (v.clone(), Json::Null, None, Json::Null),
        };
        let c = &constraints;
        match c.get("schema_version").and_then(Json::as_str) {
            Some(CONSTRAINTS_VERSION) => {}
            other => {
                return Err(bad(format!(
                    "constraints schema_version {other:?}, expected {CONSTRAINTS_VERSION:?}"
                )))
            }
        }
        let media = c
            .get("media")
            .ok_or_else(|| bad("constraints: missing media"))?;
        let media_kind = req_str(media, "kind", "media")?.to_string();
        if !MEDIA_KINDS.contains(&media_kind.as_str()) {
            return Err(bad(format!("media kind {media_kind:?}")));
        }
        let byte_size = req_usize(media, "byte_size", "media")?;
        let default_little = media.get("endianness").and_then(Json::as_str) != Some("big");
        let mut guards = Vec::new();
        for g in media
            .get("wrong_media_guards")
            .and_then(Json::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            guards.push(Guard {
                kind: req_str(g, "kind", "guard")?.to_string(),
                offset: json_usize(g.get("offset")),
                expected: g
                    .get("expected_hex")
                    .and_then(Json::as_str)
                    .map(unhex)
                    .transpose()?,
                description: g
                    .get("description")
                    .and_then(Json::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
        }
        let mut slots = Vec::new();
        for s in c
            .get("slots")
            .and_then(Json::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let slot = Slot {
                id: req_str(s, "slot_id", "slot")?.to_string(),
                offset: req_usize(s, "offset", "slot")?,
                length: req_usize(s, "length", "slot")?,
                role: req_str(s, "role", "slot")?.to_string(),
                mirror_of: s
                    .get("mirror_of")
                    .and_then(Json::as_str)
                    .map(str::to_string),
            };
            let slot_end = slot
                .offset
                .checked_add(slot.length)
                .ok_or_else(|| bad(format!("slot {}: offset + length overflows", slot.id)))?;
            if slot_end > byte_size {
                return Err(bad(format!("slot {} exceeds the media size", slot.id)));
            }
            slots.push(slot);
        }
        for s in &slots {
            if let Some(m) = &s.mirror_of {
                let Some(t) = slots.iter().find(|t| &t.id == m) else {
                    return Err(bad(format!("slot {} mirrors unknown slot {m:?}", s.id)));
                };
                if t.length != s.length {
                    return Err(bad(format!(
                        "slot {} mirrors {m} with another length",
                        s.id
                    )));
                }
            }
        }
        let mut checksums = Vec::new();
        for k in c
            .get("checksums")
            .and_then(Json::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let id = req_str(k, "id", "checksum")?.to_string();
            let algorithm = req_str(k, "algorithm", "checksum")?.to_string();
            if !ALGORITHMS.contains(&algorithm.as_str()) {
                return Err(bad(format!("checksum {id}: algorithm {algorithm:?}")));
            }
            let entry = ext.get(&id);
            ext::deny_unknown_entry_keys(entry)?;
            let imp = parse_impl(&algorithm, k, entry)?;
            let ck_little = little(k, "endianness", default_little);
            let rules = CheckRules::parse(entry, default_little)?;
            let mut covered = Vec::new();
            for r in k
                .get("covered_ranges")
                .and_then(Json::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                let (s, e) = (
                    req_usize(r, "start", "range")?,
                    req_usize(r, "end", "range")?,
                );
                if s >= e || e > byte_size {
                    return Err(bad(format!("checksum {id}: covered range {s}..{e}")));
                }
                covered.push(s..e);
            }
            if covered.is_empty() {
                return Err(bad(format!("checksum {id}: no covered range")));
            }
            let stored_width = req_usize(k, "stored_width", "checksum")?;
            let stored_offset = req_usize(k, "stored_offset", "checksum")?;
            let max_width = imp.digest_len().map_or(8, |_| 32);
            let stored_end = stored_offset.checked_add(stored_width);
            if stored_end.is_none_or(|end| end > byte_size)
                || stored_width == 0
                || stored_width > max_width
                || imp.digest_len().is_some_and(|d| stored_width < d)
            {
                return Err(bad(format!("checksum {id}: stored field")));
            }
            if rules.stored_bit != 0 && !matches!(imp, Impl::Lfsr(_)) {
                return Err(bad(format!("checksum {id}: stored_bit needs an lfsr kind")));
            }
            let base = Checksum {
                id: id.clone(),
                algorithm,
                imp,
                covered,
                stored_offset,
                stored_width,
                little: ck_little,
                final_xor: opt_u64(k, "final_xor").unwrap_or(0),
                certainty: k
                    .get("certainty")
                    .and_then(Json::as_str)
                    .unwrap_or("plausible")
                    .to_string(),
                rules,
            };
            match ext::parse_repeat(entry)? {
                None => checksums.push(base),
                Some((count, stride)) => {
                    for i in 0..count {
                        let by = i.checked_mul(stride).ok_or_else(|| {
                            bad(format!("checksum {id}: repeat offset overflows"))
                        })?;
                        let mut c = base.clone();
                        c.id = format!("{id}[{i}]");
                        c.covered = base
                            .covered
                            .iter()
                            .map(|r| {
                                let start = r.start.checked_add(by).ok_or_else(|| {
                                    bad(format!(
                                        "checksum {id}: repeat covered range overflows"
                                    ))
                                })?;
                                let end = r.end.checked_add(by).ok_or_else(|| {
                                    bad(format!(
                                        "checksum {id}: repeat covered range overflows"
                                    ))
                                })?;
                                Ok(start..end)
                            })
                            .collect::<Result<_>>()?;
                        c.stored_offset = c.stored_offset.checked_add(by).ok_or_else(|| {
                            bad(format!("checksum {id}: repeat stored offset overflows"))
                        })?;
                        c.rules = base.rules.shifted(by, i)?;
                        let copy_end = c.stored_offset.checked_add(c.stored_width);
                        if copy_end.is_none_or(|end| end > byte_size)
                            || c.covered.iter().any(|r| r.end > byte_size)
                        {
                            return Err(bad(format!(
                                "checksum {id}: copy {i} of the repeat exceeds the media size"
                            )));
                        }
                        checksums.push(c);
                    }
                }
            }
        }
        let mut fields = Vec::new();
        for f in c
            .get("fields")
            .and_then(Json::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let name = req_str(f, "name", "field")?.to_string();
            let encoding = Encoding::parse(req_str(f, "encoding", "field")?)?;
            let width = req_usize(f, "width", "field")?;
            if let Some(w) = encoding.fixed_width() {
                if w != width {
                    return Err(bad(format!("field {name}: width {width} for {encoding:?}")));
                }
            }
            if encoding.integer() && width > 8 {
                return Err(bad(format!("field {name}: integer wider than 8 bytes")));
            }
            let offset = req_usize(f, "offset", "field")?;
            let field_end = offset
                .checked_add(width)
                .ok_or_else(|| bad(format!("field {name}: offset + width overflows")))?;
            if field_end > byte_size {
                return Err(bad(format!("field {name} exceeds the media size")));
            }
            let r = f.get("constraints").cloned().unwrap_or(Json::Null);
            let rules = Rules {
                min: opt_i64(&r, "min"),
                max: opt_i64(&r, "max"),
                allowed: r
                    .get("allowed_values")
                    .and_then(Json::as_array)
                    .map(|a| a.iter().filter_map(Json::as_i64).collect()),
                invariant: r
                    .get("invariant_expr")
                    .and_then(Json::as_str)
                    .map(str::to_string),
            };
            if let (Some(a), Some(b)) = (rules.min, rules.max) {
                if a > b {
                    return Err(bad(format!("field {name}: min > max")));
                }
            }
            if fields.iter().any(|g: &Field| g.name == name) {
                return Err(bad(format!("duplicate field {name:?}")));
            }
            fields.push(Field {
                name,
                slot_id: f.get("slot_id").and_then(Json::as_str).map(str::to_string),
                offset,
                width,
                encoding,
                little: little(f, "endianness", default_little),
                bit_mask: opt_u64(f, "bit_mask"),
                rules,
                unlock_candidate: f
                    .get("unlock_candidate")
                    .and_then(Json::as_bool)
                    .unwrap_or(false),
                certainty: f
                    .get("certainty")
                    .and_then(Json::as_str)
                    .unwrap_or("plausible")
                    .to_string(),
            });
        }
        let (container, container_map) = match container {
            Some(m) => {
                let mut m = m;
                if m.get("schema").is_none() {
                    m["schema"] = json!(crate::map::SCHEMA);
                }
                let map = FieldMap::from_json(&m)?;
                if let Some(b) = map.device_bytes {
                    if b != byte_size {
                        return Err(bad("container device size differs from media.byte_size"));
                    }
                }
                (Some(map.open()?), Some(map))
            }
            None => (None, None),
        };
        if container.is_none() && checksums.iter().any(|k| k.imp == Impl::Container) {
            return Err(bad("a container checksum needs a container"));
        }
        Ok(Self {
            title_key: req_str(c, "title_key", "constraints")?.to_string(),
            platform: req_str(c, "platform", "constraints")?.to_string(),
            media_kind,
            byte_size,
            guards,
            slots,
            checksums,
            fields,
            open_questions: c
                .get("open_questions")
                .and_then(Json::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Json::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            container,
            container_map,
            constraints,
            binding,
            checksum_impl: ext,
        })
    }

    /// The wrapped definition as JSON.
    pub fn to_json(&self) -> Json {
        let mut v = json!({"schema": SCHEMA, "constraints": self.constraints});
        if !self.checksum_impl.is_null() {
            v["checksum_impl"] = self.checksum_impl.clone();
        }
        if let Some(m) = &self.container_map {
            v["container"] = m.to_json();
        }
        if !self.binding.is_null() {
            v["binding"] = self.binding.clone();
        }
        v
    }
}

impl Impl {
    /// The checksum value of `bytes` (before the declared final XOR). Digest kinds return
    /// an error here (see [`Impl::digest`]); [`Impl::Stride0Sum`] needs the whole image.
    pub fn compute(&self, bytes: &[u8]) -> Result<u64> {
        Ok(match *self {
            Impl::Lfsr(l) => l.compute(bytes, 0, 0),
            Impl::WeightedSum { unit, seed, bits } => {
                ext::weighted_sum(bytes, unit, seed, u32::from(bits))
            }
            Impl::XorWeightedSum {
                key,
                step,
                bias,
                signed,
                bits,
            } => ext::xor_weighted_sum(bytes, key, step, bias, signed, u32::from(bits)),
            Impl::Lookup2 { golden, initval } => {
                u64::from(ext::jenkins_lookup2(bytes, golden, initval))
            }
            Impl::RotlXor { bits, rotate, seed } => {
                ext::rotl_xor(bytes, u32::from(bits), u32::from(rotate), seed)
            }
            Impl::ShiftAddXorFold {
                shift,
                add,
                seed,
                xor_len,
            } => ext::shift_add_xorfold(bytes, u32::from(shift), add, seed, xor_len),
            Impl::ShiftAddXor { add } => ext::shift_addxor(bytes, add),
            Impl::FletcherOnes => ext::fletcher_ones(bytes),
            Impl::Sha1 | Impl::HmacSha1 { .. } => {
                return Err(bad("digest checksums are compared as bytes"))
            }
            Impl::Stride0Sum { .. } => {
                return Err(bad("stride0_sum reads its length from the image"))
            }
            Impl::Fold {
                unit,
                big,
                xor,
                bits,
                seed,
                ones_fold,
                post,
            } => {
                let e = if big { Endian::Big } else { Endian::Little };
                let fu = match unit {
                    1 => FoldUnit::Byte,
                    2 => FoldUnit::U16(e),
                    _ => FoldUnit::U32(e),
                };
                let mask = if bits >= 64 {
                    u64::MAX
                } else {
                    (1u64 << bits) - 1
                };
                let mut v = if ones_fold {
                    // end-around-carry sum: accumulate wide, then fold the carries back in
                    let wide = FoldChecksum::new(fu, FoldOp::Sum, 64).with_seed(seed);
                    let mut s = wide.compute(bytes)?;
                    while s > mask {
                        s = (s & mask) + (s >> bits);
                    }
                    s
                } else {
                    FoldChecksum::new(fu, if xor { FoldOp::Xor } else { FoldOp::Sum }, bits)
                        .with_seed(seed & mask)
                        .compute(bytes)?
                };
                v = match post {
                    Post::None => v,
                    Post::Negate => v.wrapping_neg() & mask,
                    Post::Complement => !v & mask,
                };
                v
            }
            Impl::Crc16 {
                poly,
                init,
                xor_out,
                reflected,
            } => {
                let poly = if reflected { poly.reverse_bits() } else { poly };
                u64::from(
                    Crc16Params {
                        polynomial: poly,
                        seed: init,
                        xor_out,
                        reflected,
                        swap_bytes: false,
                    }
                    .compute(bytes),
                )
            }
            Impl::Crc32 {
                poly,
                init,
                xor_out,
                reflected,
            } => {
                let poly = if reflected { poly.reverse_bits() } else { poly };
                u64::from(
                    Crc32Params {
                        polynomial: poly,
                        seed: init,
                        xor_out,
                        reflected,
                        swap_bytes: false,
                    }
                    .compute(bytes),
                )
            }
            Impl::Crc8 { poly, init } => u64::from(
                Crc8Params {
                    polynomial: poly,
                    seed: init,
                    xor_out: 0,
                    reflected: false,
                }
                .compute(bytes),
            ),
            Impl::Fletcher16 => u64::from(formatkit_core::checksum::fletcher16(bytes)),
            Impl::Fletcher32 => u64::from(formatkit_core::checksum::fletcher32(bytes, Endian::Little)),
            Impl::Adler32 => u64::from(formatkit_core::checksum::adler32(bytes)),
            Impl::Container => return Err(bad("container checksums are computed by the family")),
        })
    }

    /// The digest of `bytes` for a digest kind.
    pub fn digest(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        match self {
            Impl::Sha1 => Some(ext::sha1(bytes).to_vec()),
            Impl::HmacSha1 { key } => Some(ext::hmac_sha1(key, bytes).to_vec()),
            _ => None,
        }
    }
}

fn read_uint(data: &[u8], at: usize, width: usize, little: bool) -> Result<u64> {
    let b = formatkit_core::bytes_at(data, at, width)?;
    Ok(if little {
        b.iter().rev().fold(0u64, |a, &x| (a << 8) | u64::from(x))
    } else {
        b.iter().fold(0u64, |a, &x| (a << 8) | u64::from(x))
    })
}

fn write_uint(data: &mut [u8], at: usize, width: usize, little: bool, v: u64) -> Result<()> {
    let b = formatkit_core::bytes_at_mut(data, at, width)?;
    for i in 0..width {
        let byte = ((v >> (8 * i)) & 0xFF) as u8;
        if little {
            b[i] = byte;
        } else {
            b[width - 1 - i] = byte;
        }
    }
    Ok(())
}

/// What one checksum reads on an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Whether the checksum is in force (its `active_if` holds).
    pub active: bool,
    /// Stored bytes (an integer value: its little-endian bytes).
    pub stored: Vec<u8>,
    /// The bytes the covered data calls for.
    pub expected: Vec<u8>,
    /// A computed value the loader refuses (`reject_computed`).
    pub rejected: bool,
}

impl Outcome {
    /// In force and matching (and not a refused value).
    pub fn ok(&self) -> bool {
        self.stored == self.expected && !self.rejected
    }
}

fn hexs(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Checksum {
    fn mask(&self) -> u64 {
        if self.stored_width >= 8 {
            u64::MAX
        } else {
            (1u64 << (8 * self.stored_width)) - 1
        }
    }

    /// Covered bytes, concatenated in declaration order, with the stored field read as zero.
    fn covered_bytes(
        &self,
        data: &[u8],
        covered: &[Range<usize>],
        stored: Range<usize>,
    ) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        for r in covered {
            let b = formatkit_core::bytes_at(data, r.start, r.end - r.start)?;
            for (i, &x) in b.iter().enumerate() {
                out.push(if stored.contains(&(r.start + i)) {
                    0
                } else {
                    x
                });
            }
        }
        Ok(out)
    }

    /// Bit positions of a value stored `stored_bit` bits into a packed stream.
    fn stored_bits(&self, at: usize) -> (usize, u8, bool) {
        let lsb = match &self.imp {
            Impl::Lfsr(l) => l.lsb_first,
            _ => true,
        };
        (at, self.rules.stored_bit, lsb)
    }

    fn read_stored(&self, data: &[u8], at: usize) -> Result<u64> {
        if self.rules.stored_bit == 0 {
            return read_uint(data, at, self.stored_width, self.little);
        }
        let (at, sb, lsb) = self.stored_bits(at);
        let nbits = 8 * self.stored_width;
        let b = formatkit_core::bytes_at(data, at, self.stored_width + 1)?;
        let mut v = 0u64;
        for k in 0..nbits {
            let pos = usize::from(sb) + k;
            let (byte, bit) = (b[pos / 8], pos % 8);
            let x = if lsb {
                (byte >> bit) & 1
            } else {
                (byte >> (7 - bit)) & 1
            };
            // the value's own bits go into the stream least significant first
            v |= u64::from(x) << k;
        }
        Ok(v)
    }

    fn write_stored(&self, data: &mut [u8], at: usize, v: u64) -> Result<()> {
        if self.rules.stored_bit == 0 {
            return write_uint(data, at, self.stored_width, self.little, v);
        }
        let (at, sb, lsb) = self.stored_bits(at);
        let nbits = 8 * self.stored_width;
        let b = formatkit_core::bytes_at_mut(data, at, self.stored_width + 1)?;
        for k in 0..nbits {
            let pos = usize::from(sb) + k;
            let (i, bit) = (pos / 8, pos % 8);
            let sh = if lsb { bit } else { 7 - bit };
            let x = ((v >> k) & 1) as u8;
            b[i] = (b[i] & !(1 << sh)) | (x << sh);
        }
        Ok(())
    }

    /// Whether the checksum is in force on `data`.
    pub fn active(&self, data: &[u8]) -> Result<bool> {
        self.rules.active(data)
    }

    /// Covered ranges and stored offset after `covered_end_from` / `relative_to`, i.e.
    /// what [`Self::outcome`] and [`Self::write`] actually use: declared `covered` and
    /// `stored_offset` only describe a pointer-relative checksum before the pointer is
    /// read, so a probe that must land inside the covered range (and outside the stored
    /// field) needs this, not the declared ranges.
    pub fn resolved_ranges(&self, data: &[u8]) -> Result<(Vec<Range<usize>>, usize)> {
        self.rules.resolve(data, &self.covered, self.stored_offset)
    }

    /// Stored and expected bytes on `data`, after the entry's rules.
    pub fn outcome(&self, data: &[u8]) -> Result<Outcome> {
        let active = self.rules.active(data)?;
        let (covered, at) = self
            .rules
            .resolve(data, &self.covered, self.stored_offset)?;
        let stored_span = if self.rules.stored_bit == 0 {
            at..at + self.stored_width
        } else {
            at..at + self.stored_width + 1
        };
        if stored_span.end > data.len() {
            return Err(bad(format!("{}: stored field past the image", self.id)));
        }
        let bytes = self.covered_bytes(data, &covered, stored_span.clone())?;
        if let Some(d) = self.imp.digest(&bytes) {
            let mut expected = d;
            expected.resize(self.stored_width, 0);
            return Ok(Outcome {
                active,
                stored: data[stored_span].to_vec(),
                expected,
                rejected: false,
            });
        }
        let raw = match &self.imp {
            Impl::Stride0Sum { len_from, bits } => {
                let len = len_from.read(data)?;
                ext::stride0_sum(data, covered[0].start, len, u32::from(*bits))?
            }
            Impl::Lfsr(l) if self.rules.stored_bit != 0 => {
                l.compute(&bytes, data[at], self.rules.stored_bit)
            }
            imp => imp.compute(&bytes)?,
        };
        let v = (raw ^ self.final_xor) & self.mask();
        let s = self.read_stored(data, at)?;
        let enc = |x: u64| x.to_le_bytes()[..self.stored_width.min(8)].to_vec();
        Ok(Outcome {
            active,
            stored: enc(s),
            expected: enc(v),
            rejected: self.rules.reject_computed.contains(&v),
        })
    }

    /// `(stored, expected)` integer values (digest kinds: an error; see [`Self::outcome`]).
    pub fn evaluate(&self, data: &[u8]) -> Result<(u64, u64)> {
        if self.imp.digest_len().is_some() {
            return Err(bad(format!("{}: a digest is compared as bytes", self.id)));
        }
        let o = self.outcome(data)?;
        let v = |b: &[u8]| b.iter().rev().fold(0u64, |a, &x| (a << 8) | u64::from(x));
        Ok((v(&o.stored), v(&o.expected)))
    }

    /// Store the expected value. Returns whether any byte changed.
    fn write(&self, data: &mut [u8]) -> Result<bool> {
        let o = self.outcome(data)?;
        if o.stored == o.expected {
            return Ok(false);
        }
        let (_, at) = self
            .rules
            .resolve(data, &self.covered, self.stored_offset)?;
        if self.imp.digest_len().is_some() {
            formatkit_core::bytes_at_mut(data, at, self.stored_width)?.copy_from_slice(&o.expected);
        } else {
            let v = o
                .expected
                .iter()
                .rev()
                .fold(0u64, |a, &x| (a << 8) | u64::from(x));
            self.write_stored(data, at, v)?;
        }
        Ok(true)
    }

    fn detail(&self, o: &Outcome) -> String {
        if self.imp.digest_len().is_some() {
            format!(
                "stored {}, computed {} ({})",
                hexs(&o.stored),
                hexs(&o.expected),
                self.algorithm
            )
        } else {
            let v = |b: &[u8]| b.iter().rev().fold(0u64, |a, &x| (a << 8) | u64::from(x));
            let mut d = format!(
                "stored 0x{:x}, computed 0x{:x} ({})",
                v(&o.stored),
                v(&o.expected),
                self.algorithm
            );
            if o.rejected {
                d.push_str("; the loader refuses this computed value");
            }
            d
        }
    }

    fn covers(&self, at: Range<usize>) -> bool {
        self.covered
            .iter()
            .any(|r| r.start < at.end && at.start < r.end)
    }
}

// ---- reports ----------------------------------------------------------------------------------

/// One evaluated rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// `guard`, `checksum`, `field` or `container`.
    pub kind: &'static str,
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

impl Finding {
    pub fn to_json(&self) -> Json {
        json!({"kind": self.kind, "name": self.name, "ok": self.ok, "detail": self.detail})
    }
}

/// Everything the engine evaluated for one image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefReport {
    pub size_ok: bool,
    pub findings: Vec<Finding>,
    /// The container codec's verdict label, if there is a container.
    pub container_verdict: Option<String>,
}

impl DefReport {
    /// No guard, checksum, field rule or container check failed.
    pub fn ok(&self) -> bool {
        self.size_ok && self.findings.iter().all(|f| f.ok)
    }

    pub fn failures(&self) -> Vec<String> {
        self.findings
            .iter()
            .filter(|f| !f.ok)
            .map(|f| format!("{} {}: {}", f.kind, f.name, f.detail))
            .collect()
    }

    pub fn to_json(&self) -> Json {
        json!({
            "ok": self.ok(),
            "size_ok": self.size_ok,
            "container_verdict": self.container_verdict,
            "failures": self.failures(),
            "findings": self.findings.iter().map(Finding::to_json).collect::<Vec<_>>(),
        })
    }
}

fn bcd_decode(b: &[u8], little: bool) -> Option<u64> {
    let mut v = 0u64;
    let bytes: Vec<u8> = if little {
        b.iter().rev().copied().collect()
    } else {
        b.to_vec()
    };
    for x in bytes {
        let (hi, lo) = (x >> 4, x & 0xF);
        if hi > 9 || lo > 9 {
            return None;
        }
        v = v * 100 + u64::from(hi) * 10 + u64::from(lo);
    }
    Some(v)
}

fn bcd_encode(mut v: u64, width: usize, little: bool) -> Option<Vec<u8>> {
    let mut out = vec![0u8; width];
    for i in 0..width {
        let d = v % 100;
        v /= 100;
        out[width - 1 - i] = (((d / 10) << 4) | (d % 10)) as u8;
    }
    if v != 0 {
        return None;
    }
    if little {
        out.reverse();
    }
    Some(out)
}

impl SaveDef {
    /// The field named `name`.
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// Decode a declared field.
    pub fn get(&self, data: &[u8], name: &str) -> Result<Value> {
        if let Some(f) = self.field(name) {
            return decode(data, f);
        }
        if let Some(c) = &self.container {
            return c.get(data, &FieldId::parse(name)?);
        }
        Err(bad(format!("no field {name:?}")))
    }

    /// Write a field. Value rules are enforced unless `force`; checksums are not touched.
    pub fn set(&self, data: &mut [u8], name: &str, value: &Value, force: bool) -> Result<()> {
        if let Some(f) = self.field(name) {
            if !force {
                if let Some(why) = rule_violation(f, value) {
                    return Err(bad(format!("{name}: {why}")));
                }
            }
            return encode(data, f, value);
        }
        if let Some(c) = &self.container {
            return c.set(data, &FieldId::parse(name)?, value);
        }
        Err(bad(format!("no field {name:?}")))
    }

    /// Evaluate every guard, checksum, field rule and container check.
    pub fn check(&self, data: &[u8]) -> DefReport {
        let mut findings = Vec::new();
        let size_ok = data.len() == self.byte_size;
        findings.push(Finding {
            kind: "guard",
            name: "size".into(),
            ok: size_ok,
            detail: format!(
                "image {} bytes, definition {} bytes",
                data.len(),
                self.byte_size
            ),
        });
        let classes = device_classes(self.byte_size);
        let media_ok = match self.media_kind.as_str() {
            "eeprom" => classes.iter().any(|c| c.starts_with("EEPROM")),
            "flash" => classes.iter().any(|c| c.starts_with("FLASH")),
            "sram" | "other" => classes.iter().any(|c| c.starts_with("FRAM")) || classes.is_empty(),
            _ => true,
        };
        findings.push(Finding {
            kind: "guard",
            name: "media".into(),
            ok: media_ok,
            detail: format!(
                "{} with {} bytes ({:?})",
                self.media_kind, self.byte_size, classes
            ),
        });
        if !size_ok {
            return DefReport {
                size_ok,
                findings,
                container_verdict: None,
            };
        }
        for (i, g) in self.guards.iter().enumerate() {
            let name = format!("{}#{i}", g.kind);
            let (ok, detail) = match (g.kind.as_str(), g.offset, &g.expected) {
                ("size_check", _, _) => (true, "image size equals the media size".to_string()),
                ("mirror_match", _, _) => continue,
                (_, Some(off), Some(exp)) => {
                    let got = formatkit_core::bytes_at(data, off, exp.len()).ok();
                    (
                        got == Some(&exp[..]),
                        format!(
                            "at 0x{off:x}: expected {}, got {}",
                            hex(exp),
                            got.map(hex).unwrap_or_default()
                        ),
                    )
                }
                _ => (true, "descriptive guard (no bytes to compare)".to_string()),
            };
            findings.push(Finding {
                kind: "guard",
                name,
                ok,
                detail,
            });
        }
        for s in &self.slots {
            let Some(m) = &s.mirror_of else { continue };
            let Some(t) = self.slots.iter().find(|t| &t.id == m) else {
                continue;
            };
            let eq = data[s.offset..s.offset + s.length] == data[t.offset..t.offset + t.length];
            findings.push(Finding {
                kind: "slot",
                name: format!("{}~{}", s.id, t.id),
                // copies may legitimately differ (one stale); report, never fail
                ok: true,
                detail: if eq {
                    "mirror identical".into()
                } else {
                    "mirror differs".into()
                },
            });
        }
        findings.extend(self.checksum_findings(data));
        for f in &self.fields {
            let (ok, detail) = match decode(data, f) {
                Ok(v) => match rule_violation(f, &v) {
                    None => (true, format!("{v}")),
                    Some(why) => (false, format!("{v}: {why}")),
                },
                Err(e) => (false, e.to_string()),
            };
            findings.push(Finding {
                kind: "field",
                name: f.name.clone(),
                ok,
                detail,
            });
        }
        let mut container_verdict = None;
        if let Some(c) = &self.container {
            let r = c.verify(data);
            container_verdict = Some(r.verdict.label().to_string());
            let fails = r.failures();
            findings.push(Finding {
                kind: "container",
                name: c.family().name().into(),
                ok: r.ok(),
                detail: if fails.is_empty() {
                    r.verdict.label().into()
                } else {
                    fails.join("; ")
                },
            });
        }
        DefReport {
            size_ok,
            findings,
            container_verdict,
        }
    }

    /// Findings of the declared checksums: one per checksum (a checksum not in force is
    /// reported as such and never fails), and one per any-of group (the group fails only
    /// when no member in force passes; a member of a passing group is not a failure).
    pub fn checksum_findings(&self, data: &[u8]) -> Vec<Finding> {
        let mut out = Vec::new();
        let outcomes: BTreeMap<&str, Result<Outcome>> = self
            .checksums
            .iter()
            .filter(|k| k.imp != Impl::Container)
            .map(|k| (k.id.as_str(), k.outcome(data)))
            .collect();
        let in_force = |k: &Checksum| self.in_force_with(k, &outcomes);
        // group -> copy label -> (members in force, all of them pass, counter)
        type Copies = BTreeMap<String, (usize, bool, Option<u64>)>;
        let mut groups: BTreeMap<String, (usize, Copies)> = BTreeMap::new();
        for k in &self.checksums {
            let Some(g) = &k.rules.group else { continue };
            let e = groups.entry(g.clone()).or_default();
            e.0 += 1;
            let label = k.rules.copy.clone().unwrap_or_else(|| k.id.clone());
            let c = e.1.entry(label).or_insert((0, true, None));
            if in_force(k) {
                let pass = matches!(outcomes.get(k.id.as_str()), Some(Ok(o)) if o.ok());
                c.0 += 1;
                c.1 &= pass;
                if c.2.is_none() {
                    c.2 = k.rules.newest.as_ref().and_then(|f| f.read(data).ok());
                }
            }
        }
        let group_ok = |g: &String| {
            groups.get(g).is_some_and(|(_, copies)| {
                copies.values().all(|c| c.0 == 0) || copies.values().any(|c| c.0 > 0 && c.1)
            })
        };
        for k in &self.checksums {
            let Some(r) = outcomes.get(k.id.as_str()) else {
                continue;
            };
            let (ok, mut detail) = match r {
                Ok(o) if !o.active => (true, format!("not in force ({})", k.algorithm)),
                Ok(_) if !in_force(k) => (
                    true,
                    format!(
                        "not in force: requires {} ({})",
                        k.rules.requires.join(", "),
                        k.algorithm
                    ),
                ),
                Ok(o) => (o.ok(), k.detail(o)),
                Err(e) => (false, e.to_string()),
            };
            let gok = k.rules.group.as_ref().map(group_ok);
            if let (Some(g), Some(true)) = (&k.rules.group, gok) {
                if !ok {
                    detail.push_str(&format!("; another copy of group {g} passes"));
                }
            }
            let soft_fail = k.rules.soft && !(ok || gok == Some(true));
            if soft_fail {
                detail.push_str("; soft: the loader keeps the save (defaults for this part, or the value is not checked)");
            }
            out.push(Finding {
                kind: "checksum",
                name: k.id.clone(),
                ok: ok || gok == Some(true) || soft_fail,
                detail,
            });
        }
        for (g, (members, copies)) in &groups {
            let soft = self
                .checksums
                .iter()
                .filter(|k| k.rules.group.as_ref() == Some(g))
                .all(|k| k.rules.soft);
            let ok = group_ok(g) || soft;
            let live: Vec<_> = copies.iter().filter(|(_, c)| c.0 > 0).collect();
            let passing: Vec<_> = live.iter().filter(|(_, c)| c.1).collect();
            // a newest-copy loader takes the passing copy with the largest counter (the
            // first such copy on a tie)
            let mut pick: Option<(&String, Option<u64>)> = None;
            for (id, c) in &passing {
                if pick.is_none_or(|q| c.2 > q.1) {
                    pick = Some((id, c.2));
                }
            }
            let detail = if live.is_empty() {
                format!("no copy in force ({members} checksums)")
            } else if let Some((id, c)) = pick {
                match c {
                    Some(c) => format!(
                        "{} of {} copies in force pass; the newest passing copy is {id} (counter {c})",
                        passing.len(),
                        live.len()
                    ),
                    None => format!(
                        "{} of {} copies in force pass; first passing copy {id}",
                        passing.len(),
                        live.len()
                    ),
                }
            } else if soft {
                format!(
                    "none of the {} copies in force passes (soft: the loader keeps the save)",
                    live.len()
                )
            } else {
                format!("none of the {} copies in force passes", live.len())
            };
            out.push(Finding {
                kind: "group",
                name: g.clone(),
                ok,
                detail,
            });
        }
        out
    }

    /// Whether `k` is in force: its own condition holds and every checksum it `requires`
    /// is in force and passes (a missing requirement id counts as not passing).
    fn in_force_with(&self, k: &Checksum, outcomes: &BTreeMap<&str, Result<Outcome>>) -> bool {
        fn go(
            def: &SaveDef,
            k: &Checksum,
            outcomes: &BTreeMap<&str, Result<Outcome>>,
            depth: usize,
        ) -> bool {
            let Some(Ok(o)) = outcomes.get(k.id.as_str()) else {
                return false;
            };
            if !o.active || depth > 8 {
                return o.active && depth <= 8;
            }
            k.rules.requires.iter().all(|r| {
                let dep = def.checksums.iter().find(|c| &c.id == r).or_else(|| {
                    // `x[i]` falls back to an unrepeated `x`
                    let base = r.rsplit_once('[').map(|(b, _)| b)?;
                    def.checksums.iter().find(|c| c.id == base)
                });
                match dep {
                    Some(d) => {
                        go(def, d, outcomes, depth + 1)
                            && matches!(outcomes.get(d.id.as_str()), Some(Ok(o)) if o.ok())
                    }
                    None => false,
                }
            })
        }
        go(self, k, outcomes, 0)
    }

    /// Whether an earlier member of `k`'s any-of group, in force on `data`, has the same
    /// stored field (so `k` is an alternative for that field, not a second writer).
    fn shares_field_with_earlier(&self, k: &Checksum, data: &[u8]) -> bool {
        let Some(g) = &k.rules.group else {
            return false;
        };
        for c in &self.checksums {
            if core::ptr::eq(c, k) {
                return false;
            }
            if c.rules.group.as_ref() == Some(g)
                && c.stored_offset == k.stored_offset
                && c.stored_width == k.stored_width
                && c.rules.relative_to.is_none()
                && k.rules.relative_to.is_none()
                && self.checksum_in_force(c, data)
            {
                return true;
            }
        }
        false
    }

    /// Whether checksum `k` is in force on `data` (its condition and its requirements).
    pub fn checksum_in_force(&self, k: &Checksum, data: &[u8]) -> bool {
        let mut outcomes = BTreeMap::new();
        for c in &self.checksums {
            if c.imp != Impl::Container {
                outcomes.insert(c.id.as_str(), c.outcome(data));
            }
        }
        self.in_force_with(k, &outcomes)
    }

    /// Recompute every checksum (declared and container). Returns the ids rewritten.
    pub fn fix(&self, data: &mut [u8]) -> Result<Vec<String>> {
        if data.len() != self.byte_size {
            return Err(bad("image size differs from the definition"));
        }
        let mut changed = Vec::new();
        // a checksum whose stored field another checksum covers is written first; iterate
        // to a fixpoint so nesting in any declaration order converges
        for _ in 0..=self.checksums.len() + 1 {
            let mut any = false;
            if let Some(c) = &self.container {
                for id in c.fix(data)? {
                    any = true;
                    if !changed.contains(&id) {
                        changed.push(id);
                    }
                }
            }
            for k in &self.checksums {
                if k.imp == Impl::Container || !k.active(data)? {
                    continue;
                }
                if !k.rules.requires.is_empty() && !self.checksum_in_force(k, data) {
                    continue;
                }
                // alternatives of one any-of group stored in the same field (either of two
                // halves may match one stored word): the first member in force writes it
                if self.shares_field_with_earlier(k, data) {
                    continue;
                }
                if k.write(data)? {
                    any = true;
                    if !changed.contains(&k.id) {
                        changed.push(k.id.clone());
                    }
                }
            }
            if !any {
                return Ok(changed);
            }
        }
        Err(bad(
            "checksums do not converge (a checksum covers its own dependency cycle)",
        ))
    }

    /// Apply field assignments, recompute checksums and require the result to verify.
    pub fn synthesize(
        &self,
        data: &[u8],
        edits: &[(String, Value)],
        force: bool,
    ) -> Result<Vec<u8>> {
        let mut out = data.to_vec();
        for (name, v) in edits {
            self.set(&mut out, name, v, force)?;
        }
        self.fix(&mut out)?;
        let r = self.check(&out);
        if !r.ok() && !force {
            return Err(bad(format!(
                "synthesized image does not verify: {}",
                r.failures().join("; ")
            )));
        }
        Ok(out)
    }

    /// Checksums whose covered bytes include `range`.
    pub fn checksums_over(&self, range: Range<usize>) -> Vec<String> {
        self.checksums
            .iter()
            .filter(|k| k.covers(range.clone()))
            .map(|k| k.id.clone())
            .collect()
    }

    /// Declared integer fields with value rules, in the order a boundary fuzzer would use.
    pub fn unlock_candidates(&self) -> Vec<&Field> {
        self.fields.iter().filter(|f| f.unlock_candidate).collect()
    }
}

fn decode(data: &[u8], f: &Field) -> Result<Value> {
    let b = formatkit_core::bytes_at(data, f.offset, f.width)?;
    Ok(match f.encoding {
        Encoding::Ascii | Encoding::ShiftJis => {
            let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            if f.encoding == Encoding::Ascii {
                Value::Text(b[..end].iter().map(|&c| char::from(c)).collect())
            } else {
                Value::Bytes(b[..end].to_vec())
            }
        }
        Encoding::Bytes => Value::Bytes(b.to_vec()),
        Encoding::Bcd => match bcd_decode(b, f.little) {
            Some(v) => Value::UInt(v),
            None => Value::Bytes(b.to_vec()),
        },
        enc => {
            let raw = read_uint(data, f.offset, f.width, f.little)?;
            let raw = match (enc, f.bit_mask) {
                (_, Some(m)) if m != 0 => (raw & m) >> m.trailing_zeros(),
                _ => raw,
            };
            if enc.signed() {
                let bits = 8 * f.width as u32;
                let sh = 64 - bits;
                Value::Int(((raw << sh) as i64) >> sh)
            } else {
                Value::UInt(raw)
            }
        }
    })
}

fn encode(data: &mut [u8], f: &Field, v: &Value) -> Result<()> {
    match (f.encoding, v) {
        (Encoding::Bytes | Encoding::ShiftJis, Value::Bytes(b))
        | (Encoding::Ascii, Value::Bytes(b)) => {
            if b.len() > f.width {
                return Err(bad(format!(
                    "{}: {} bytes exceed width {}",
                    f.name,
                    b.len(),
                    f.width
                )));
            }
            let dst = formatkit_core::bytes_at_mut(data, f.offset, f.width)?;
            dst[..b.len()].copy_from_slice(b);
            for x in &mut dst[b.len()..] {
                *x = 0;
            }
            Ok(())
        }
        (Encoding::Ascii, Value::Text(s)) => encode(data, f, &Value::Bytes(s.bytes().collect())),
        (Encoding::Bcd, Value::UInt(n)) => {
            let b = bcd_encode(*n, f.width, f.little).ok_or_else(|| {
                bad(format!(
                    "{}: {n} does not fit {} BCD bytes",
                    f.name, f.width
                ))
            })?;
            formatkit_core::bytes_at_mut(data, f.offset, f.width)?.copy_from_slice(&b);
            Ok(())
        }
        (enc, Value::UInt(_) | Value::Int(_) | Value::Bool(_)) if enc.integer() => {
            let n: i128 = match v {
                Value::UInt(u) => i128::from(*u),
                Value::Int(i) => i128::from(*i),
                Value::Bool(b) => i128::from(*b),
                _ => unreachable!(),
            };
            let bits = 8 * f.width as u32;
            let full = if bits >= 64 {
                u64::MAX
            } else {
                (1u64 << bits) - 1
            };
            match f.bit_mask {
                Some(m) if m != 0 => {
                    let sh = m.trailing_zeros();
                    let field_max = i128::from(m >> sh);
                    if n < 0 || n > field_max {
                        return Err(bad(format!("{}: {n} does not fit mask 0x{m:x}", f.name)));
                    }
                    let old = read_uint(data, f.offset, f.width, f.little)?;
                    let new = (old & !m) | (((n as u64) << sh) & m);
                    write_uint(data, f.offset, f.width, f.little, new & full)
                }
                _ => {
                    let (lo, hi) = if enc.signed() {
                        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
                    } else {
                        (0, i128::from(full))
                    };
                    if n < lo || n > hi {
                        return Err(bad(format!(
                            "{}: {n} does not fit {} bytes",
                            f.name, f.width
                        )));
                    }
                    write_uint(data, f.offset, f.width, f.little, (n as u64) & full)
                }
            }
        }
        _ => Err(bad(format!(
            "{}: value {v} does not suit {:?}",
            f.name, f.encoding
        ))),
    }
}

/// Why `v` breaks `f`'s value rules, if it does.
fn rule_violation(f: &Field, v: &Value) -> Option<String> {
    let n: i128 = match v {
        Value::UInt(u) => i128::from(*u),
        Value::Int(i) => i128::from(*i),
        Value::Bool(b) => i128::from(*b),
        _ => return None,
    };
    if let Some(min) = f.rules.min {
        if n < i128::from(min) {
            return Some(format!("below min {min}"));
        }
    }
    if let Some(max) = f.rules.max {
        if n > i128::from(max) {
            return Some(format!("above max {max}"));
        }
    }
    if let Some(a) = &f.rules.allowed {
        if !a.iter().any(|&x| i128::from(x) == n) {
            return Some(format!("not one of {a:?}"));
        }
    }
    None
}

// ---- migration from ndskit.save-map/1 ------------------------------------------------------------

fn media_kind_of(device_type: Option<&str>, bytes: usize) -> &'static str {
    let t = device_type.unwrap_or_default();
    if t.starts_with("EEPROM") {
        "eeprom"
    } else if t.starts_with("FLASH") {
        "flash"
    } else if t.starts_with("FRAM") {
        "sram"
    } else {
        match device_classes(bytes).first().copied().unwrap_or_default() {
            c if c.starts_with("EEPROM") => "eeprom",
            c if c.starts_with("FLASH") => "flash",
            c if c.starts_with("FRAM") => "sram",
            _ => "other",
        }
    }
}

fn encoding_of(ty: crate::FieldType) -> (&'static str, usize) {
    use crate::FieldType as T;
    match ty {
        T::U8 | T::Bool => ("u8", 1),
        T::U16 => ("u16", 2),
        T::U32 => ("u32", 4),
        T::I8 => ("i8", 1),
        T::I16 => ("i16", 2),
        T::I32 => ("i32", 4),
        T::Text(n) => ("ascii", n),
        T::Bytes(n) => ("bytes", n),
    }
}

/// Convert an `ndskit.save-map/1` field map into a definition.
///
/// The map becomes the definition's `container` (its family codec keeps relocating units
/// and owning their checks). With a bound `natural` image, every map field instance present
/// in it is also declared at its absolute offset in `constraints.fields` (certainty
/// `plausible`: a migrated map carries prose evidence, not the cited proof a `verified`
/// claim needs), the family's checks are declared as `custom_decomp` checksums delegated to
/// the container, and the family's signatures become `magic` guards.
pub fn migrate_map(map: &FieldMap, title_key: &str, natural: Option<&[u8]>) -> Result<SaveDef> {
    let bytes = map
        .device_bytes
        .ok_or_else(|| bad("map without device bytes cannot become a definition"))?;
    let codec = map.open()?;
    let kind = media_kind_of(map.device_type.as_deref(), bytes);
    let mut guards = vec![json!({
        "kind": "size_check",
        "description": format!("image must be exactly {bytes} bytes ({})",
                               map.device_type.clone().unwrap_or_else(|| "device".into())),
        "evidence": [{"source": "decomp", "ref": "CARD_IdentifyBackup device type (saves lane)"}],
    })];
    let mut checksums = Vec::new();
    let mut impls = serde_json::Map::new();
    let mut fields = Vec::new();
    let mut slots = Vec::new();
    let mut open = vec![format!(
        "migrated from ndskit.save-map/1 ({} family); field certainty stays plausible until the \
         Route D pipeline re-proves each field",
        map.family.name()
    )];
    // fixed-position signatures: copy-pair `signature` (absolute) and the first slot's
    // `signatures` (relative to `base`); relocating families keep theirs in the container
    let base = json_usize(map.layout.get("base")).unwrap_or(0);
    let mut sigs: Vec<(usize, &Json)> = Vec::new();
    if let Some(sig) = map.layout.get("signature") {
        sigs.push((0, sig));
    }
    if map.family == crate::Family::SlotRecords {
        for sig in map
            .layout
            .get("signatures")
            .and_then(Json::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            sigs.push((base, sig));
        }
    }
    for (b0, sig) in sigs {
        if let (Some(off), Ok(b)) = (
            json_usize(sig.get("offset")),
            crate::family::signature_bytes(sig),
        ) {
            guards.push(json!({"kind": "magic", "offset": b0 + off, "expected_hex": hex(&b),
                               "description": "container signature (first unit)",
                               "evidence": [{"source": "decomp", "ref": "family signature in the save map"}]}));
        }
    }
    if let Some(data) = natural.filter(|d| d.len() == bytes) {
        let report = codec.verify(data);
        let mut n = 0usize;
        for (u, c) in report.checks() {
            if !c.is_checksum() {
                continue;
            }
            let crate::CheckKind::Checksum(alg) = c.kind else {
                continue;
            };
            let width = alg.width();
            let covers: Vec<Json> = c
                .covers
                .iter()
                .filter(|r| r.end > r.start)
                .map(|r| json!({"start": r.start, "end": r.end}))
                .collect();
            if ![1, 2, 4, 8].contains(&width) || covers.is_empty() {
                continue;
            }
            let id = format!("{}:{}", u.name, c.name);
            checksums.push(json!({
                "id": id, "algorithm": "custom_decomp",
                "covered_ranges": covers,
                "stored_offset": c.at, "stored_width": width,
                "sweep_confirmed": false, "certainty": "plausible",
                "evidence": [{"source": "decomp", "ref": format!("{} family check {} ({})", map.family.name(), c.name, alg.label())}],
            }));
            impls.insert(id, json!({"kind": "container"}));
            n += 1;
            if n >= 256 {
                break;
            }
        }
        for (name, _content) in codec.contents(data) {
            if let Ok(r) = codec.resolve(data, &name) {
                if let Some(s) = r.spans.first() {
                    if r.spans.len() == 1 && s.len > 0 && slots.len() < 64 {
                        slots.push(json!({"slot_id": name, "offset": s.abs, "length": s.len,
                                          "role": "primary", "mirror_of": null}));
                    }
                }
            }
        }
        let mut seen: Vec<Range<usize>> = Vec::new();
        for id in codec.field_ids(data) {
            let Ok((f, _)) = codec.target(data, &id) else {
                continue;
            };
            let Ok(at) = codec.locate(data, &id) else {
                continue;
            };
            if let crate::Loc::Bits { .. } = f.loc {
                continue;
            }
            let (enc, width) = encoding_of(f.ty);
            let r = at..at + width;
            if seen.iter().any(|s| s.start < r.end && r.start < s.end) {
                continue;
            }
            seen.push(r);
            let mut ev = vec![
                json!({"source": "natural_save", "ref": format!("located by the {} codec", map.family.name())}),
            ];
            if let Some(e) = &f.evidence {
                ev.insert(0, json!({"source": "decomp", "ref": e}));
            }
            let mut fj = json!({
                "name": id.to_string(), "offset": at, "width": width, "encoding": enc,
                "endianness": "little", "certainty": "plausible", "evidence": ev,
            });
            if let Some(m) = &f.meaning {
                fj["notes"] = json!(m);
            }
            fields.push(fj);
        }
    } else {
        open.push("no bound natural save: fields stay region-relative in the container".into());
    }
    let constraints = json!({
        "schema_version": CONSTRAINTS_VERSION,
        "platform": "nds",
        "title_key": title_key,
        "media": {"kind": kind, "byte_size": bytes, "endianness": "little", "wrong_media_guards": guards},
        "slots": if slots.is_empty() {
            json!([{"slot_id": "image", "offset": 0, "length": bytes, "role": "global", "mirror_of": null}])
        } else { json!(slots) },
        "checksums": checksums,
        "fields": fields,
        "open_questions": open,
    });
    let mut v = json!({"schema": SCHEMA, "constraints": constraints, "container": map.to_json()});
    if !impls.is_empty() {
        v["checksum_impl"] = Json::Object(impls);
    }
    if let Some(d) = natural {
        v["binding"] = json!({"natural_save_bytes": d.len()});
    }
    SaveDef::from_json(&v)
}

/// Indexes of declared checksums by id (for tools that address them).
pub fn checksum_index(def: &SaveDef) -> BTreeMap<String, usize> {
    def.checksums
        .iter()
        .enumerate()
        .map(|(i, k)| (k.id.clone(), i))
        .collect()
}
