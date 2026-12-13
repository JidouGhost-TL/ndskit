//! Declarative definitions: guards, checksums, value rules, fix/synthesize, migration.

use nds_save::def::{migrate_map, SaveDef};
use nds_save::{FieldMap, Value};
use serde_json::json;

fn doc(checksums: serde_json::Value, impls: serde_json::Value) -> serde_json::Value {
    json!({
        "schema": "ndskit.save-def/1",
        "constraints": {
            "schema_version": "1.0", "platform": "nds", "title_key": "synthetic",
            "media": {"kind": "eeprom", "byte_size": 512, "endianness": "little",
                      "wrong_media_guards": [
                          {"kind": "size_check", "description": "512 bytes",
                           "evidence": [{"source": "decomp", "ref": "f @ 0x0"}]},
                          {"kind": "magic", "offset": 0, "expected_hex": "53415645",
                           "description": "SAVE", "evidence": [{"source": "decomp", "ref": "f @ 0x0"}]}]},
            "slots": [
                {"slot_id": "a", "offset": 0, "length": 256, "role": "primary", "mirror_of": null},
                {"slot_id": "b", "offset": 256, "length": 256, "role": "backup", "mirror_of": "a"}],
            "checksums": checksums,
            "fields": [
                {"name": "level", "slot_id": "a", "offset": 8, "width": 1, "encoding": "u8",
                 "constraints": {"min": 1, "max": 99}, "unlock_candidate": true,
                 "certainty": "verified", "evidence": [{"source": "decomp", "ref": "f @ 0x10"}]},
                {"name": "gold", "slot_id": "a", "offset": 10, "width": 4, "encoding": "u32",
                 "constraints": {"max": 999999}, "certainty": "plausible",
                 "evidence": [{"source": "natural_save", "ref": "0x0a"}]},
                {"name": "mode", "slot_id": "a", "offset": 14, "width": 1, "encoding": "bitfield",
                 "bit_mask": "0x0c", "constraints": {"allowed_values": [0, 1, 2]},
                 "certainty": "plausible", "evidence": [{"source": "natural_save", "ref": "0x0e"}]},
                {"name": "score", "slot_id": "a", "offset": 16, "width": 3, "encoding": "bcd",
                 "endianness": "big", "certainty": "plausible",
                 "evidence": [{"source": "natural_save", "ref": "0x10"}]}],
            "open_questions": []
        },
        "checksum_impl": impls,
    })
}

fn image() -> Vec<u8> {
    let mut d = vec![0u8; 512];
    d[0..4].copy_from_slice(b"SAVE");
    d[8] = 5;
    d[10..14].copy_from_slice(&1234u32.to_le_bytes());
    d[14] = 0x04; // mode = 1
    d[16..19].copy_from_slice(&[0x01, 0x23, 0x45]);
    d
}

fn sum16_def() -> SaveDef {
    SaveDef::from_json(&doc(
        json!([{"id": "a.sum", "algorithm": "sum16",
                "covered_ranges": [{"start": 0, "end": 254}], "stored_offset": 254, "stored_width": 2,
                "certainty": "verified", "evidence": [{"source": "decomp", "ref": "f @ 0x20"}]}]),
        json!(null),
    ))
    .unwrap()
}

#[test]
fn guards_and_checksums() {
    let d = sum16_def();
    let mut img = image();
    assert!(!d.check(&img).ok(), "unfixed checksum must fail");
    assert_eq!(d.fix(&mut img).unwrap(), vec!["a.sum".to_string()]);
    let r = d.check(&img);
    assert!(r.ok(), "{:?}", r.failures());
    // wrong size
    assert!(!d.check(&img[..256]).ok());
    // wrong magic
    let mut bad = img.clone();
    bad[1] = b'X';
    d.fix(&mut bad).unwrap();
    assert!(d.check(&bad).failures().iter().any(|f| f.contains("magic")));
}

