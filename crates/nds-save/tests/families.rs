//! Synthetic images for every family: byte-exact rewrite, and mutations that mirror how
//! readers of each family accept or reject a save (a broken checksum is detected; a
//! fixed checksum makes a payload edit acceptable; value-checked header fields stay
//! rejected after a fix; tolerated fields are reported as unchecked; redundancy picks
//! the copy a reader would load).

use nds_save::{FieldId, FieldMap, SaveFormat, UnitState, Value, Verdict};
use serde_json::{json, Value as Json};

fn open(map: Json) -> Box<dyn SaveFormat> {
    FieldMap::from_json(&map).unwrap().open().unwrap()
}

fn id(s: &str) -> FieldId {
    FieldId::parse(s).unwrap()
}

fn set(f: &dyn SaveFormat, d: &mut [u8], field: &str, v: Value) {
    f.set(d, &id(field), &v).unwrap();
}

fn get(f: &dyn SaveFormat, d: &[u8], field: &str) -> Value {
    f.get(d, &id(field)).unwrap()
}

fn fixed(f: &dyn SaveFormat, d: &[u8]) -> Vec<u8> {
    let mut d = d.to_vec();
    f.fix(&mut d).unwrap();
    d
}

fn assert_rewrites(f: &dyn SaveFormat, d: &[u8]) {
    assert_eq!(f.rewrite(d).unwrap(), d, "rewrite must be byte-identical");
}

fn rule_of(f: &dyn SaveFormat, d: &[u8], field: &str) -> Option<String> {
    let r = f.verify(d);
    f.field_status(d, &r)
        .into_iter()
        .find(|s| s.id.to_string() == field)
        .unwrap()
        .rule
}

// ---------------------------------------------------------------------------------------
// Block journal

const BB: usize = 512;
const NB: usize = 4;
const LEN_AT: usize = 16 + 4 * NB;
const DATA_AT: usize = LEN_AT + 2;
const MAP_AT: usize = BB - 1 - NB;

fn journal_map() -> Json {
    json!({
        "schema": "ndskit.save-map/1",
        "family": "block-journal",
        "device": {"bytes": BB * NB},
        "layout": {"block_bytes": BB, "blocks": NB, "magic": {"ascii": "JRNL"}, "version": 7,
                   "toggles": [0x55, 0xAA], "block_map_file": 0},
        "fields": [{"path": "opts.value", "region": "file:0", "offset": 4, "type": "u32"},
                   {"path": "opts.name", "region": "file:0", "offset": 8, "type": "text[8]"}]
    })
}

fn journal_block(d: &mut [u8], n: usize, counter: u32, map: [u8; NB], fill: u8) {
    let b = &mut d[n * BB..(n + 1) * BB];
    b.fill(0);
    b[..4].copy_from_slice(b"JRNL");
    b[4] = 0xAA;
    b[5] = 7;
    b[8..12].copy_from_slice(&counter.to_le_bytes());
    b[12] = 0; // chunk
    b[13] = 0; // file
    b[LEN_AT..LEN_AT + 2].copy_from_slice(&20u16.to_le_bytes());
    for (i, x) in b[DATA_AT..DATA_AT + 20].iter_mut().enumerate() {
        *x = fill.wrapping_add(i as u8);
    }
    b[MAP_AT..MAP_AT + NB].copy_from_slice(&map);
    b[BB - 1] = 0x55;
}

fn journal() -> (Box<dyn SaveFormat>, Vec<u8>) {
    let f = open(journal_map());
    let mut d = vec![0xFFu8; BB * NB];
    journal_block(&mut d, 1, 3, [0xFF, 0, 0xFF, 0xFF], 0x10);
    let d = fixed(f.as_ref(), &d);
    (f, d)
}

#[test]
fn journal_verifies_and_rewrites() {
    let (f, d) = journal();
    let r = f.verify(&d);
    assert_eq!(r.verdict, Verdict::Valid, "{:?}", r.failures());
    assert!(f.detect(&d).matched);
    assert_rewrites(f.as_ref(), &d);
    assert_eq!(r.units[0].state, UnitState::Erased);
    assert!(r.units[1].selected);
    // The stored block sums to its own sum byte.
    let s = d[BB..2 * BB].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    assert_eq!(s, d[BB + 6]);
    assert_eq!(d[BB + 7], !d[BB + 6]);
    assert_eq!(get(f.as_ref(), &d, "opts.value"), Value::UInt(0x1716_1514));
    assert_eq!(f.contents(&d)[0].0, "file:0");
}

