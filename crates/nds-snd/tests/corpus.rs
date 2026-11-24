//! Golden-corpus tests over real sound data (see `CONVENTIONS.md`, "Corpus tests").
//!
//! Keys:
//! - `snd-sdat`: sound archives — section and file counts, `FILE` layout, symbol-lookup
//!   consistency, member signatures and member round trips, and the archive's JSON.
//! - `snd-sseq`: sequences — decoded item statistics, command kinds, and the exported
//!   Standard MIDI File bytes.
//! - `snd-ssar`: sequence archives — per-entry MIDI exports.
//! - `snd-sbnk`: instrument banks — instrument kinds, record placement and orphaned
//!   records, and the bank's JSON.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest, HashStream};
use nds_snd::sdat::FileLayout;
use nds_snd::{midi, sbnk, Command, Sbnk, Sdat, SeqData, SeqItem, Ssar, Sseq};
use serde_json::json;

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn command_kind(c: &Command) -> String {
    match c {
        Command::Note { .. } => "note".into(),
        Command::Wait(_) => "wait".into(),
        Command::Program(_) => "prg".into(),
        Command::OpenTrack { .. } => "opentrack".into(),
        Command::Jump(_) => "jump".into(),
        Command::Call(_) => "call".into(),
        Command::If(inner) => format!("if-{}", command_kind(inner)),
        Command::Var { op, .. } => op.mml().to_owned(),
        Command::Param { op, .. } => op.mml().to_owned(),
        Command::LoopEnd => "loop_end".into(),
        Command::Return => "ret".into(),
        Command::AllocTrack(_) => "alloctrack".into(),
        Command::Fin => "fin".into(),
    }
}

/// Item statistics of a sequence data block, adding coverage atoms as it goes.
fn seq_stats(d: &SeqData, coverage: &mut BTreeSet<String>) -> serde_json::Value {
    let (mut commands, mut unreachable, mut raw, mut raw_nonzero) =
        (0usize, 0usize, 0usize, 0usize);
    for item in &d.items {
        match item {
            SeqItem::Command { command, .. } => {
                commands += 1;
                coverage.insert(format!("cmd:{}", command_kind(command)));
            }
            SeqItem::Unreachable { command, .. } => {
                unreachable += 1;
                coverage.insert(format!("unreachable:{}", command_kind(command)));
            }
            SeqItem::Raw { bytes, .. } => {
                raw += 1;
                // Unreachable `fin`s (after a jump) and zero padding are the expected kind.
                let fins = bytes.iter().take_while(|&&b| b == 0xff).count();
                if bytes[fins..].iter().any(|&b| b != 0) {
                    raw_nonzero += 1;
                    coverage.insert("raw:other".into());
                } else {
                    coverage.insert("raw:fin-or-padding".into());
                }
            }
        }
    }
    json!({
        "len": d.len,
        "commands": commands,
        "unreachable": unreachable,
        "raw_regions": raw,
        "raw_nonzero": raw_nonzero,
    })
}

struct SdatSubject;

impl Digest for SdatSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let sdat = Sdat::parse(bytes).map_err(|e| malformed("parse", e))?;
        let out = sdat.to_bytes().map_err(|e| malformed("write", e))?;
        let roundtrip_ok = out == bytes;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("version:{:#06x}", sdat.version));
        let layout = match &sdat.file_layout {
            FileLayout::Aligned(a) => format!("aligned-{a}"),
            FileLayout::Explicit { .. } => "explicit".into(),
        };
        coverage.insert(format!("layout:{layout}"));
        coverage.insert(format!(
            "symbols:{}",
            if sdat.symbols.is_some() {
                "present"
            } else {
                "absent"
            }
        ));
        if !sdat.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        if !sdat.header_reserved.iter().all(|&b| b == 0) {
            coverage.insert("header:reserved-nonzero".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }

        let mut signatures: BTreeMap<String, usize> = BTreeMap::new();
        let (mut member_ok, mut member_differs, mut member_rejected) = (0usize, 0usize, 0usize);
        let mut members = HashStream::new();
        for f in &sdat.files {
            let sig = f
                .data
                .get(..4)
                .map(|s| {
                    if s.iter().all(|b| b.is_ascii_alphanumeric()) {
                        String::from_utf8_lossy(s).into_owned()
                    } else {
                        "other".into()
                    }
                })
                .unwrap_or_else(|| "short".into());
            *signatures.entry(sig.clone()).or_default() += 1;
            let rt = match sig.as_str() {
                "SSEQ" => Some(Sseq::parse(&f.data).and_then(|s| s.to_bytes())),
                "SSAR" => Some(Ssar::parse(&f.data).and_then(|s| s.to_bytes())),
                "SBNK" => Some(Sbnk::parse(&f.data).and_then(|s| s.to_bytes())),
                _ => None,
            };
            match rt {
                Some(Ok(b)) if b == f.data => member_ok += 1,
                Some(Ok(_)) => {
                    member_differs += 1;
                    coverage.insert(format!("member:{sig}-roundtrip-differs"));
                }
                Some(Err(_)) => {
                    member_rejected += 1;
                    coverage.insert(format!("member:{sig}-rejected"));
                }
                None => {}
            }
            coverage.insert(format!("member:{sig}"));
            members.update(hash_bytes(&f.data).as_bytes());
        }

        let mut named = 0usize;
        let mut lookup_mismatches = 0usize;
        for e in sdat.entries() {
            if let (Some(n), Some(_)) = (&e.name, e.file_id) {
                named += 1;
                let found = sdat
                    .lookup(e.section, n)
                    .and_then(|i| sdat.file_of(e.section, i));
                if found != sdat.file_of(e.section, e.index) {
                    lookup_mismatches += 1;
                }
            }
        }
        if lookup_mismatches > 0 {
            coverage.insert("symbols:duplicate-names".into());
        }
        let i = &sdat.info;
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "version": sdat.version,
                "layout": layout,
                "symbols": sdat.symbols.is_some(),
                "sections": {
                    "seqs": i.seqs.len(),
                    "seq_arcs": i.seq_arcs.len(),
                    "banks": i.banks.len(),
                    "wave_arcs": i.wave_arcs.len(),
                    "players": i.players.len(),
                    "groups": i.groups.len(),
                    "strm_players": i.strm_players.len(),
                    "strms": i.strms.len(),
                },
                "files": sdat.files.len(),
                "entries": sdat.entries().len(),
                "named_entries": named,
                "lookup_mismatches": lookup_mismatches,
                "member_signatures": signatures,
                "member_roundtrip": {
                    "ok": member_ok,
                    "differs": member_differs,
                    "rejected": member_rejected,
                },
                "members_hash": members.finish(),
                "trailing_len": sdat.trailing.len(),
                "json_hash": hash_bytes(sdat.to_json().to_string().as_bytes()),
            }),
            bytes,
        )
    }
}