#[test]
fn fields_rules_and_synthesis() {
    let d = sum16_def();
    let mut img = image();
    d.fix(&mut img).unwrap();
    assert_eq!(d.get(&img, "level").unwrap(), Value::UInt(5));
    assert_eq!(d.get(&img, "gold").unwrap(), Value::UInt(1234));
    assert_eq!(d.get(&img, "mode").unwrap(), Value::UInt(1));
    assert_eq!(d.get(&img, "score").unwrap(), Value::UInt(12345));
    // rule enforcement on set
    assert!(d
        .set(&mut img.clone(), "level", &Value::UInt(100), false)
        .is_err());
    assert!(d
        .set(&mut img.clone(), "mode", &Value::UInt(3), false)
        .is_err());
    let out = d
        .synthesize(
            &img,
            &[
                ("level".into(), Value::UInt(99)),
                ("score".into(), Value::UInt(999999)),
            ],
            false,
        )
        .unwrap();
    assert_eq!(d.get(&out, "level").unwrap(), Value::UInt(99));
    assert_eq!(&out[16..19], &[0x99, 0x99, 0x99]);
    assert!(d.check(&out).ok());
    // a stored violation is reported
    let mut v = out.clone();
    v[8] = 0;
    d.fix(&mut v).unwrap();
    assert!(d.check(&v).failures().iter().any(|f| f.contains("level")));
    // bitfield write keeps the other bits
    let mut b = img.clone();
    b[14] |= 0x81;
    d.set(&mut b, "mode", &Value::UInt(2), false).unwrap();
    assert_eq!(b[14], 0x89);
}

#[test]
fn nested_checksums_converge_and_ones_complement() {
    // outer covers the inner checksum's stored field; declared outer first
    let d = SaveDef::from_json(&doc(
        json!([
            {"id": "outer", "algorithm": "crc16_ccitt", "covered_ranges": [{"start": 0, "end": 256}],
             "stored_offset": 300, "stored_width": 2, "certainty": "verified",
             "evidence": [{"source": "decomp", "ref": "f"}]},
            {"id": "inner", "algorithm": "custom_decomp", "covered_ranges": [{"start": 0, "end": 200}],
             "stored_offset": 200, "stored_width": 2, "certainty": "verified",
             "evidence": [{"source": "decomp", "ref": "f"}]}]),
        json!({"inner": {"kind": "fold", "unit": 2, "bits": 16, "fold": "ones", "post": "complement"}}),
    ))
    .unwrap();
    let mut img = image();
    d.fix(&mut img).unwrap();
    assert!(d.check(&img).ok(), "{:?}", d.check(&img).failures());
    // ones'-complement sum16 of the inner range re-adds to 0xFFFF with the stored value
    let mut s: u32 = 0;
    for w in img[0..200].chunks(2) {
        s += u32::from(u16::from_le_bytes([w[0], w[1]]));
    }
    s += u32::from(u16::from_le_bytes([img[200], img[201]]));
    while s > 0xFFFF {
        s = (s & 0xFFFF) + (s >> 16);
    }
    assert_eq!(s, 0xFFFF);
}

#[test]
fn standard_algorithms() {
    use nds_save::def::Impl;
    let crc32 = Impl::Crc32 {
        poly: 0x04C1_1DB7,
        init: 0xFFFF_FFFF,
        xor_out: 0xFFFF_FFFF,
        reflected: true,
    };
    assert_eq!(crc32.compute(b"123456789").unwrap(), 0xCBF4_3926);
    let ccitt = Impl::Crc16 {
        poly: 0x1021,
        init: 0xFFFF,
        xor_out: 0,
        reflected: false,
    };
    assert_eq!(ccitt.compute(b"123456789").unwrap(), 0x29B1);
    let arc = Impl::Crc16 {
        poly: 0x8005,
        init: 0,
        xor_out: 0,
        reflected: true,
    };
    assert_eq!(arc.compute(b"123456789").unwrap(), 0xBB3D);
    assert_eq!(Impl::Adler32.compute(b"Wikipedia").unwrap(), 0x11E6_0398);
    assert_eq!(Impl::Fletcher16.compute(b"abcde").unwrap(), 0xC8F0);
}

