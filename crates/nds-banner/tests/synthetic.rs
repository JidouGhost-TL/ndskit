//! Synthetic fixtures: build, parse, round-trip, checksum and export behaviour.

use nds_banner::*;

fn icon() -> Icon {
    let mut idx = [0u8; ICON_SIZE * ICON_SIZE];
    for (i, v) in idx.iter_mut().enumerate() {
        *v = ((i % 32) / 2) as u8; // 16 vertical bars
    }
    let mut pal = [0u16; PALETTE_LEN];
    for (i, c) in pal.iter_mut().enumerate() {
        *c = (i as u16) | ((i as u16) << 5) | ((31 - i as u16) << 10);
    }
    Icon::from_indices(&idx, pal)
}

#[test]
fn icon_indices_round_trip_and_tile_order() {
    let ic = icon();
    let idx = ic.indices();
    assert_eq!(Icon::from_indices(&idx, ic.palette).image, ic.image);
    // Pixel (0,0) and (1,0) live in the first byte, low nibble first.
    assert_eq!(ic.image[0], idx[0] | (idx[1] << 4));
    // Pixel (8,0) starts the second 8x8 character.
    assert_eq!(ic.image[32] & 0x0F, idx[8]);
    // Pixel (0,8) starts the fifth character.
    assert_eq!(ic.image[4 * 32] & 0x0F, idx[8 * 32]);
}

#[test]
fn every_kind_builds_parses_and_round_trips() {
    for kind in [Kind::V1, Kind::V2, Kind::V3, Kind::Twl] {
        let titles = [
            "タイトル\nline 2",
            "Title",
            "Titre",
            "Titel",
            "Titolo",
            "Título",
            "标题",
            "제목",
        ];
        let b = Banner::new(kind, icon(), &titles[..kind.titles()]).unwrap();
        let bytes = b.to_bytes().unwrap();
        assert_eq!(bytes.len(), kind.size());
        assert_eq!(Kind::sniff(&bytes), Some(kind));
        let p = Banner::parse(&bytes).unwrap();
        assert_eq!(p, b);
        p.verify().unwrap();
        assert_eq!(p.to_bytes().unwrap(), bytes);
        assert_eq!(p.title(Language::English).as_deref(), Some("Title"));
        assert_eq!(
            p.title(Language::Japanese).as_deref(),
            Some("タイトル\nline 2")
        );
        assert_eq!(p.crc_status().unwrap().len(), CrcSlot::for_kind(kind).len());
        // Trailing bytes after the banner are ignored.
        let mut padded = bytes.clone();
        padded.extend_from_slice(&[0xFF; 100]);
        assert_eq!(Banner::parse(&padded).unwrap(), b);
    }
}

#[test]
fn crc_ranges_and_damage() {
    let b = Banner::new(Kind::Twl, icon(), &["a"]).unwrap();
    let bytes = b.to_bytes().unwrap();
    for slot in CrcSlot::ALL {
        let stored = u16::from_le_bytes([bytes[slot.offset()], bytes[slot.offset() + 1]]);
        assert_eq!(stored, crc16(&bytes[slot.range()]), "{slot:?}");
    }
    // A change in the Korean title breaks only crc16_v3.
    let mut d = bytes.clone();
    d[V2_LEN] ^= 1;
    let p = Banner::parse(&d).unwrap();
    let bad: Vec<_> = p
        .crc_status()
        .unwrap()
        .into_iter()
        .filter(|c| !c.ok())
        .collect();
    assert_eq!(bad.len(), 1);
    assert_eq!(bad[0].slot, CrcSlot::V3);
    assert!(matches!(
        p.verify(),
        Err(BannerError::BadCrc {
            slot: CrcSlot::V3,
            ..
        })
    ));
    // A change in the animation breaks only crc16_anime.
    let mut d = bytes;
    d[TWL_LEN - 1] ^= 1;
    let p = Banner::parse(&d).unwrap();
    assert!(matches!(
        p.verify(),
        Err(BannerError::BadCrc {
            slot: CrcSlot::Anime,
            ..
        })
    ));
    let mut fixed = p.clone();
    fixed.update_crcs().unwrap();
    fixed.verify().unwrap();
}

#[test]
fn known_crc16_vector() {
    // CRC-16 with reflected polynomial 0xA001 and seed 0xFFFF.
    assert_eq!(crc16(b"123456789"), 0x4B37);
}

#[test]
fn malformed_inputs_are_errors() {
    assert!(matches!(
        Banner::parse(&[1, 0]),
        Err(BannerError::Truncated { .. })
    ));
    let mut b = Banner::new(Kind::V1, icon(), &[])
        .unwrap()
        .to_bytes()
        .unwrap();
    assert!(matches!(
        Banner::parse(&b[..V1_LEN - 1]),
        Err(BannerError::Truncated { need: V1_LEN, .. })
    ));
    b[0] = 4;
    assert!(matches!(
        Banner::parse(&b),
        Err(BannerError::UnknownVersion { version: 4, .. })
    ));
    b[0] = 1;
    b[1] = 1; // platform 1 is only documented with version 3
    assert!(matches!(
        Banner::parse(&b),
        Err(BannerError::UnknownVersion { .. })
    ));
    // A version-3 header claiming TWL needs the full animated size.
    let mut v3 = Banner::new(Kind::V3, icon(), &[])
        .unwrap()
        .to_bytes()
        .unwrap();
    v3[1] = PLATFORM_TWL;
    assert!(matches!(
        Banner::parse(&v3),
        Err(BannerError::Truncated { need: TWL_LEN, .. })
    ));
    assert!(encode_title(&"x".repeat(129)).is_err());
}

