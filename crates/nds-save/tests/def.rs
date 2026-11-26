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