#[test]
fn bare_constraints_document_loads() {
    let full = doc(json!([]), json!(null));
    let d = SaveDef::from_json(&full["constraints"]).unwrap();
    assert!(d.container.is_none());
    assert!(d.check(&image()).ok());
    // custom_decomp without parameters is refused
    let bad = doc(
        json!([{"id": "x", "algorithm": "custom_decomp", "covered_ranges": [{"start": 0, "end": 4}],
                "stored_offset": 4, "stored_width": 2, "certainty": "plausible",
                "evidence": [{"source": "decomp", "ref": "f"}]}]),
        json!(null),
    );
    assert!(SaveDef::from_json(&bad).is_err());
}

#[test]
fn migrate_slot_records_map() {
    // one 188-byte slot: "DRG5" magic, CRC-32 over 0..184 stored at 184
    let map = FieldMap::from_json(&json!({
        "schema": "ndskit.save-map/1", "family": "slot-records",
        "device": {"type": "EEPROM_4KBITS", "bytes": 512},
        "layout": {"slots": 1, "stride": 188, "record_bytes": 188, "base": 0,
                   "signatures": [{"name": "magic0", "offset": 0, "ascii": "DRG5"}],
                   "checksum": {"algorithm": "crc32-ieee", "field": 184, "covers": [0, 184]}},
        "fields": [{"path": "level", "region": "slot:*", "offset": 8, "type": "u8", "evidence": "f @ 0x1"}]
    }))
    .unwrap();
    let mut img = vec![0xFFu8; 512];
    img[0..188].fill(0);
    img[0..4].copy_from_slice(b"DRG5");
    img[8] = 7;
    map.open().unwrap().fix(&mut img).unwrap();
    let d = migrate_map(&map, "synthetic", Some(&img)).unwrap();
    assert!(d.container.is_some());
    assert!(d.check(&img).ok(), "{:?}", d.check(&img).failures());
    assert_eq!(d.checksums.len(), 1);
    assert!(d
        .guards
        .iter()
        .any(|g| g.kind == "magic" && g.offset == Some(0)));
    assert_eq!(d.get(&img, "level[0]").unwrap(), Value::UInt(7));
    assert!(d
        .check(&img[..100])
        .failures()
        .iter()
        .any(|f| f.contains("size")));
    // the container rejects a broken CRC; the engine reports it
    let mut bad = img.clone();
    bad[9] ^= 1;
    assert!(!d.check(&bad).ok());
    // synthesize through the container field and re-verify
    let out = d
        .synthesize(&img, &[("level[0]".into(), Value::UInt(42))], false)
        .unwrap();
    assert_eq!(d.get(&out, "level[0]").unwrap(), Value::UInt(42));
}

// ---- kit extensions: kinds and rules ------------------------------------------------------------

fn ext_def(checksums: serde_json::Value, impls: serde_json::Value, size: usize) -> SaveDef {
    SaveDef::from_json(&json!({
        "schema": "ndskit.save-def/1",
        "constraints": {
            "schema_version": "1.0", "platform": "nds", "title_key": "synthetic",
            "media": {"kind": "file", "byte_size": size, "endianness": "little"},
            "slots": [], "checksums": checksums, "fields": [], "open_questions": []
        },
        "checksum_impl": impls,
    }))
    .unwrap()
}

fn item(
    id: &str,
    alg: &str,
    start: usize,
    end: usize,
    at: usize,
    width: usize,
) -> serde_json::Value {
    json!({"id": id, "algorithm": alg, "covered_ranges": [{"start": start, "end": end}],
           "stored_offset": at, "stored_width": width, "certainty": "verified",
           "evidence": [{"source": "decomp", "ref": "f @ 0x0"}]})
}

#[test]
fn conditional_checksum_is_not_in_force_until_its_marker_is_set() {
    let def = ext_def(
        json!([item("blk", "sum32", 0, 8, 8, 4)]),
        json!({"blk": {"active_if": {"offset": 0, "equals": 0x5a}}}),
        512,
    );
    let mut d = vec![0xffu8; 512];
    // marker absent: the stale value is not a failure
    let r = def.check(&d);
    assert!(r.ok(), "{:?}", r.failures());
    assert!(r
        .findings
        .iter()
        .any(|f| f.detail.starts_with("not in force")));
    // marker set: the checksum is in force and fails until fixed
    d[0] = 0x5a;
    assert!(!def.check(&d).ok());
    assert_eq!(def.fix(&mut d).unwrap(), vec!["blk".to_string()]);
    assert!(def.check(&d).ok());
    // fix leaves a checksum that is not in force alone
    let mut e = vec![0xffu8; 512];
    assert!(def.fix(&mut e).unwrap().is_empty());
    assert_eq!(e, vec![0xffu8; 512]);
}