#[test]
fn reserved_and_title_slack_survive() {
    let mut bytes = Banner::new(Kind::V2, icon(), &["ab"])
        .unwrap()
        .to_bytes()
        .unwrap();
    bytes[0x10] = 0x5A; // reserved header byte
    let t = TITLES_OFFSET + 10; // after the title's NUL
    bytes[t] = 0x41;
    let p = Banner::parse(&bytes).unwrap();
    assert_eq!(p.to_bytes().unwrap(), bytes);
    assert_eq!(p.title(Language::Japanese).as_deref(), Some("ab"));
}

#[test]
fn animation_controls_decode() {
    let mut b = Banner::new(Kind::Twl, icon(), &[]).unwrap();
    let a = b.animation.as_mut().unwrap();
    a.controls[0] = Control::new(10, 2, 0, true, false);
    a.controls[1] = Control::new(5, 7, 0, false, true);
    a.controls[2] = Control {
        frame_count: 0,
        info: 1,
    };
    assert_eq!(a.keys().len(), 2);
    assert_eq!(a.keys()[0].cell(), 2);
    assert!(a.keys()[0].flip_h() && !a.keys()[0].flip_v());
    assert!(a.keys()[1].flip_v());
    assert_eq!(a.end_mode(), Some(EndMode::Stop));
    let img = a.render_key(a.keys()[0]);
    assert_eq!(img.rgba.len(), 32 * 32 * 4);
    b.update_crcs().unwrap();
    let p = Banner::parse(&b.to_bytes().unwrap()).unwrap();
    assert_eq!(p, b);
    let j = p.to_json();
    assert_eq!(j["animation"]["end"], "stop");
    assert_eq!(j["animation"]["keys"][1]["cell"], 7);
}

#[test]
fn render_and_export() {
    let b = Banner::new(Kind::V1, icon(), &["日本", "English"]).unwrap();
    let img = b.icon.to_image();
    // Index 0 is transparent; others opaque.
    assert_eq!(img.rgba[3], 0);
    assert_eq!(img.rgba[2 * 4 + 3], 255);
    let png = b.icon_png().unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let j = b.to_json();
    assert_eq!(j["titles"]["en"], "English");
    assert_eq!(j["titles"]["ja"], "日本");
    assert!(j["titles"].get("zh").is_none());
    assert_eq!(j["crc16"][0]["ok"], true);
    let dir = std::env::temp_dir().join(format!("nds-banner-test-{}", std::process::id()));
    let files = b.export(&dir).unwrap();
    assert_eq!(files.len(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn set_title_respects_version() {
    let mut b = Banner::new(Kind::V1, icon(), &[]).unwrap();
    assert!(b.set_title(Language::Chinese, "x").is_err());
    b.set_title(Language::French, "Bonjour").unwrap();
    assert!(b.verify().is_err());
    b.update_crcs().unwrap();
    b.verify().unwrap();
    assert_eq!(b.title(Language::French).as_deref(), Some("Bonjour"));
}

#[test]
fn stored_kind_follows_the_checksums() {
    let titles = ["a", "b", "c", "d", "e", "f", "g", "h"];
    for kind in [Kind::V1, Kind::V2, Kind::V3, Kind::Twl] {
        let bytes = Banner::new(kind, icon(), &titles[..kind.titles()])
            .unwrap()
            .to_bytes()
            .unwrap();
        // A well-formed banner is the kind its header names.
        assert_eq!(Kind::stored(&bytes), Some(kind));
    }
    // A version 1 banner whose header carries version 3: only the version 1 checksum
    // verifies, so the stored banner is version 1 sized, whatever follows it.
    let mut v1 = Banner::new(Kind::V1, icon(), &titles[..6])
        .unwrap()
        .to_bytes()
        .unwrap();
    v1[0] = 3;
    assert_eq!(Kind::sniff(&v1), Some(Kind::V3));
    assert_eq!(Kind::stored(&v1), Some(Kind::V1));
    v1.extend_from_slice(&[0xE5; 0x400]);
    assert_eq!(Kind::stored(&v1), Some(Kind::V1));
    // No checksum verifies at all: keep the named kind.
    let mut bad = Banner::new(Kind::V3, icon(), &titles)
        .unwrap()
        .to_bytes()
        .unwrap();
    bad[0x30] ^= 1;
    assert_eq!(Kind::stored(&bad), Some(Kind::V3));
    assert_eq!(Kind::stored(&[9, 9]), None);
}
