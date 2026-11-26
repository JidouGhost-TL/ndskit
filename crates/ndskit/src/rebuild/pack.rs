//! Pack a cartridge image from a manifest and its parts, without the original image.
//!
//! Level 1 uses every leaf's stored bytes and every compression layer's stored stream;
//! containers (cartridge, NARC, SDAT, back-to-back runs) are rebuilt from their members
//! by the format writers, and every table and header field the layout determines is
//! derived. Beneath each compression layer the decoded child is rebuilt too and checked
//! against the stored stream's decoding.
//!
//! Level 2 rebuilds from re-encoded parts: each leaf is parsed and written back by its
//! format crate, each compression layer is re-encoded with our encoders, and regions
//! are placed again (in order, each at its original offset when it still fits, else
//! after the previous one at the original offset's alignment), with the allocation and
//! overlay tables and header fields derived from the new placement.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use ndskit::compress::reproduce::{Outcome, PassThrough, Reason};
use ndskit::compress::{self, backward, wrapped, DEFAULT_MAX_OUTPUT};
use ndskit::fs::overlay::table_to_bytes;
use ndskit::fs::{Fat, FatEntry};
use ndskit::narc::{self, Layout, TailPolicy};
use ndskit::snd::sdat::FileLayout;
use ndskit::snd::Sdat;
use serde_json::{json, Value};

use super::model::*;
use super::store::{unhex, Parts};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    One,
    Two,
}

/// A leaf's re-encoding (level 2), by part id.
pub struct Reenc {
    pub format: String,
    pub written: Option<Vec<u8>>,
    /// The writer reproduced the stored bytes exactly (`written` is then dropped).
    pub same: bool,
    pub note: Option<String>,
}

#[derive(Default, Clone)]
pub struct FmtStat {
    pub objects: u64,
    pub exact: u64,
    pub differs: u64,
    pub not_written: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub notes: Vec<String>,
}

#[derive(Default, Clone)]
pub struct MethodStat {
    pub streams: u64,
    pub exact: u64,
    pub not_encoded: u64,
    pub roundtrip_failed: u64,
    pub stored_bytes: u64,
    pub encoded_bytes: u64,
    pub variants: BTreeMap<String, u64>,
    /// A few streams our encoders did not reproduce: path, reason, detail.
    pub mismatches: Vec<String>,
    /// Streams carried as stored, by [`Reason`] name (their sum is `not_encoded`).
    pub passed: BTreeMap<String, u64>,
}

#[derive(Default)]
pub struct PackStats {
    /// Level 1: decoded children rebuilt and checked against the stored stream.
    pub inner_checks: u64,
    pub inner_mismatches: Vec<Value>,
    pub formats: BTreeMap<String, FmtStat>,
    pub methods: BTreeMap<String, MethodStat>,
    pub relayouts: Vec<Value>,
    pub notes: Vec<String>,
    /// Top-level placement: `(start, end, label)` per non-fill region.
    pub placements: Vec<(usize, usize, String)>,
    /// `(label, original offset, new offset)` of top-level regions that moved.
    pub moved: Vec<(String, usize, usize)>,
    /// Level 2: leaf bytes carried as stored because they are code (static modules,
    /// decoded overlays, TWL blobs) or opaque regions (raw gaps, header bytes, the
    /// download-play signature).
    pub carried_code_bytes: u64,
    pub carried_opaque_bytes: u64,
    /// Level 2: every compressed stream carried as stored instead of re-encoded:
    /// `{path, method, bytes, reason, detail}`.
    pub passed_through: Vec<Value>,
}

pub struct Packer<'p> {
    parts: &'p mut Parts,
    pub level: Level,
    reenc: Arc<HashMap<String, Reenc>>,
    pub stats: PackStats,
    ovt_updates: HashMap<u32, u32>,
    rom_depth: usize,
}

fn tag_of(method: &str) -> Option<u8> {
    Some(match method {
        "lz10" => 0x10,
        "lz11" => 0x11,
        "huff4" => 0x24,
        "huff8" => 0x28,
        "rl" => 0x30,
        "diff8" => 0x81,
        "diff16" => 0x82,
        _ => return None,
    })
}

fn wrapper_of(method: &str) -> Option<wrapped::Wrapper> {
    [wrapped::Wrapper::Plain, wrapped::Wrapper::Chunked]
        .into_iter()
        .find(|w| w.name() == method)
}