#[test]
fn any_of_group_passes_on_either_copy_and_reports_the_newest() {
    let def = ext_def(
        json!([
            item("a", "crc16_ccitt", 4, 64, 0, 2),
            item("b", "crc16_ccitt", 68, 128, 64, 2)
        ]),
        json!({"a": {"any_of": "pair", "newest": {"offset": 4, "width": 4}},
               "b": {"any_of": "pair", "newest": {"offset": 68, "width": 4}}}),
        512,
    );
    let mut d = vec![0u8; 512];
    d[4] = 1; // copy A generation 1
    d[68] = 2; // copy B generation 2
    d[10] = 0x33;
    d[74] = 0x44;
    def.fix(&mut d).unwrap();
    let r = def.check(&d);
    assert!(r.ok());
    let g = r.findings.iter().find(|f| f.kind == "group").unwrap();
    assert!(
        g.detail.contains("newest passing copy is b"),
        "{}",
        g.detail
    );
    // break B: the group still passes through A, and A is now the newest passing copy
    d[100] ^= 1;
    let r = def.check(&d);
    assert!(r.ok(), "{:?}", r.failures());
    let g = r.findings.iter().find(|f| f.kind == "group").unwrap();
    assert!(g.detail.contains("copy is a"), "{}", g.detail);
    // break A too: the group fails
    d[20] ^= 1;
    let r = def.check(&d);
    assert!(!r.ok());
    assert!(r.failures().iter().any(|f| f.starts_with("group pair")));
}

#[test]
fn repeat_expands_magic_gated_sectors() {
    let def = ext_def(
        json!([item("sec", "sum16", 0, 0x1e, 0x1e, 2)]),
        json!({"sec": {"repeat": {"count": 4, "stride": 0x20},
                       "active_if": {"offset": 0, "equals_hex": "5041"}}}),
        0x80,
    );
    assert_eq!(def.checksums.len(), 4);
    assert_eq!(def.checksums[2].id, "sec[2]");
    let mut d = vec![0xffu8; 0x80];
    d[0x40..0x42].copy_from_slice(b"PA");
    d[0x45] = 9;
    assert!(!def.check(&d).ok());
    assert_eq!(def.fix(&mut d).unwrap(), vec!["sec[2]".to_string()]);
    assert!(def.check(&d).ok());
    assert_ne!(
        &d[0x5e..0x60],
        &[0xff, 0xff][..],
        "sector 2's own field is written"
    );
    assert_eq!(
        &d[0x7e..0x80],
        &[0xff, 0xff][..],
        "sector 3 (no magic) is left alone"
    );
}

#[test]
fn pointer_and_length_rules_move_the_range() {
    // record table: u16 pointer at 0x10; record of 8 bytes, crc32 at record+8
    let def = ext_def(
        json!([
            item("rec", "crc32_ieee", 0, 8, 8, 4),
            item("len", "sum16", 0x40, 0x41, 0x3e, 2)
        ]),
        json!({"rec": {"relative_to": {"offset": 0x10, "width": 2, "signed": true},
                       "active_if": {"offset": 0x10, "width": 2, "signed": true, "greater_than": 0}},
               "len": {"covered_end_from": {"offset": 0x3c, "width": 2, "add": 0x40}}}),
        0x100,
    );
    let mut d = vec![0u8; 0x100];
    assert!(def.check(&d).ok(), "pointer 0: record not in force");
    d[0x10] = 0x80;
    d[0x80..0x88].copy_from_slice(b"RECORD!!");
    d[0x3c] = 0x10; // 16 covered bytes from 0x40
    d[0x4f] = 7;
    def.fix(&mut d).unwrap();
    assert!(def.check(&d).ok());
    let crc = u32::from_le_bytes(d[0x88..0x8c].try_into().unwrap());
    assert_eq!(crc, nds_save::checksum::crc32_ieee(b"RECORD!!"));
    assert_eq!(u16::from_le_bytes([d[0x3e], d[0x3f]]), 7);
}

