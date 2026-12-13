//! Golden-corpus tests over real saves (see `CONVENTIONS.md`, "Corpus tests").
//!
//! One key per container family: `save-block-journal`, `save-slot-records`,
//! `save-copy-pair-records`, `save-crc-chained-blocks`, `save-flash-directory`. Each
//! sample is a save image; its field map is a companion file named by `args.map` (and
//! listed in `args.curation_files`). A sample may carry `args.recipe` — a base sample and
//! the field edits, raw pokes and fixes that turn it into this one — which the digest
//! replays and compares byte for byte.
//!
//! The digest records: detection, the verification verdict and per-unit states, the
//! byte-identical rewrite, every field's value with its covering checksums and value
//! rule, hashes of the decoded unit contents, the fix-then-verify round trip, a probe
//! sweep (bytes flipped without a fix must be rejected; with a fix, accepted unless they
//! hit a signature or other value check), and the recipe outcome. Skips unless
//! `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::{BTreeMap, BTreeSet};

use formatkit_corpus_test::{corpus_root, hash_bytes, with_file_hash, Args, Digest};
use nds_save::{FieldId, FieldMap, SaveFormat, UnitState, Value, Verdict};
use serde_json::{json, Value as Json};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn companion(key: &str, name: &str) -> formatkit_core::Result<Vec<u8>> {
    let path = corpus_root(&format!("{key} companion"))
        .ok_or_else(|| malformed("corpus", "no corpus configured"))?
        .join(key)
        .join(name);
    std::fs::read(&path).map_err(|e| malformed(name, e))
}

fn value_json(v: &Value) -> Json {
    match v {
        Value::Bytes(b) if b.len() > 16 => json!({"len": b.len(), "sha256": hash_bytes(b)}),
        v => v.to_json(),
    }
}

/// Apply a recipe step list to `data`.
fn replay(fmt: &dyn SaveFormat, data: &mut [u8], steps: &[Json]) -> formatkit_core::Result<()> {
    for s in steps {
        if let Some(id) = s.get("set").and_then(Json::as_str) {
            let id = FieldId::parse(id)?;
            let f = fmt
                .field(&id.path)
                .ok_or_else(|| malformed("recipe", format!("no field {}", id.path)))?;
            let v = Value::from_json(
                f.ty,
                s.get("value")
                    .ok_or_else(|| malformed("recipe", "set without value"))?,
            )?;
            fmt.set(data, &id, &v)?;
        } else if s.get("fix").and_then(Json::as_bool) == Some(true) {
            fmt.fix(data)?;
        } else if let Some(at) = s.get("poke").and_then(Json::as_u64) {
            let hex = s
                .get("hex")
                .and_then(Json::as_str)
                .ok_or_else(|| malformed("recipe", "poke without hex"))?;
            let bytes: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
                .collect::<Result<_, _>>()
                .map_err(|e| malformed("recipe", e))?;
            let at = at as usize;
            formatkit_core::bytes_at_mut(data, at, bytes.len())?.copy_from_slice(&bytes);
        } else {
            return Err(malformed("recipe", format!("unknown step {s}")));
        }
    }
    Ok(())
}

struct SaveSubject {
    key: &'static str,
}

impl Digest for SaveSubject {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<Json> {
        let map_name = args
            .str("map")
            .ok_or_else(|| malformed("args", "no field map (a companion, not a save)"))?;
        let map = FieldMap::from_json_str(
            std::str::from_utf8(&companion(self.key, map_name)?)
                .map_err(|e| malformed("map", e))?,
        )?;
        if format!("save-{}", map.family.name()) != self.key {
            return Err(malformed(
                "map",
                format!("family {} under {}", map.family.name(), self.key),
            ));
        }
        let fmt = map.open()?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("family:{}", map.family.name()));

        let det = fmt.detect(bytes);
        coverage.insert(format!(
            "detect:{}",
            if det.matched { "match" } else { "no-match" }
        ));

        let report = fmt.verify(bytes);
        coverage.insert(format!("verdict:{}", report.verdict.label()));
        for u in &report.units {
            coverage.insert(format!("unit:{}", u.state.label()));
            if u.state == UnitState::Valid && !u.selected {
                coverage.insert("unit:valid-not-selected".into());
            }
        }
        for (_, c) in report.checks() {
            coverage.insert(format!("check:{}", c.kind.label()));
            if !c.ok {
                coverage.insert(format!("check-failed:{}", c.kind.label()));
            }
        }