/// Decode a stored stream of `method`.
fn decode(method: &str, stored: &[u8]) -> Result<Vec<u8>, String> {
    if let Some(r) = ndskit::engine_codec::layer::decode(method, stored) {
        return r.map_err(|e| e.to_string());
    }
    if let Some(w) = wrapper_of(method) {
        return wrapped::decode(stored, DEFAULT_MAX_OUTPUT)
            .map(|(s, o)| {
                debug_assert_eq!(s, w);
                o
            })
            .map_err(|e| e.to_string());
    }
    match method {
        "blz" => backward::decode(stored, DEFAULT_MAX_OUTPUT).map_err(|e| e.to_string()),
        "zlib" => formatkit_codec::zlib_inflate_with_limit(stored, DEFAULT_MAX_OUTPUT)
            .ok_or_else(|| "zlib stream does not inflate".to_string()),
        m if tag_of(m).is_some() => compress::decode(stored, DEFAULT_MAX_OUTPUT)
            .map(|o| o.bytes)
            .map_err(|e| e.to_string()),
        m => Err(format!("unknown compression {m:?}")),
    }
}

/// One encoder policy for a stored stream: its name and a producer, run only when the
/// policies before it missed.
type Candidate<'a> = (String, Box<dyn Fn() -> Option<Vec<u8>> + 'a>);

/// Reproduce the stored stream of `method` from its decoded bytes: the first encoder
/// policy whose output (zero-padded to 4 bytes when the stored stream has a `tail`) is
/// byte-identical, else a recorded pass-through with the reason.
///
/// A zero tail that is not padding to 4 bytes (one or more zero bytes after a stream
/// whose end is already aligned, or fewer than reach the next multiple) is layout: the
/// stream before it is reproduced on its own and the same zero bytes appended.
pub(super) fn reproduce(method: &str, data: &[u8], stored: &[u8], tail: usize) -> Outcome {
    let o = reproduce_framed(method, data, stored, tail);
    let body = stored.len().saturating_sub(tail);
    if tail == 0
        || matches!(o, Outcome::Exact { .. })
        || body.next_multiple_of(4) == stored.len()
        || stored[body..].iter().any(|&b| b != 0)
    {
        return o;
    }
    match reproduce_framed(method, data, &stored[..body], 0) {
        Outcome::Exact { mut bytes, variant } => {
            bytes.resize(stored.len(), 0);
            Outcome::Exact {
                bytes,
                variant: format!("{variant}, zero tail {tail}"),
            }
        }
        _ => o,
    }
}

fn reproduce_framed(method: &str, data: &[u8], stored: &[u8], tail: usize) -> Outcome {
    if let Some(o) = ndskit::engine_codec::layer::reproduce(method, stored, data) {
        return o;
    }
    if method == "zlib" {
        return compress::deflate::reproduce(stored, data);
    }
    let pad = move |mut v: Vec<u8>| {
        if tail > 0 {
            while !v.len().is_multiple_of(4) {
                v.push(0);
            }
        }
        v
    };
    let mut cands: Vec<Candidate> = Vec::new();
    match (wrapper_of(method), method) {
        (Some(w), _) => {
            let default = wrapped::encode(w, data).ok().map(pad);
            if w == wrapped::Wrapper::Plain && default.as_deref() != Some(stored) {
                let framing = compress::lz::Framing {
                    extended: false,
                    prefix: wrapped::PREFIX,
                    pad4: false,
                };
                return compress::lz::reproduce(stored, data, framing);
            }
            cands.push(("default".into(), Box::new(move || default.clone())));
        }
        (None, "blz") => {
            for (name, r) in BACKWARD_RULES {
                cands.push((
                    name.to_string(),
                    Box::new(move || backward::encode_with(data, r)),
                ));
            }
        }
        (None, "huff4" | "huff8") => {
            let w = if method == "huff4" {
                compress::huffman::Width::Bits4
            } else {
                compress::huffman::Width::Bits8
            };
            cands.push((
                "shipped".into(),
                Box::new(move || compress::huffman::encode(data, w)),
            ));
            cands.push((
                "default".into(),
                Box::new(move || compress::encode(w.tag(), data).ok()),
            ));
        }
        (None, "lz10" | "lz11") => {
            let framing = compress::lz::Framing {
                extended: method == "lz11",
                prefix: b"",
                pad4: tail > 0,
            };
            return compress::lz::reproduce(stored, data, framing);
        }
        (None, m) => {
            let Some(tag) = tag_of(m) else {
                return Outcome::pass(Reason::NoEncoder, format!("unknown compression {m:?}"));
            };
            cands.push((
                "default".into(),
                Box::new(move || compress::encode(tag, data).ok()),
            ));
        }
    }
    Outcome::first_exact(
        stored,
        cands.into_iter().map(|(name, f)| (name, f().map(pad))),
    )
}

/// Backward encoder rule sets, tried in order.
const BACKWARD_RULES: [(&str, backward::EncodeRules); 3] = [
    ("shipped", backward::EncodeRules::SHIPPED),
    (
        "shipped-most-saving",
        backward::EncodeRules::SHIPPED_MOST_SAVING,
    ),
    ("default", backward::EncodeRules::DEFAULT),
];

/// Bytes at the start of the ARM9 static module that hold the secure area.
const ARM9_SECURE_LEN: usize = SECURE_AREA.end - SECURE_AREA.start;

fn first_diff(a: &[u8], b: &[u8]) -> usize {
    a.iter()
        .zip(b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()))
}