#[test]
fn pointer_overflow_is_an_error_not_a_panic_or_wrap() {
    // An 8-byte pointer near `u64::MAX` added to a covered range or the stored offset
    // must be a reported error, never a panic (debug) or a silent wrap (release).
    let def = ext_def(
        json!([item("rec", "crc32_ieee", 0, 8, 8, 4)]),
        json!({"rec": {"relative_to": {"offset": 0x10, "width": 8, "signed": false}}}),
        0x100,
    );
    let mut d = vec![0u8; 0x100];
    d[0x10..0x18].copy_from_slice(&(u64::MAX - 5).to_le_bytes());
    assert!(def.checksums[0].outcome(&d).is_err());
    assert!(def.fix(&mut d.clone()).is_err());
    assert!(!def.check(&d).ok());
}

#[test]
fn digest_kinds_store_raw_bytes() {
    let def = ext_def(
        json!([item("h", "sha1", 0, 16, 32, 32),
               {"id": "m", "algorithm": "hmac_sha1", "covered_ranges": [{"start": 0, "end": 16}],
                "stored_offset": 64, "stored_width": 20, "certainty": "verified",
                "evidence": [{"source": "decomp", "ref": "f @ 0x0"}]}]),
        json!({"m": {"kind": "hmac_sha1", "key_hex": "4a656665"}}),
        128,
    );
    let mut d = vec![0u8; 128];
    d[..16].copy_from_slice(b"0123456789abcdef");
    def.fix(&mut d).unwrap();
    assert!(def.check(&d).ok());
    assert_eq!(
        &d[32..52],
        &nds_save::def_ext::sha1(b"0123456789abcdef")[..]
    );
    assert_eq!(&d[52..64], &[0u8; 12][..], "zero pad after the digest");
    assert_eq!(
        &d[64..84],
        &nds_save::def_ext::hmac_sha1(b"Jefe", b"0123456789abcdef")[..]
    );
    d[44] ^= 1;
    assert!(!def.check(&d).ok());
    // a digest narrower than its stored field is refused
    assert!(
        SaveDef::from_json(&json!({"schema": "ndskit.save-def/1", "constraints": {
        "schema_version": "1.0", "platform": "nds", "title_key": "x",
        "media": {"kind": "eeprom", "byte_size": 64},
        "checksums": [item("h", "sha1", 0, 16, 32, 8)]}}))
        .is_err()
    );
}

#[test]
fn lfsr_value_at_a_bit_offset_round_trips() {
    let def = ext_def(
        json!([item("s", "custom_decomp", 0, 6, 6, 4)]),
        json!({"s": {"kind": "lfsr", "poly": "0x04C11DB7", "bit_order": "lsb",
                     "mode": "test_after_shift", "stored_bit": 3}}),
        16,
    );
    let mut d: Vec<u8> = (1u8..=16).collect();
    def.fix(&mut d).unwrap();
    assert!(def.check(&d).ok());
    // the three low bits of byte 6 are data: changing one breaks the check
    let mut m = d.clone();
    m[6] ^= 0x02;
    assert!(!def.check(&m).ok());
    // bytes past the 32 stored bits (byte 10 bit 3 and up) are not part of it
    let mut m = d.clone();
    m[10] ^= 0x80;
    assert!(def.check(&m).ok());
}