        let rewritten = fmt.rewrite(bytes)?;
        let roundtrip_ok = rewritten == bytes;
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }

        let mut fields = BTreeMap::new();
        let mut unchecked = Vec::new();
        for st in fmt.field_status(bytes, &report) {
            if st.rule.is_none() {
                unchecked.push(st.id.to_string());
            }
            if st.checksums.is_empty() {
                coverage.insert("field:no-checksum".into());
            }
            fields.insert(
                st.id.to_string(),
                json!({
                    "at": st.at,
                    "value": value_json(&st.value),
                    "checksums": st.checksums,
                    "rule": st.rule.is_some(),
                }),
            );
        }
        let contents: BTreeMap<String, String> = fmt
            .contents(bytes)
            .into_iter()
            .map(|(k, v)| (k, hash_bytes(&v)))
            .collect();

        // Fix, then verify and rewrite the fixed image.
        let mut fixed = bytes.to_vec();
        let changed = fmt.fix(&mut fixed)?;
        let after = fmt.verify(&fixed);
        let mut again = fixed.clone();
        let idempotent = fmt.fix(&mut again)?.is_empty() && again == fixed;
        let fixed_roundtrip = fmt.rewrite(&fixed)? == fixed;
        coverage.insert(
            if changed.is_empty() {
                "fix:noop"
            } else {
                "fix:changes"
            }
            .into(),
        );
        let fix = json!({
            "changed": changed,
            "verdict": after.verdict.label(),
            "failures": after.failures(),
            "idempotent": idempotent,
            "roundtrip_ok": fixed_roundtrip,
            "hash": hash_bytes(&fixed),
        });

        // Probe sweep over the units the reader loads (only on a valid image).
        let sweep = if report.ok() {
            let mut probes = 0u32;
            let mut rejected = 0u32;
            let mut accepted_fixed = 0u32;
            for u in report
                .units
                .iter()
                .filter(|u| u.selected && u.state == UnitState::Valid)
            {
                let len = u.span.len();
                if len == 0 {
                    continue;
                }
                let n = len.min(16);
                for at in [u.span.start, u.span.start + (len - n) / 2, u.span.end - n] {
                    let mut m = bytes.to_vec();
                    m[at..at + n].iter_mut().for_each(|b| *b ^= 0xFF);
                    probes += 1;
                    if fmt.verify(&m).verdict != Verdict::Valid {
                        rejected += 1;
                    }
                    fmt.fix(&mut m)?;
                    if fmt.verify(&m).ok() {
                        accepted_fixed += 1;
                    }
                }
            }
            json!({"probes": probes, "rejected_unfixed": rejected, "accepted_fixed": accepted_fixed})
        } else {
            Json::Null
        };

        let recipe = match args.get("recipe") {
            None => Json::Null,
            Some(r) => {
                let base = r
                    .get("base")
                    .and_then(Json::as_str)
                    .ok_or_else(|| malformed("recipe", "no base"))?;
                let mut data = companion(self.key, base)?;
                let steps = r
                    .get("steps")
                    .and_then(Json::as_array)
                    .ok_or_else(|| malformed("recipe", "no steps"))?;
                replay(fmt.as_ref(), &mut data, steps)?;
                let matches = data == bytes;
                coverage.insert(
                    if matches {
                        "recipe:reproduces"
                    } else {
                        "recipe:differs"
                    }
                    .into(),
                );
                json!({"steps": steps.len(), "matches": matches})
            }
        };

        with_file_hash(
            json!({
                "coverage": coverage,
                "detect": {"matched": det.matched, "score": det.score},
                "verdict": report.verdict.label(),
                "units": report.units.iter().map(|u| json!([u.name, u.state.label(), u.selected])).collect::<Vec<_>>(),
                "failures": report.failures(),
                "notes": report.notes,
                "roundtrip_ok": roundtrip_ok,
                "fields": fields,
                "unchecked": unchecked,
                "contents": contents,
                "fix": fix,
                "sweep": sweep,
                "recipe": recipe,
            }),
            bytes,
        )
    }
}

#[test]
fn save_block_journal_matches_spec() {
    formatkit_corpus_test::run_dir(
        "save-block-journal",
        &SaveSubject {
            key: "save-block-journal",
        },
    );
}

#[test]
fn save_slot_records_matches_spec() {
    formatkit_corpus_test::run_dir(
        "save-slot-records",
        &SaveSubject {
            key: "save-slot-records",
        },
    );
}

#[test]
fn save_copy_pair_records_matches_spec() {
    formatkit_corpus_test::run_dir(
        "save-copy-pair-records",
        &SaveSubject {
            key: "save-copy-pair-records",
        },
    );
}

#[test]
fn save_crc_chained_blocks_matches_spec() {
    formatkit_corpus_test::run_dir(
        "save-crc-chained-blocks",
        &SaveSubject {
            key: "save-crc-chained-blocks",
        },
    );
}

#[test]
fn save_flash_directory_matches_spec() {
    formatkit_corpus_test::run_dir(
        "save-flash-directory",
        &SaveSubject {
            key: "save-flash-directory",
        },
    );
}