#[test]
fn journal_payload_edit_needs_the_fix() {
    let (f, d) = journal();
    let mut e = d.clone();
    set(f.as_ref(), &mut e, "opts.value", Value::UInt(76543));
    let r = f.verify(&e);
    assert_eq!(r.verdict, Verdict::Invalid);
    assert!(r.failures().iter().any(|x| x == "block1: sum"));
    let e = fixed(f.as_ref(), &e);
    assert_eq!(f.verify(&e).verdict, Verdict::Valid);
    assert_eq!(get(f.as_ref(), &e, "opts.value"), Value::UInt(76543));
    // Only the field and the sum pair changed.
    let diff: Vec<usize> = (0..d.len()).filter(|&i| d[i] != e[i]).collect();
    assert!(diff
        .iter()
        .all(|&i| i == BB + 6 || i == BB + 7 || (BB + DATA_AT + 4..BB + DATA_AT + 8).contains(&i)));
    assert_eq!(rule_of(f.as_ref(), &e, "opts.value"), None);
}

#[test]
fn journal_tolerated_header_fields_are_unchecked() {
    let (f, d) = journal();
    for (field, v) in [
        ("header.write_counter[0.0]", 5),
        ("header.data_length[0.0]", 12),
    ] {
        let mut e = d.clone();
        set(f.as_ref(), &mut e, field, Value::UInt(v));
        assert_eq!(f.verify(&e).verdict, Verdict::Invalid, "{field} unfixed");
        let e = fixed(f.as_ref(), &e);
        assert_eq!(f.verify(&e).verdict, Verdict::Valid, "{field} fixed");
        assert_eq!(rule_of(f.as_ref(), &e, field), None, "{field} is unchecked");
    }
}

#[test]
fn journal_value_checked_header_fields_reject_after_fix() {
    let (f, d) = journal();
    for (field, v) in [
        ("header.version[0.0]", 8u64),
        ("header.toggle[0.0]", 0x55),
        ("header.file_id[0.0]", 1),
        ("header.chunk_index[0.0]", 1),
    ] {
        assert!(
            rule_of(f.as_ref(), &d, field).is_some(),
            "{field} has a rule"
        );
        let mut e = d.clone();
        set(f.as_ref(), &mut e, field, Value::UInt(v));
        let e = fixed(f.as_ref(), &e);
        assert!(!f.verify(&e).ok(), "{field} := {v} must be rejected");
    }
    // A broken magic is no longer this layout at all, and fix leaves it alone.
    let mut e = d.clone();
    e[BB..BB + 4].copy_from_slice(b"XXXX");
    assert!(f.fix(&mut e).unwrap().is_empty());
    assert_eq!(f.verify(&e).verdict, Verdict::Unrecognised);
    assert!(!f.detect(&e).matched);
    // A raw flip of the sum byte is detected.
    let mut e = d.clone();
    e[BB + 6] ^= 1;
    assert_eq!(f.verify(&e).verdict, Verdict::Invalid);
}

#[test]
fn journal_newest_generation_wins() {
    let (f, mut d) = journal();
    // A newer copy of file 0 chunk 0 in block 2; its map frees block 1.
    journal_block(&mut d, 2, 4, [0xFF, 0xFF, 0, 0xFF], 0x40);
    let d = fixed(f.as_ref(), &d);
    let r = f.verify(&d);
    assert_eq!(r.verdict, Verdict::Valid, "{:?}", r.failures());
    assert_eq!(r.units[1].state, UnitState::Empty);
    assert!(r.units[2].selected);
    assert_eq!(get(f.as_ref(), &d, "opts.value"), Value::UInt(0x4746_4544));
    assert_rewrites(f.as_ref(), &d);
}

// ---------------------------------------------------------------------------------------
// Slot records

fn slots() -> (Box<dyn SaveFormat>, Vec<u8>) {
    let f = open(json!({
        "schema": "ndskit.save-map/1",
        "family": "slot-records",
        "layout": {"slots": 3, "stride": 64, "record_bytes": 48,
                   "signatures": [{"name": "magic", "offset": 0, "ascii": "SLOT"}],
                   "checksum": {"algorithm": "crc16-ccitt", "init": "0xffff", "field": 4,
                                "covers": [6, 48]}},
        "fields": [{"path": "rec.title", "region": "slot:*", "offset": 8, "type": "text[16]"},
                   {"path": "rec.flag", "region": "slot:*", "offset": 24, "bits": [3, 2],
                    "type": "u8"}]
    }));
    let mut d = vec![0u8; 192];
    for n in [0usize, 2] {
        d[n * 64..n * 64 + 4].copy_from_slice(b"SLOT");
        d[n * 64 + 8..n * 64 + 12].copy_from_slice(b"game");
    }
    d[64..128].fill(0xFF);
    let d = fixed(f.as_ref(), &d);
    (f, d)
}