#[test]
fn new_kinds_compute_their_rules() {
    use nds_save::def_ext as x;
    let w = ext_def(
        json!([item("w", "custom_decomp", 0, 8, 8, 2)]),
        json!({"w": {"kind": "weighted_sum", "unit": 1, "seed": 7, "bits": 16}}),
        16,
    );
    let mut d = vec![1u8, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0, 0, 0, 0, 0];
    w.fix(&mut d).unwrap();
    let want = 7 + (1..=8u64).map(|j| j * (9 - j)).sum::<u64>();
    assert_eq!(u16::from_le_bytes([d[8], d[9]]) as u64, want & 0xffff);
    assert_eq!(x::jenkins_lookup2(b"", 0, 0), x::jenkins_lookup2(b"", 0, 0));
    let s = ext_def(
        json!([item("s", "custom_decomp", 0x20, 0x24, 0x10, 4)]),
        json!({"s": {"kind": "stride0_sum", "len_from": {"offset": 0x18, "width": 4}}}),
        64,
    );
    let mut d = vec![0u8; 64];
    d[0x18] = 9;
    d[0x20..0x24].copy_from_slice(&0x0102_0304u32.to_le_bytes());
    s.fix(&mut d).unwrap();
    let v = u32::from_le_bytes(d[0x10..0x14].try_into().unwrap());
    assert_eq!(v, 2 * 0x0102_0304 + 0x04);
    // reject_computed: the loader refuses a value even when it is stored
    let r = ext_def(
        json!([item("f", "fletcher32", 0, 4, 4, 4)]),
        json!({"f": {"kind": "fletcher_ones", "reject_computed": [0xffff_ffffu32]}}),
        8,
    );
    let mut d = vec![0xffu8; 8];
    assert!(!r.check(&d).ok());
    d[0] = 1;
    r.fix(&mut d).unwrap();
    assert!(r.check(&d).ok());
}

#[test]
fn malformed_extensions_are_errors() {
    let bad = |imp: serde_json::Value| {
        SaveDef::from_json(&json!({"schema": "ndskit.save-def/1", "constraints": {
            "schema_version": "1.0", "platform": "nds", "title_key": "x",
            "media": {"kind": "eeprom", "byte_size": 64},
            "checksums": [item("c", "custom_decomp", 0, 8, 8, 4)]},
            "checksum_impl": {"c": imp}}))
        .is_err()
    };
    assert!(bad(json!({"kind": "lfsr"})));
    assert!(bad(json!({"kind": "lfsr", "poly": 7, "width": 40})));
    assert!(bad(json!({"kind": "weighted_sum", "unit": 3})));
    assert!(bad(
        json!({"kind": "fold", "unit": 1, "repeat": {"count": 9, "stride": 8}})
    ));
    assert!(bad(
        json!({"kind": "fold", "unit": 1, "active_if": {"offset": 0}})
    ));
    assert!(bad(json!({"kind": "fold", "unit": 1, "stored_bit": 2})));
    assert!(bad(json!({"kind": "nope"})));
    // misspelled rule keys used to load silently and simply never apply (C5): a typo is
    // now a load error instead of a rule that quietly does nothing.
    assert!(bad(
        json!({"kind": "fold", "unit": 1, "relativ_to": {"offset": 0, "width": 2}})
    ));
    assert!(bad(
        json!({"kind": "fold", "unit": 1, "activ_if": {"offset": 0, "equals": 1}})
    ));
    // misspelled keys inside a nested fixed-shape object are also rejected
    assert!(bad(
        json!({"kind": "fold", "unit": 1,
               "relative_to": {"offset": 0, "width": 2, "sigend": true}})
    ));
    assert!(bad(
        json!({"kind": "fold", "unit": 1,
               "active_if": {"offset": 0, "eqauls": 1}})
    ));
    assert!(bad(json!({"kind": "fold", "unit": 1, "repeat": {"cuont": 2, "stride": 8}})));
    // the rules the typos above were meant to spell still load cleanly
    assert!(!bad(
        json!({"kind": "fold", "unit": 1, "relative_to": {"offset": 0, "width": 2}})
    ));
    assert!(!bad(
        json!({"kind": "fold", "unit": 1, "active_if": {"offset": 0, "equals": 1}})
    ));
}