/// `save-def-checksums`: real saves checked against a declarative definition
/// (`ndskit.save-def/1`, companion file `args.def`) whose checksums use the kit extensions
/// (bit-serial CRCs, weighted sums, lookup2, SHA-1/HMAC-SHA1, stride-0 sums, conditions,
/// any-of copies, repeats). The digest records every checksum and group finding, the stored
/// and expected bytes of each checksum in force, a flip probe per checksum in force (the
/// flipped image must fail that checksum, or leave its group passing through another copy),
/// and the fix round trip (each probe, fixed, verifies again).
struct DefSubject;

impl Digest for DefSubject {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<Json> {
        use nds_save::def::SaveDef;
        let name = args
            .str("def")
            .ok_or_else(|| malformed("args", "no definition (a companion, not a save)"))?;
        let text = companion("save-def-checksums", name)?;
        let def =
            SaveDef::from_json_str(std::str::from_utf8(&text).map_err(|e| malformed("def", e))?)?;
        let mut coverage = BTreeSet::new();
        for (_, e) in def.checksum_impl.as_object().into_iter().flatten() {
            if let Some(k) = e.get("kind").and_then(Json::as_str) {
                coverage.insert(format!("kind:{k}"));
            }
            for r in [
                "active_if",
                "any_of",
                "newest",
                "reject_computed",
                "covered_end_from",
                "relative_to",
                "repeat",
                "stored_bit",
            ] {
                if e.get(r).is_some() {
                    coverage.insert(format!("rule:{r}"));
                }
            }
        }
        let report = def.check(bytes);
        coverage.insert(format!("ok:{}", report.ok()));
        let mut checksums = BTreeMap::new();
        let mut in_force = Vec::new();
        for k in &def.checksums {
            if k.imp == nds_save::def::Impl::Container {
                continue;
            }
            let o = k.outcome(bytes)?;
            coverage.insert(if o.active {
                "checksum:in-force".to_string()
            } else {
                "checksum:not-in-force".to_string()
            });
            if o.active {
                in_force.push(k);
            }
            checksums.insert(
                k.id.clone(),
                json!({"active": o.active, "ok": o.ok(), "stored": hash_bytes(&o.stored),
                       "expected": hash_bytes(&o.expected)}),
            );
        }
        let groups: BTreeMap<String, Json> = report
            .findings
            .iter()
            .filter(|f| f.kind == "group")
            .map(|f| (f.name.clone(), json!({"ok": f.ok, "detail": f.detail})))
            .collect();
        if !groups.is_empty() {
            coverage.insert("group".into());
        }
        // one flip per checksum in force: the first covered byte outside its stored
        // field. The *resolved* ranges (after `covered_end_from` / `relative_to`), not
        // the declared ones, so a pointer-relative checksum's probe lands inside the
        // bytes it actually covers instead of flipping an unrelated byte.
        let mut probes = Vec::new();
        for k in in_force {
            let (covered, stored_offset) = k.resolved_ranges(bytes)?;
            let at = covered.iter().flat_map(|r| r.clone()).find(|&i| {
                !(stored_offset..stored_offset + k.stored_width + 1).contains(&i)
            });
            let Some(at) = at else { continue };
            let mut m = bytes.to_vec();
            m[at] ^= 0x01;
            let broke = !def.check(&m).ok();
            let mut fixed = m.clone();
            let fix_ok = def.fix(&mut fixed).is_ok() && def.check(&fixed).ok();
            // fix(fix(x)) == fix(x): a second fix must touch nothing. An oscillating
            // any-of alternative (the bug af895c9/C6 fixed) would fail exactly this.
            let mut twice = fixed.clone();
            let idempotent = fix_ok
                && def.fix(&mut twice).is_ok_and(|changed| changed.is_empty())
                && twice == fixed;
            if fix_ok {
                assert!(
                    idempotent,
                    "{}: probe at 0x{at:x}, fixed once, is not a fixpoint (fix(fix(x)) != fix(x))",
                    k.id
                );
            }
            if broke {
                coverage.insert("probe:rejected".into());
            }
            probes.push(json!({"id": k.id, "at": at, "rejected": broke, "fix_verifies": fix_ok,
                                "fix_idempotent": idempotent}));
        }
        with_file_hash(
            json!({
                "coverage": coverage.into_iter().collect::<Vec<_>>(),
                "ok": report.ok(),
                "failures": report.failures(),
                "checksums": checksums,
                "groups": groups,
                "probes": probes,
            }),
            bytes,
        )
    }
}

#[test]
fn save_def_checksums_matches_spec() {
    formatkit_corpus_test::run_dir("save-def-checksums", &DefSubject);
}