#[test]
fn slots_verify_rewrite_and_edit() {
    let (f, d) = slots();
    let r = f.verify(&d);
    assert_eq!(r.verdict, Verdict::Valid);
    assert_eq!(r.units[1].state, UnitState::Erased);
    assert_rewrites(f.as_ref(), &d);
    assert_eq!(f.instances(&d, "slot:*"), vec!["0", "2"]);
    // The checksum is CRC-16/CCITT-FALSE of record bytes 6..48.
    let crc = u16::from_le_bytes([d[4], d[5]]);
    assert_eq!(crc, nds_save::checksum::crc16_ccitt(&d[6..48], 0xFFFF));

    let mut e = d.clone();
    set(
        f.as_ref(),
        &mut e,
        "rec.title[2]",
        Value::Text("other".into()),
    );
    set(f.as_ref(), &mut e, "rec.flag[2]", Value::UInt(3));
    assert_eq!(e[128 + 24], 0b11 << 3);
    let r = f.verify(&e);
    assert_eq!(r.verdict, Verdict::Invalid);
    assert_eq!(r.failures(), vec!["slot2: checksum"]);
    let e = fixed(f.as_ref(), &e);
    assert_eq!(f.verify(&e).verdict, Verdict::Valid);
    assert_eq!(
        get(f.as_ref(), &e, "rec.title[2]"),
        Value::Text("other".into())
    );
    assert!(
        f.get(&e, &id("rec.title[1]")).is_err(),
        "an empty slot has no fields"
    );
    assert!(
        f.get(&e, &id("rec.title")).is_err(),
        "an instanced field needs an instance"
    );
}

// ---------------------------------------------------------------------------------------
// Copy-pair records

fn copies() -> (Box<dyn SaveFormat>, Vec<u8>) {
    let f = open(json!({
        "schema": "ndskit.save-map/1",
        "family": "copy-pair-records",
        "layout": {"signature": {"offset": 0, "ascii": "CPRS"},
                   "copies": [{"name": "A", "offset": 4}, {"name": "B", "offset": 68}],
                   "copy_bytes": 64,
                   "records": [{"name": "head", "offset": 0, "payload": 4},
                               {"name": "data", "offset": 12, "payload": 40}]},
        "fields": [{"path": "data.flag", "region": "copy:*/data", "offset": 1, "type": "u8"}]
    }));
    let mut d = vec![0xFFu8; 132];
    d[..4].copy_from_slice(b"CPRS");
    // Fresh: every record unused, payloads left erased.
    for c in [4usize, 68] {
        for r in [0usize, 12] {
            d[c + r..c + r + 4].fill(0);
        }
    }
    (f, d)
}

#[test]
fn copies_fresh_save_is_valid_and_empty() {
    let (f, d) = copies();
    let r = f.verify(&d);
    assert_eq!(r.verdict, Verdict::Valid);
    assert!(r.units[1..].iter().all(|u| u.state == UnitState::Empty));
    assert_rewrites(f.as_ref(), &d);
    // Empty records read as zero-filled, and their sums are not checked.
    assert!(f
        .contents(&d)
        .iter()
        .all(|(_, p)| p.iter().all(|&b| b == 0)));
    let st = f.field_status(&d, &r);
    let flag = st
        .iter()
        .find(|s| s.id.to_string() == "data.flag[A]")
        .unwrap();
    assert!(flag.checksums.is_empty());
}