#[test]
fn copy_labels_and_requirements() {
    // two copies, each with two checksums that must both hold; slot checksum only after the header
    let def = ext_def(
        json!([
            item("a1", "sum8", 8, 16, 0, 1),
            item("a2", "xor8", 8, 16, 1, 1),
            item("b1", "sum8", 24, 32, 16, 1),
            item("b2", "xor8", 24, 32, 17, 1),
            item("hdr", "sum16", 40, 48, 48, 2),
            item("slot", "sum16", 50, 60, 60, 2)
        ]),
        json!({"a1": {"any_of": "rec", "copy": "A"}, "a2": {"any_of": "rec", "copy": "A"},
               "b1": {"any_of": "rec", "copy": "B"}, "b2": {"any_of": "rec", "copy": "B"},
               "slot": {"requires": "hdr"}}),
        64,
    );
    let mut d = vec![0u8; 64];
    for (i, x) in d.iter_mut().enumerate() {
        *x = i as u8;
    }
    def.fix(&mut d).unwrap();
    assert!(def.check(&d).ok());
    // copy A loses one of its two checksums, copy B loses the other: no copy is whole
    d[0] ^= 1;
    d[17] ^= 1;
    let r = def.check(&d);
    assert!(!r.ok());
    assert!(r.failures().iter().any(|f| f.starts_with("group rec")));
    d[17] ^= 1; // B whole again
    assert!(def.check(&d).ok());
    // a broken header takes the slot checksum out of force (and fails on its own)
    d[42] ^= 1;
    d[55] ^= 1;
    let r = def.check(&d);
    assert_eq!(r.failures().len(), 1, "{:?}", r.failures());
    assert!(r.failures()[0].starts_with("checksum hdr"));
    let mut fixed = d.clone();
    def.fix(&mut fixed).unwrap();
    assert!(
        def.check(&fixed).ok(),
        "fix converges through the requirement"
    );
}

#[test]
fn soft_checksums_report_but_do_not_reject() {
    let def = ext_def(
        json!([
            item("hard", "sum8", 0, 8, 8, 1),
            item("soft", "sum8", 16, 24, 24, 1)
        ]),
        json!({"soft": {"soft": true}}),
        32,
    );
    let mut d = vec![1u8; 32];
    def.fix(&mut d).unwrap();
    d[20] ^= 1;
    let r = def.check(&d);
    assert!(r.ok());
    let f = r.findings.iter().find(|f| f.name == "soft").unwrap();
    assert!(f.detail.contains("soft"), "{}", f.detail);
    d[2] ^= 1;
    assert!(!def.check(&d).ok());
    def.fix(&mut d).unwrap();
    assert!(def.check(&d).ok());
    assert_eq!(
        d[24], 7,
        "fix still writes a soft checksum (one covered byte is now 0)"
    );
}

#[test]
fn alternatives_sharing_one_stored_field_fix_once() {
    // the stored word matches the sum of half A or of half B
    let def = ext_def(
        json!([
            item("a", "sum16", 4, 12, 0, 2),
            item("b", "sum16", 12, 20, 0, 2)
        ]),
        json!({"a": {"any_of": "rec"}, "b": {"any_of": "rec"}}),
        32,
    );
    let mut d: Vec<u8> = (0u8..32).collect();
    def.fix(&mut d).unwrap();
    assert!(def.check(&d).ok());
    assert_eq!(u16::from_le_bytes([d[0], d[1]]), (4u16..12).sum::<u16>());
    d[5] ^= 1; // half A now stale; B never matched: the group fails until fixed
    assert!(!def.check(&d).ok());
    def.fix(&mut d).unwrap();
    assert!(def.check(&d).ok());
}

#[test]
fn an_any_of_member_not_in_force_through_requires_does_not_block_the_other() {
    // C6: "a" has no `active_if` of its own (so `active()` is always true), but it
    // `requires` "r", whose own `active_if` never holds, so "a" is never in force. "b"
    // shares the same stored field through the any-of group and carries no `requires`.
    // `shares_field_with_earlier` must treat "a" as not in force (honouring `requires`,
    // not just `active()`), or neither alternative ever writes the shared field.
    let def = ext_def(
        json!([
            item("r", "sum8", 0, 1, 1, 1),
            item("a", "sum16", 8, 16, 16, 2),
            item("b", "sum16", 8, 16, 16, 2)
        ]),
        json!({"r": {"active_if": {"offset": 2, "equals": 1}},
               "a": {"any_of": "g", "requires": "r"},
               "b": {"any_of": "g"}}),
        32,
    );
    // non-trivial data: the shared field does not already match by coincidence, so
    // `fix` must actually write it for `check` to pass.
    let mut d: Vec<u8> = (0u8..32).collect();
    def.fix(&mut d).unwrap();
    assert!(def.check(&d).ok(), "{:?}", def.check(&d).failures());
}