struct SseqSubject;

impl Digest for SseqSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let s = Sseq::parse(bytes).map_err(|e| malformed("parse", e))?;
        let out = s.to_bytes().map_err(|e| malformed("write", e))?;
        let roundtrip_ok = out == bytes;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("version:{:#06x}", s.version));
        if !s.gap.is_empty() {
            coverage.insert("framing:gap".into());
        }
        if !s.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let stats = seq_stats(&s.data, &mut coverage);
        let smf = midi::sseq_to_smf(&s).map_err(|e| malformed("midi", e))?;
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "version": s.version,
                "seq": stats,
                "gap_len": s.gap.len(),
                "trailing_len": s.trailing.len(),
                "midi_len": smf.len(),
                "midi_hash": hash_bytes(&smf),
            }),
            bytes,
        )
    }
}

struct SsarSubject;

impl Digest for SsarSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let s = Ssar::parse(bytes).map_err(|e| malformed("parse", e))?;
        let out = s.to_bytes().map_err(|e| malformed("write", e))?;
        let roundtrip_ok = out == bytes;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("version:{:#06x}", s.version));
        if !s.gap.is_empty() {
            coverage.insert("framing:gap".into());
        }
        if !s.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let stats = seq_stats(&s.data, &mut coverage);
        let mut midi_hashes = Vec::with_capacity(s.entries.len());
        for (i, e) in s.entries.iter().enumerate() {
            if e.offset.is_some() {
                let smf = midi::ssar_to_smf(&s, i).map_err(|e| malformed("midi", e))?;
                midi_hashes.push(serde_json::Value::String(hash_bytes(&smf)));
            } else {
                coverage.insert("entry:empty".into());
                midi_hashes.push(serde_json::Value::Null);
            }
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "version": s.version,
                "entries": s.entries.len(),
                "seq": stats,
                "midi_hashes": midi_hashes,
                "json_hash": hash_bytes(s.to_json(None).to_string().as_bytes()),
            }),
            bytes,
        )
    }
}

struct SbnkSubject;

impl Digest for SbnkSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let s = Sbnk::parse(bytes).map_err(|e| malformed("parse", e))?;
        let out = s.to_bytes().map_err(|e| malformed("write", e))?;
        let roundtrip_ok = out == bytes;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("version:{:#06x}", s.version));
        let placement = if s.placement == s.canonical_placement() {
            "canonical"
        } else {
            let slots: HashSet<_> = s.placement.iter().flatten().collect();
            if slots.len() < s.placement.iter().flatten().count() {
                "shared"
            } else {
                "reordered"
            }
        };
        coverage.insert(format!("placement:{placement}"));
        let orphans = s.gaps.iter().filter(|g| !g.is_empty()).count();
        if orphans > 0 {
            coverage.insert("records:orphaned".into());
        }
        if s.tail.len() != s.canonical_tail_len() {
            coverage.insert("tail:noncanonical".into());
        }
        if !s.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let mut kinds: BTreeMap<&'static str, usize> = BTreeMap::new();
        for inst in &s.instruments {
            let k = match inst {
                nds_snd::sbnk::Instrument::Invalid { .. } => "invalid",
                nds_snd::sbnk::Instrument::DrumSet { .. } => "drum-set",
                nds_snd::sbnk::Instrument::KeySplit { .. } => "key-split",
                nds_snd::sbnk::Instrument::Single { kind, .. } => sbnk::type_name(*kind),
            };
            *kinds.entry(k).or_default() += 1;
            coverage.insert(format!("inst:{k}"));
            for (_, _, kind, _) in inst.regions() {
                coverage.insert(format!("region:{}", sbnk::type_name(kind)));
            }
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "version": s.version,
                "instruments": s.instruments.len(),
                "kinds": kinds,
                "placement": placement,
                "orphaned_records": orphans,
                "tail_len": s.tail.len(),
                "trailing_len": s.trailing.len(),
                "json_hash": hash_bytes(s.to_json(None).to_string().as_bytes()),
            }),
            bytes,
        )
    }
}

#[test]
fn snd_sdat_matches_spec() {
    formatkit_corpus_test::run_dir("snd-sdat", &SdatSubject);
}

#[test]
fn snd_sseq_matches_spec() {
    formatkit_corpus_test::run_dir("snd-sseq", &SseqSubject);
}

#[test]
fn snd_ssar_matches_spec() {
    formatkit_corpus_test::run_dir("snd-ssar", &SsarSubject);
}

#[test]
fn snd_sbnk_matches_spec() {
    formatkit_corpus_test::run_dir("snd-sbnk", &SbnkSubject);
}