#[test]
fn copies_write_materialises_and_first_copy_wins() {
    let (f, d) = copies();
    let mut a = d.clone();
    set(f.as_ref(), &mut a, "data.flag[A]", Value::UInt(1));
    // Materialised: used = 1, payload zero-filled around the field.
    assert_eq!(get(f.as_ref(), &a, "data.used[A]"), Value::UInt(1));
    assert_eq!(&a[4 + 12 + 8..4 + 12 + 8 + 3], &[0, 1, 0]);
    assert_eq!(f.verify(&a).verdict, Verdict::Invalid, "sum not yet fixed");
    let a = fixed(f.as_ref(), &a);
    assert_eq!(get(f.as_ref(), &a, "data.sum[A]"), Value::UInt(2));
    assert_eq!(f.verify(&a).verdict, Verdict::Valid);

    // A empty, B written: the reader stays on A and ignores B.
    let mut b = d.clone();
    set(f.as_ref(), &mut b, "data.flag[B]", Value::UInt(1));
    let b = fixed(f.as_ref(), &b);
    let r = f.verify(&b);
    assert_eq!(r.verdict, Verdict::Valid);
    let unit = |name: &str| r.units.iter().find(|u| u.name == name).unwrap().clone();
    assert!(unit("A.data").selected && !unit("B.data").selected);
    assert_eq!(f.contents(&b)[1].0, "copy:A/data");

    // A damaged, B valid: B is loaded.
    let mut ab = d.clone();
    set(f.as_ref(), &mut ab, "data.flag[A]", Value::UInt(1));
    set(f.as_ref(), &mut ab, "data.flag[B]", Value::UInt(1));
    let mut ab = fixed(f.as_ref(), &ab);
    set(f.as_ref(), &mut ab, "data.sum[A]", Value::UInt(9));
    let r = f.verify(&ab);
    assert_eq!(r.verdict, Verdict::Recoverable);
    assert_eq!(f.contents(&ab)[1].0, "copy:B/data");

    // Both damaged: rejected.
    let mut bad = d.clone();
    set(f.as_ref(), &mut bad, "data.flag[A]", Value::UInt(1));
    set(f.as_ref(), &mut bad, "data.flag[B]", Value::UInt(1));
    assert_eq!(f.verify(&bad).verdict, Verdict::Invalid);
    assert_eq!(f.verify(&fixed(f.as_ref(), &bad)).verdict, Verdict::Valid);
}

// ---------------------------------------------------------------------------------------
// CRC-chained blocks

fn chain() -> (Box<dyn SaveFormat>, Vec<u8>) {
    let f = open(json!({
        "schema": "ndskit.save-map/1",
        "family": "crc-chained-blocks",
        "device": {"bytes": 128},
        "layout": {"signatures": [{"name": "head", "offset": 0, "hex": "48440001"},
                                  {"name": "tail", "offset": 124, "hex": "544c0001"}],
                   "checksum": {"algorithm": "crc16-ccitt", "init": "0x1d0f"},
                   "blocks": [{"crc_at": 4, "len": 18}, {"crc_at": 24, "len": 60},
                              {"crc_at": 86, "len": 36}]},
        "fields": [{"path": "b0.lang", "region": "block:0", "offset": 0, "bits": [7, 1],
                    "type": "bool"}]
    }));
    let mut d: Vec<u8> = (0..128u32).map(|i| (i * 7) as u8).collect();
    d[..4].copy_from_slice(&[0x48, 0x44, 0, 1]);
    d[124..].copy_from_slice(&[0x54, 0x4c, 0, 1]);
    let d = fixed(f.as_ref(), &d);
    (f, d)
}

#[test]
fn chain_every_region_is_covered() {
    let (f, d) = chain();
    assert_eq!(f.verify(&d).verdict, Verdict::Valid);
    assert_rewrites(f.as_ref(), &d);
    let crc = u16::from_le_bytes([d[4], d[5]]);
    assert_eq!(crc, nds_save::checksum::crc16_ccitt(&d[6..24], 0x1D0F));
    // XOR every 16-byte region without a fix: each is rejected.
    for at in (0..d.len()).step_by(16) {
        let mut e = d.clone();
        e[at..at + 16].iter_mut().for_each(|b| *b ^= 0xFF);
        assert!(!f.verify(&e).ok(), "region 0x{at:x} must be covered");
    }
    // A bit-field edit plus fix is accepted and touches one data bit and one CRC.
    let mut e = d.clone();
    let was = get(f.as_ref(), &e, "b0.lang");
    set(
        f.as_ref(),
        &mut e,
        "b0.lang",
        Value::Bool(was == Value::Bool(false)),
    );
    assert_eq!(e[6] ^ d[6], 0x80);
    assert!(!f.verify(&e).ok());
    let e = fixed(f.as_ref(), &e);
    assert!(f.verify(&e).ok());
    assert!((0..128).filter(|&i| d[i] != e[i]).count() <= 3);
    assert!(!f.detect(&d[..64]).matched);
}

// ---------------------------------------------------------------------------------------
// Flash directory