fn align_of(offset: usize) -> usize {
    if offset == 0 {
        1
    } else {
        (1usize << offset.trailing_zeros()).min(0x200)
    }
}

fn nitro_block(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) -> Result<(), String> {
    out.extend_from_slice(kind);
    let size = u32::try_from(8 + payload.len()).map_err(|_| "NARC block exceeds 4 GiB")?;
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

impl<'p> Packer<'p> {
    pub fn new(parts: &'p mut Parts, level: Level) -> Self {
        Self {
            parts,
            level,
            reenc: Arc::new(HashMap::new()),
            stats: PackStats::default(),
            ovt_updates: HashMap::new(),
            rom_depth: 0,
        }
    }

    pub fn with_reencoded(mut self, reenc: Arc<HashMap<String, Reenc>>) -> Self {
        self.reenc = reenc;
        self
    }

    fn part(&mut self, v: &Value, k: &str) -> Result<Arc<Vec<u8>>, String> {
        let sha = get_str(v, k)?.to_string();
        self.parts.get(&sha)
    }

    /// Bytes of one node.
    pub fn build(&mut self, v: &Value) -> Result<Vec<u8>, String> {
        let kind = get_str(v, "kind")?;
        match kind {
            "leaf" => self.leaf(v),
            "compressed" => self.compressed(v),
            "arm9" => self.arm9(v),
            "backward" => self.overlay(v),
            "narc" => self.narc(v),
            "sdat" => self.sdat(v),
            "concat" => {
                let mut out = Vec::new();
                for m in v["members"].as_array().ok_or("concat members")? {
                    out.extend(self.build(m)?);
                }
                Ok(out)
            }
            "rom" => self.rom(&v["rom"]),
            k => Err(format!("manifest: unknown node kind {k:?}")),
        }
    }

    fn leaf(&mut self, v: &Value) -> Result<Vec<u8>, String> {
        let sha = get_str(v, "part")?.to_string();
        let data = self.parts.get(&sha)?;
        if self.level == Level::One {
            return Ok(data.as_ref().clone());
        }
        if v.get("code").and_then(Value::as_bool) == Some(true) {
            if self.rom_depth > 0 {
                self.stats.carried_code_bytes += data.len() as u64;
            }
            return Ok(data.as_ref().clone());
        }
        let Some(r) = self.reenc.get(&sha) else {
            return Ok(data.as_ref().clone());
        };
        let st = self.stats.formats.entry(r.format.clone()).or_default();
        st.objects += 1;
        st.bytes_in += data.len() as u64;
        if r.same {
            st.bytes_out += data.len() as u64;
            st.exact += 1;
            return Ok(data.as_ref().clone());
        }
        match &r.written {
            Some(w) => {
                st.bytes_out += w.len() as u64;
                if w.as_slice() == data.as_slice() {
                    st.exact += 1;
                } else {
                    st.differs += 1;
                    if st.notes.len() < 5 {
                        st.notes.push(format!(
                            "{}: {} -> {} bytes, first difference at 0x{:x}",
                            v["path"].as_str().unwrap_or(""),
                            data.len(),
                            w.len(),
                            first_diff(w, &data)
                        ));
                    }
                }
                Ok(w.clone())
            }
            None => {
                st.not_written += 1;
                st.bytes_out += data.len() as u64;
                if st.notes.len() < 5 {
                    if let Some(n) = &r.note {
                        if n != "unsupported" {
                            st.notes
                                .push(format!("{}: {n}", v["path"].as_str().unwrap_or("")));
                        }
                    }
                }
                Ok(data.as_ref().clone())
            }
        }
    }

    fn inner_check(&mut self, v: &Value, decoded: Result<Vec<u8>, String>, child: &[u8]) {
        self.stats.inner_checks += 1;
        match decoded {
            Ok(d) if d == child => {}
            Ok(d) => self.stats.inner_mismatches.push(json!({"path": v["path"],
                "reason": format!("child rebuilt {} bytes, stream decodes to {}, first difference at 0x{:x}",
                    child.len(), d.len(), first_diff(&d, child))})),
            Err(e) => self
                .stats
                .inner_mismatches
                .push(json!({"path": v["path"], "reason": format!("stream does not decode: {e}")})),
        }
    }

    fn method_stat(&mut self, method: &str) -> &mut MethodStat {
        self.stats.methods.entry(method.to_string()).or_default()
    }

    fn compressed(&mut self, v: &Value) -> Result<Vec<u8>, String> {
        let method = get_str(v, "method")?.to_string();
        let stored = self.part(v, "stored")?;
        let child = self.build(&v["child"])?;
        if self.level == Level::One {
            self.inner_check(v, decode(&method, &stored), &child);
            return Ok(stored.as_ref().clone());
        }
        let tail = get_usize(v, "tail").unwrap_or(0);
        let r = reproduce(&method, &child, &stored, tail);
        let st = self.method_stat(&method);
        st.streams += 1;
        st.stored_bytes += stored.len() as u64;
        match r {
            Outcome::Exact { bytes, variant } => {
                st.encoded_bytes += bytes.len() as u64;
                st.exact += 1;
                *st.variants.entry(variant).or_default() += 1;
                Ok(bytes)
            }
            Outcome::PassThrough(p) => {
                self.pass_through(&method, v, stored.len(), p);
                Ok(stored.as_ref().clone())
            }
        }
    }

    /// Carry a stored stream that was not reproduced, and record it.
    fn pass_through(&mut self, method: &str, v: &Value, len: usize, p: PassThrough) {
        let path = v["path"].as_str().unwrap_or("").to_string();
        let st = self.method_stat(method);
        st.not_encoded += 1;
        st.encoded_bytes += len as u64;
        *st.passed.entry(p.reason.name().to_string()).or_default() += 1;
        if st.mismatches.len() < 8 {
            st.mismatches
                .push(format!("{path}: {} ({})", p.reason, p.detail));
        }
        self.stats
            .passed_through
            .push(json!({"path": path, "method": method,
            "bytes": len, "reason": p.reason.name(), "detail": p.detail}));
    }

    fn arm9(&mut self, v: &Value) -> Result<Vec<u8>, String> {
        let stored = self.part(v, "stored")?;
        let mut child = self.build(&v["child"])?;
        let ram = get_u64(v, "ram")? as u32;
        let end = (get_u64(v, "compressed_end")? as u32 - ram) as usize;
        let po = get_usize(v, "params_offset")?;
        if self.level == Level::One {
            self.inner_check(
                v,
                backward::decode(&stored[..end], DEFAULT_MAX_OUTPUT).map_err(|e| e.to_string()),
                &child,
            );
            return Ok(stored.as_ref().clone());
        }
        let k = get_usize(v, "raw_prefix")?;
        let st = self.method_stat("arm9-backward");
        st.streams += 1;
        st.stored_bytes += stored.len() as u64;
        if po + 0x18 > k || k > child.len() {
            let p = PassThrough {
                reason: Reason::NoEncoder,
                detail: "module parameters lie in the packed region".into(),
            };
            self.pass_through("arm9-backward", v, stored.len(), p);
            return Ok(stored.as_ref().clone());
        }
        // The packed part starts after the secure area (the first 16 KiB of the module)
        // or wherever the stored module's did.
        let mut bases = vec![k.min(ARM9_SECURE_LEN)];
        if k != bases[0] {
            bases.push(k);
        }
        let mut chosen: Option<(Vec<u8>, usize, String)> = None;
        for (name, rules, k) in BACKWARD_RULES
            .iter()
            .flat_map(|&(n, r)| bases.iter().map(move |&k| (n, r, k)))
        {
            let Some(enc) = backward::encode_with(&child[k..], rules) else {
                continue;
            };
            let mut out = child[..k].to_vec();
            out.extend_from_slice(&enc);
            let new_end = ram + out.len() as u32;
            put_u32(&mut out, po + 0x14, new_end);
            let packed_len = out.len();
            out.extend_from_slice(&stored[end..]);
            let exact = out.as_slice() == stored.as_slice();
            if exact || chosen.is_none() {
                let name = if k == ARM9_SECURE_LEN {
                    name.to_string()
                } else {
                    format!("{name}, packed from the stored raw prefix")
                };
                chosen = Some((out, packed_len, name));
            }
            if exact {
                break;
            }
        }
        let (out, packed_len, name) = match chosen {
            Some(c) if c.0.as_slice() == stored.as_slice() => c,
            other => {
                let detail = match other {
                    Some((out, _, name)) => format!(
                        "tried {}; {name} differs at 0x{:x}",
                        BACKWARD_RULES.map(|r| r.0).join(", "),
                        first_diff(&out, &stored)
                    ),
                    None => "no backward rule set packs the module".into(),
                };
                let p = PassThrough {
                    reason: Reason::NoPolicyMatch,
                    detail,
                };
                self.pass_through("arm9-backward", v, stored.len(), p);
                return Ok(stored.as_ref().clone());
            }
        };
        let st = self.method_stat("arm9-backward");
        st.encoded_bytes += out.len() as u64;
        st.exact += 1;
        *st.variants.entry(name).or_default() += 1;
        put_u32(&mut child, po + 0x14, ram + packed_len as u32);
        if backward::decode(&out[..packed_len], DEFAULT_MAX_OUTPUT)
            .ok()
            .as_deref()
            != Some(child.as_slice())
        {
            self.method_stat("arm9-backward").roundtrip_failed += 1;
        }
        Ok(out)
    }

    fn overlay(&mut self, v: &Value) -> Result<Vec<u8>, String> {
        let stored = self.part(v, "stored")?;
        let child = self.build(&v["child"])?;
        let cs = get_usize(v, "packed_len")?;
        if self.level == Level::One {
            self.inner_check(
                v,
                backward::decode(&stored[..cs], DEFAULT_MAX_OUTPUT).map_err(|e| e.to_string()),
                &child,
            );
            return Ok(stored.as_ref().clone());
        }
        let st = self.method_stat("overlay-backward");
        st.streams += 1;
        st.stored_bytes += stored.len() as u64;
        let mut chosen: Option<(Vec<u8>, usize, &str)> = None;
        for (name, rules) in BACKWARD_RULES {
            let Some(mut enc) = backward::encode_with(&child, rules) else {
                continue;
            };
            let packed = enc.len();
            enc.extend_from_slice(&stored[cs..]);
            let exact = enc.as_slice() == stored.as_slice();
            if exact || chosen.is_none() {
                chosen = Some((enc, packed, name));
            }
            if exact {
                break;
            }
        }
        let (enc, packed, name) = match chosen {
            Some(c) if c.0.as_slice() == stored.as_slice() => c,
            other => {
                let detail = match other {
                    Some((enc, _, name)) => format!(
                        "tried {}; {name} differs at 0x{:x}",
                        BACKWARD_RULES.map(|r| r.0).join(", "),
                        first_diff(&enc, &stored)
                    ),
                    None => "no backward rule set packs the overlay".into(),
                };
                let p = PassThrough {
                    reason: Reason::NoPolicyMatch,
                    detail,
                };
                self.pass_through("overlay-backward", v, stored.len(), p);
                return Ok(stored.as_ref().clone());
            }
        };
        let st = self.method_stat("overlay-backward");
        st.encoded_bytes += enc.len() as u64;
        st.exact += 1;
        *st.variants.entry(name.to_string()).or_default() += 1;
        if backward::decode(&enc[..packed], DEFAULT_MAX_OUTPUT)
            .ok()
            .as_deref()
            != Some(child.as_slice())
        {
            self.method_stat("overlay-backward").roundtrip_failed += 1;
        }
        self.ovt_updates
            .insert(get_u64(v, "file_id")? as u32, packed as u32);
        Ok(enc)
    }

    fn narc(&mut self, v: &Value) -> Result<Vec<u8>, String> {
        let mut files = Vec::new();
        for m in v["members"].as_array().ok_or("NARC members")? {
            files.push(self.build(m)?);
        }
        let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let version = get_u64(v, "version")? as u16;
        let fnt = fnt_from_json(&v["fnt"])?;
        let layout = if let Some(l) = v.get("layout") {
            Some(Layout {
                alignment: get_usize(l, "alignment")?,
                padding: get_u64(l, "padding")? as u8,
                tail: if get_str(l, "tail")? == "unpadded" {
                    TailPolicy::Unpadded
                } else {
                    TailPolicy::Aligned
                },
                byte_order: get_u64(l, "byte_order")? as u16,
            })
        } else {
            None
        };
        let x = &v["explicit"];
        let same_sizes = |x: &Value| {
            x["fat"].as_array().is_some_and(|f| {
                f.len() == files.len()
                    && f.iter().zip(&files).all(|(e, d)| {
                        (e[1].as_u64().unwrap_or(0) - e[0].as_u64().unwrap_or(0)) as usize
                            == d.len()
                    })
            })
        };
        let layout = match layout {
            Some(l) => l,
            None if self.level == Level::One || same_sizes(x) => {
                return self.narc_explicit(x, version, &files)
            }
            None => {
                self.stats.relayouts.push(json!({"path": v["path"], "container": "NARC",
                    "reason": "explicit layout, member sizes changed: rewritten in the default nnsarc layout"}));
                Layout {
                    byte_order: get_u64(x, "byte_order")? as u16,
                    ..Layout::default()
                }
            }
        };
        layout
            .assemble(version, &fnt, &refs)
            .and_then(|n| n.to_bytes())
            .map_err(|e| format!("NARC: {e}"))
    }

    fn narc_explicit(
        &mut self,
        x: &Value,
        version: u16,
        files: &[Vec<u8>],
    ) -> Result<Vec<u8>, String> {
        let fat = x["fat"].as_array().ok_or("NARC fat")?;
        let mut image = vec![0u8; get_usize(x, "image_len")?];
        for g in x["gaps"].as_array().ok_or("NARC gaps")? {
            let at = g[0].as_u64().ok_or("gap offset")? as usize;
            let b = unhex(g[1].as_str().ok_or("gap bytes")?)?;
            image[at..at + b.len()].copy_from_slice(&b);
        }
        let mut entries = Vec::new();
        for (e, d) in fat.iter().zip(files) {
            let (s, t) = (
                e[0].as_u64().unwrap_or(0) as usize,
                e[1].as_u64().unwrap_or(0) as usize,
            );
            if t - s != d.len() || t > image.len() {
                return Err("NARC member does not fit its explicit extent".into());
            }
            image[s..t].copy_from_slice(d);
            entries.push(FatEntry {
                start: s as u32,
                end: t as u32,
            });
        }
        let ext = unhex(get_str(x, "header_extension")?)?;
        let slack = unhex(get_str(x, "slack")?)?;
        let trailing = unhex(get_str(x, "trailing")?)?;
        let fnt_payload = self.part(x, "fnt_payload")?;
        let mut fat_payload = Vec::new();
        fat_payload.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        fat_payload.extend_from_slice(&(get_u64(x, "fat_reserved")? as u16).to_le_bytes());
        fat_payload.extend_from_slice(&Fat { entries }.to_bytes());
        let mut body = Vec::new();
        nitro_block(&mut body, &narc::KIND_FATB, &fat_payload)?;
        nitro_block(&mut body, &narc::KIND_FNTB, &fnt_payload)?;
        nitro_block(&mut body, &narc::KIND_FIMG, &image)?;
        let header_size = 16 + ext.len();
        let file_size = header_size + body.len() + slack.len();
        let mut out = Vec::with_capacity(file_size + trailing.len());
        out.extend_from_slice(&narc::SIGNATURE);
        out.extend_from_slice(&(get_u64(x, "byte_order")? as u16).to_le_bytes());
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&(file_size as u32).to_le_bytes());
        out.extend_from_slice(&(header_size as u16).to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(&ext);
        out.extend_from_slice(&body);
        out.extend_from_slice(&slack);
        out.extend_from_slice(&trailing);
        narc::Narc::parse(&out).map_err(|e| format!("NARC: {e}"))?;
        Ok(out)
    }

    fn sdat(&mut self, v: &Value) -> Result<Vec<u8>, String> {
        let skel = self.part(v, "skeleton")?;
        let mut s = Sdat::parse(&skel).map_err(|e| format!("SDAT skeleton: {e}"))?;
        let members = v["members"].as_array().ok_or("SDAT members")?;
        if members.len() != s.files.len() {
            return Err("SDAT member count differs from its skeleton".into());
        }
        let mut sizes_changed = false;
        for (f, m) in s.files.iter_mut().zip(members) {
            f.data = self.build(m)?;
            sizes_changed |= f.data.len() != get_usize(m, "len").unwrap_or(f.data.len());
        }
        let l = &v["layout"];
        s.file_layout = if let Some(a) = l.get("aligned").and_then(Value::as_u64) {
            FileLayout::Aligned(a as u32)
        } else {
            let x = &l["explicit"];
            let offsets: Vec<u32> = x["offsets"]
                .as_array()
                .ok_or("SDAT offsets")?
                .iter()
                .map(|o| o.as_u64().unwrap_or(0) as u32)
                .collect();
            let payload = self.part(x, "payload")?.as_ref().clone();
            let fits = offsets
                .iter()
                .zip(&s.files)
                .all(|(o, f)| *o as usize + f.data.len() <= payload.len());
            if self.level == Level::Two && (sizes_changed || !fits) {
                self.stats
                    .relayouts
                    .push(json!({"path": v["path"], "container": "SDAT",
                    "reason": "explicit layout, member sizes changed: rewritten 32-aligned"}));
                FileLayout::Aligned(ndskit::snd::sdat::FILE_ALIGN as u32)
            } else {
                FileLayout::Explicit { offsets, payload }
            }
        };
        s.to_bytes().map_err(|e| format!("SDAT: {e}"))
    }

    /// Pack one cartridge image from its region list.
    pub fn rom(&mut self, m: &Value) -> Result<Vec<u8>, String> {
        self.rom_depth += 1;
        let saved = std::mem::take(&mut self.ovt_updates);
        let r = self.rom_inner(m);
        self.ovt_updates = saved;
        self.rom_depth -= 1;
        r
    }

    fn rom_inner(&mut self, m: &Value) -> Result<Vec<u8>, String> {
        let regions = m["regions"].as_array().ok_or("manifest: regions")?;
        let image_len = get_usize(m, "image_len")?;
        // 1. Contents (derived tables only by length for now).
        let mut content: Vec<Option<Vec<u8>>> = Vec::with_capacity(regions.len());
        let mut lens: Vec<usize> = Vec::with_capacity(regions.len());
        for r in regions {
            let kind = get_str(r, "kind")?;
            let bytes = match kind {
                "fill" => None,
                "header" | "raw" | "download_signature" | "twl_area_prefix" => {
                    let b = self.part(r, "part")?.as_ref().clone();
                    self.stats.carried_opaque_bytes += b.len() as u64;
                    Some(b)
                }
                "arm9" | "arm7" | "banner" | "twl" | "file" => Some(self.build(&r["node"])?),
                "arm9_footer" => {
                    let mut b = Vec::new();
                    for w in r["words"].as_array().ok_or("footer words")? {
                        b.extend_from_slice(&(w.as_u64().unwrap_or(0) as u32).to_le_bytes());
                    }
                    Some(b)
                }
                "fnt" => Some(match r.get("tree") {
                    Some(t) => fnt_from_json(t)?.to_bytes().map_err(|e| e.to_string())?,
                    None => self.part(r, "part")?.as_ref().clone(),
                }),
                "fat" => {
                    lens.push(get_usize(r, "count")? * 8);
                    content.push(None);
                    continue;
                }
                "ovt" => {
                    lens.push(r["records"].as_array().map_or(0, Vec::len) * 32);
                    content.push(None);
                    continue;
                }
                k => return Err(format!("manifest: unknown region kind {k:?}")),
            };
            lens.push(bytes.as_ref().map_or(0, Vec::len));
            content.push(bytes);
        }
        // 2. Placement.
        let mut starts: Vec<Option<usize>> = vec![None; regions.len()];
        let mut prev_end = 0usize;
        for (i, r) in regions.iter().enumerate() {
            if r["kind"] == "fill" {
                continue;
            }
            let orig = get_usize(r, "offset")?;
            let start = if r.get("follows").and_then(Value::as_bool) == Some(true) {
                prev_end
            } else {
                orig.max(prev_end.div_ceil(align_of(orig)) * align_of(orig))
            };
            if self.level == Level::One && (start != orig || lens[i] != get_usize(r, "len")?) {
                self.stats.notes.push(format!(
                    "level 1: {} region at 0x{orig:x} rebuilt to {} bytes at 0x{start:x} (stored {})",
                    r["kind"], lens[i], r["len"]
                ));
            }
            if self.rom_depth == 1 && start != orig {
                self.stats.moved.push((label(r), orig, start));
            }
            starts[i] = Some(start);
            prev_end = start + lens[i];
        }
        let total = image_len.max(prev_end);
        // 3. Gap fill: each gap takes the fill byte recorded just before the next region.
        let mut image = vec![0u8; total];
        let mut cursor = 0usize;
        let mut fill = 0xFFu8;
        for (i, r) in regions.iter().enumerate() {
            if r["kind"] == "fill" {
                fill = get_u64(r, "byte")? as u8;
                continue;
            }
            let s = starts[i].unwrap();
            image[cursor..s].fill(fill);
            cursor = s + lens[i];
            fill = 0xFF;
        }
        image[cursor..].fill(fill);
        // 4. Stored and built regions.
        for (i, c) in content.iter().enumerate() {
            if let (Some(b), Some(s)) = (c, starts[i]) {
                image[s..s + b.len()].copy_from_slice(b);
            }
        }
        // 5. Derived tables.
        let at = |i: usize| -> Result<usize, String> {
            starts
                .get(i)
                .copied()
                .flatten()
                .ok_or_else(|| format!("manifest: region {i} is not placed"))
        };
        let mut fat_entries: Option<Vec<FatEntry>> = None;
        for (i, r) in regions.iter().enumerate() {
            match r["kind"].as_str() {
                Some("fat") => {
                    let mut e = vec![FatEntry { start: 0, end: 0 }; get_usize(r, "count")?];
                    for (j, f) in regions.iter().enumerate() {
                        if let Some(ids) = f.get("ids").and_then(Value::as_array) {
                            for id in ids {
                                let id = id.as_u64().unwrap_or(0) as usize;
                                let s = at(j)?;
                                *e.get_mut(id).ok_or("FAT id out of range")? = FatEntry {
                                    start: s as u32,
                                    end: (s + lens[j]) as u32,
                                };
                            }
                        }
                    }
                    for sp in m["fat_special"].as_array().ok_or("fat_special")? {
                        let id = get_usize(sp, "id")?;
                        let fe = if let Some(of) = sp.get("of").and_then(Value::as_u64) {
                            let s = at(of as usize)? + get_usize(sp, "rel")?;
                            FatEntry {
                                start: s as u32,
                                end: (s + get_usize(sp, "len")?) as u32,
                            }
                        } else if let Some(a) = sp.get("at").and_then(Value::as_u64) {
                            let s = at(a as usize)? as u32;
                            FatEntry { start: s, end: s }
                        } else {
                            FatEntry {
                                start: get_u64(sp, "start")? as u32,
                                end: get_u64(sp, "end")? as u32,
                            }
                        };
                        *e.get_mut(id).ok_or("FAT id out of range")? = fe;
                    }
                    let s = at(i)?;
                    let b = Fat { entries: e.clone() }.to_bytes();
                    image[s..s + b.len()].copy_from_slice(&b);
                    fat_entries = Some(e);
                }
                Some("ovt") => {
                    let mut recs = Vec::new();
                    for x in r["records"].as_array().ok_or("ovt records")? {
                        let mut e = ovt_from_json(x)?;
                        if e.is_compressed() {
                            if let Some(&n) = self.ovt_updates.get(&e.file_id) {
                                e.compressed_size = n;
                            }
                        }
                        recs.push(e);
                    }
                    let b = table_to_bytes(&recs).map_err(|e| e.to_string())?;
                    let s = at(i)?;
                    image[s..s + b.len()].copy_from_slice(&b);
                }
                _ => {}
            }
        }
        let _ = fat_entries;
        // 6. Header fields and checksums.
        let hdr_len = lens[0];
        let mut hdr = image[..hdr_len].to_vec();
        let derived: Vec<&str> = regions[0]["derived"]
            .as_array()
            .ok_or("header derived list")?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let find = |kind: &str, extra: Option<(&str, &Value)>| -> Option<usize> {
            regions
                .iter()
                .position(|r| r["kind"] == kind && extra.is_none_or(|(k, val)| &r[k] == val))
        };
        let set_region = |hdr: &mut Vec<u8>,
                          off_at: usize,
                          size_at: usize,
                          i: Option<usize>|
         -> Result<(), String> {
            let i = i.ok_or("header field names a missing region")?;
            put_u32(hdr, off_at, at(i)? as u32);
            put_u32(hdr, size_at, lens[i] as u32);
            Ok(())
        };
        for d in &derived {
            match *d {
                "arm9_size" | "arm7_size" | "secure_crc" | "logo_crc" | "header_crc" => {}
                "arm9_rom_offset" => {
                    set_region(&mut hdr, ARM9_ROM_OFFSET, ARM9_SIZE, find("arm9", None))?
                }
                "arm7_rom_offset" => {
                    set_region(&mut hdr, ARM7_ROM_OFFSET, ARM7_SIZE, find("arm7", None))?
                }
                "fnt" => set_region(&mut hdr, FNT_REGION, FNT_REGION + 4, find("fnt", None))?,
                "fat" => set_region(&mut hdr, FAT_REGION, FAT_REGION + 4, find("fat", None))?,
                "ovt9" => set_region(
                    &mut hdr,
                    OVT9_REGION,
                    OVT9_REGION + 4,
                    find("ovt", Some(("proc", &json!(9)))),
                )?,
                "ovt7" => set_region(
                    &mut hdr,
                    OVT7_REGION,
                    OVT7_REGION + 4,
                    find("ovt", Some(("proc", &json!(7)))),
                )?,
                "banner_offset" => {
                    let i = find("banner", None).ok_or("no banner region")?;
                    put_u32(&mut hdr, BANNER_OFFSET, at(i)? as u32);
                }
                "rom_size" => {
                    let rs = &m["rom_size"];
                    let v = match rs.get("end_of").and_then(Value::as_u64) {
                        Some(i) => at(i as usize)? + lens[i as usize],
                        None => at(get_usize(rs, "start_of")?)?,
                    };
                    put_u32(&mut hdr, ROM_SIZE, v as u32);
                }
                twl @ ("arm9i" | "arm7i" | "digest1" | "digest2") => {
                    let (o, s) = match twl {
                        "arm9i" => (TWL_ARM9I_OFFSET, TWL_ARM9I_SIZE),
                        "arm7i" => (TWL_ARM7I_OFFSET, TWL_ARM7I_SIZE),
                        "digest1" => (TWL_DIGEST1, TWL_DIGEST1 + 4),
                        _ => (TWL_DIGEST2, TWL_DIGEST2 + 4),
                    };
                    set_region(&mut hdr, o, s, find("twl", Some(("name", &json!(twl)))))?;
                }
                other => return Err(format!("manifest: unknown derived header field {other:?}")),
            }
        }
        if derived.contains(&"secure_crc") {
            let crc = ndskit::banner::crc16(image.get(SECURE_AREA).ok_or("no secure area")?);
            put_u16(&mut hdr, SECURE_CRC, crc);
        }
        if derived.contains(&"logo_crc") {
            let crc = ndskit::banner::crc16(&hdr[0xC0..LOGO_CRC]);
            put_u16(&mut hdr, LOGO_CRC, crc);
        }
        if derived.contains(&"header_crc") {
            let crc = ndskit::rom::header_crc16(&hdr);
            put_u16(&mut hdr, HEADER_CRC, crc);
        }
        image[..hdr_len].copy_from_slice(&hdr);
        if m["twl"] == json!(true) && self.level == Level::Two && self.rom_depth == 1 {
            self.stats.notes.push(
                "TWL: digest tables, static digests and the header signature are carried, not recomputed"
                    .into(),
            );
        }
        if self.rom_depth == 1 {
            self.stats.placements = regions
                .iter()
                .enumerate()
                .filter_map(|(i, r)| starts[i].map(|s| (s, s + lens[i], label(r))))
                .collect();
        }
        Ok(image)
    }
}

/// A region's label for logs: its kind, plus the file path or table name.
pub fn label(r: &Value) -> String {
    let kind = r["kind"].as_str().unwrap_or("?");
    let detail = r["node"]
        .get("path")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| r.get("name").and_then(Value::as_str).map(str::to_owned))
        .or_else(|| r.get("proc").map(|p| format!("arm{p}")));
    match detail {
        Some(d) => format!("{kind} {d}"),
        None => kind.to_string(),
    }
}