fn flash() -> (Box<dyn SaveFormat>, Vec<u8>) {
    let f = open(json!({
        "schema": "ndskit.save-map/1",
        "family": "flash-directory",
        "device": {"bytes": 4096},
        "layout": {"superblocks": [0, "0x400"], "superblock_bytes": "0x100",
                   "magic": {"ascii": "FSD0"}, "alloc_unit": "0x100"},
        "fields": [{"path": "cfg.mask", "region": "file:Alpha", "offset": 4, "type": "u32"},
                   {"path": "cfg.mask.bit1", "region": "file:Alpha", "offset": 4,
                    "bits": [1, 1], "type": "bool"}]
    }));
    let mut d = vec![0xFFu8; 4096];
    for sb in [0usize, 0x400] {
        d[sb..sb + 4].copy_from_slice(b"FSD0");
        d[sb + 8..sb + 12].copy_from_slice(&2u32.to_le_bytes());
        for (i, (name, used, unit)) in [("Alpha", 8u32, 8u32), ("Beta", 0, 9)].iter().enumerate() {
            let e = sb + 12 + 32 * i;
            d[e..e + 16].fill(0);
            d[e..e + name.len()].copy_from_slice(name.as_bytes());
            d[e + 16..e + 20].copy_from_slice(&used.to_le_bytes());
            d[e + 20..e + 24].copy_from_slice(&1u32.to_le_bytes());
            d[e + 24..e + 28].fill(0);
            d[e + 28..e + 32].copy_from_slice(&(0x0015_0000 | unit).to_le_bytes());
        }
    }
    d[0x800..0x808].copy_from_slice(&[1, 0, 0, 0, 0xFD, 0xFF, 0xFF, 0xFF]);
    let d = fixed(f.as_ref(), &d);
    (f, d)
}

#[test]
fn flash_directory_edit_fix_and_redundancy() {
    let (f, d) = flash();
    let r = f.verify(&d);
    assert_eq!(r.verdict, Verdict::Valid, "{:?}", r.failures());
    assert_rewrites(f.as_ref(), &d);
    assert_eq!(get(f.as_ref(), &d, "cfg.mask.bit1"), Value::Bool(false));
    assert_eq!(
        f.contents(&d),
        vec![("file:Alpha".into(), d[0x800..0x808].to_vec())]
    );

    let mut e = d.clone();
    set(f.as_ref(), &mut e, "cfg.mask.bit1", Value::Bool(true));
    assert_eq!(get(f.as_ref(), &e, "cfg.mask"), Value::UInt(0xFFFF_FFFF));
    let r = f.verify(&e);
    assert_eq!(r.verdict, Verdict::Invalid);
    assert_eq!(
        r.failures().len(),
        2,
        "both directory copies see the file CRC fail"
    );
    let e = fixed(f.as_ref(), &e);
    assert_eq!(f.verify(&e).verdict, Verdict::Valid);
    // Each superblock's entry and its own CRC were rewritten, nothing else.
    let diff: Vec<usize> = (0..d.len()).filter(|&i| d[i] != e[i]).collect();
    assert!(diff.iter().all(|&i| i == 0x804 || (i % 0x400) < 0x100));

    // One superblock damaged: the other is loaded.
    let mut s = e.clone();
    s[0x40] ^= 1;
    let r = f.verify(&s);
    assert_eq!(r.verdict, Verdict::Recoverable);
    assert!(r
        .units
        .iter()
        .any(|u| u.name == "superblock1" && u.selected));
    assert!(f.field("entry.crc").unwrap().rule.is_some());
}

#[test]
fn malformed_maps_are_errors() {
    let mut m = journal_map();
    m["layout"]["block_bytes"] = json!(16);
    assert!(FieldMap::from_json(&m).unwrap().open().is_err());
    let mut m = journal_map();
    m["schema"] = json!("other");
    assert!(FieldMap::from_json(&m).is_err());
    let mut m = journal_map();
    m["fields"][0]["type"] = json!("u128");
    assert!(FieldMap::from_json(&m).is_err());
    let mut m = journal_map();
    m["fields"][0]["path"] = json!("header.version");
    assert!(
        FieldMap::from_json(&m).unwrap().open().is_err(),
        "shadowing a family field"
    );
    // Short images never panic.
    let f = open(journal_map());
    assert_eq!(f.verify(&[0u8; 10]).verdict, Verdict::Unrecognised);
    assert!(f.rewrite(&[0u8; 10]).is_err());
}
