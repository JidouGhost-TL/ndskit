//! Synthetic fixtures: layout offsets, round trips and rejection of short or invalid input.

use nds_wireless::*;

fn pp_bytes() -> Vec<u8> {
    let mut b = vec![0u8; 64];
    b[4] = 8; // userGameInfoLength
    b[8..12].copy_from_slice(&0x0012_3456u32.to_le_bytes());
    b[0x0C] = 7; // tgid
    b[0x0E] = 1; // entry
    b[0x10] = 4; // maxEntry
    b[0x12] = 1; // multiboot
    b[0x16] = 1; // CS
    b[0x18] = 200; // beaconPeriod
    b[0x32] = 11; // channel
    b[0x34..0x36].copy_from_slice(&0x100u16.to_le_bytes());
    b[0x36..0x38].copy_from_slice(&0x20u16.to_le_bytes());
    b
}

#[test]
fn parent_param_fields_and_round_trip() {
    let b = pp_bytes();
    let p = ParentParam::parse(&b).unwrap();
    assert_eq!(p.ggid, 0x0012_3456);
    assert_eq!(
        (
            p.tgid,
            p.entry_flag,
            p.max_entry,
            p.multi_boot_flag,
            p.cs_flag
        ),
        (7, 1, 4, 1, 1)
    );
    assert_eq!(
        (
            p.beacon_period,
            p.channel,
            p.parent_max_size,
            p.child_max_size
        ),
        (200, 11, 0x100, 0x20)
    );
    assert_eq!(
        p.attribute(),
        WM_ATTR_FLAG_ENTRY | WM_ATTR_FLAG_MB | WM_ATTR_FLAG_CS
    );
    assert!(p.check().is_ok());
    assert_eq!(p.to_bytes(), b);
    assert!(matches!(
        ParentParam::parse(&b[..63]),
        Err(Error::Short { .. })
    ));
    let mut bad = b.clone();
    bad[0x10] = 16;
    assert!(ParentParam::parse(&bad).unwrap().check().is_err());
}

#[test]
fn game_info_from_parent_round_trips() {
    let p = ParentParam::parse(&pp_bytes()).unwrap();
    let gi = GameInfo::from_parent(&p, b"\x01\x02\x03\x04\x05\x06\x07\x08");
    let bytes = gi.to_bytes();
    assert_eq!(bytes.len(), 16 + 8);
    assert_eq!(&bytes[..4], &[1, 0, 1, 0]);
    assert_eq!(bytes[0x0A], 8);
    assert_eq!(bytes[0x0B], p.attribute());
    let back = GameInfo::parse(&bytes).unwrap();
    assert!(back.is_valid());
    assert_eq!(back, gi);
    assert!(GameInfo::parse(&bytes[..20]).is_err());
    let mut long = bytes.clone();
    long[0x0A] = 113;
    assert!(matches!(GameInfo::parse(&long), Err(Error::Invalid { .. })));
}

#[test]
fn request_header() {
    let b = [0x1e, 0, 3, 0, 0x11, 0, 0x0c, 0, 0x1e, 0];
    let r = Request::parse(&b).unwrap();
    assert_eq!(r.name(), "MEASURE_CHANNEL");
    assert_eq!(
        (r.half(0), r.half(1), r.half(2), r.half(3)),
        (Some(3), Some(0x11), Some(0x0c), Some(0x1e))
    );
    assert_eq!(r.to_bytes(), b);
    assert!(Request::parse(&[46, 0, 0, 0]).is_err());
    assert_eq!(api_name(131), Some("READ_STATUS"));
}

#[test]
fn mb_records_round_trip() {
    let mut u = vec![0u8; 22];
    u[0] = 0x5A; // playerNo 5, colour 10
    u[1] = 3;
    for (i, ch) in "ABC".encode_utf16().enumerate() {
        u[2 + 2 * i..4 + 2 * i].copy_from_slice(&ch.to_le_bytes());
    }
    let ui = UserInfo::parse(&u).unwrap();
    assert_eq!(
        (ui.favorite_color, ui.player_no, ui.name_length),
        (10, 5, 3)
    );
    assert_eq!(ui.name_string(), "ABC");
    assert_eq!(ui.to_bytes(), u);
    let mut f = vec![0u8; GameInfoFixed::SIZE];
    assert_eq!(GameInfoFixed::SIZE, 856);
    f[544..566].copy_from_slice(&u);
    f[566] = 4;
    let g = GameInfoFixed::parse(&f).unwrap();
    assert_eq!(g.max_player_num, 4);
    assert_eq!(g.to_bytes(), f);
    let mut r = vec![0u8; CommRequest::SIZE];
    r[..4].copy_from_slice(&0x0040_0120u32.to_le_bytes());
    r[28] = 2;
    let cr = CommRequest::parse(&r).unwrap();
    assert_eq!((cr.ggid, cr.fileid), (0x0040_0120, 2));
    assert_eq!(cr.to_bytes(), r);
}

#[test]
fn wxc_and_scan() {
    assert!(wxc_is_common_ggid(WXC_GGID_COMMON_PARENT));
    assert!(!wxc_is_common_ggid(0x0040_0120));
    let h = WxcBlockHeader::parse(&[1, 2, 3, 0, 0, 4, 9, 0]).unwrap();
    assert_eq!(
        (h.req.command, h.req.index, h.ack.command, h.ack.index),
        (2, 3, 4, 9)
    );
    assert_eq!(h.to_bytes(), [1, 2, 3, 0, 0, 4, 9, 0]);
    assert!(WxcBlockHeader::parse(&[0, 6, 0, 0, 0, 0, 0, 0]).is_err());
    let mut s = vec![0u8; 32];
    s[4] = 1;
    s[8..14].fill(0xFF);
    let sp = ScanParam::parse(&s).unwrap();
    assert!(sp.any_parent());
    assert_eq!(sp.to_bytes(), s);
}

#[test]
fn date_window_inclusive() {
    let w = DateWindow::parse(&[8, 0, 5, 20, 8, 0, 6, 14]).unwrap();
    let d = |m, day| DistDate {
        year: 8,
        month: m,
        day,
    };
    assert!(!w.is_open(d(5, 19)));
    assert!(w.is_open(d(5, 20)));
    assert!(w.is_open(d(6, 1)));
    assert!(w.is_open(d(6, 14)));
    assert!(!w.is_open(d(6, 15)));
    assert!(!w.is_open(DistDate {
        year: 9,
        month: 5,
        day: 25
    }));
    assert_eq!(w.to_bytes(), [8, 0, 5, 20, 8, 0, 6, 14]);
    assert!(DateWindow::parse(&[8, 0, 13, 1, 8, 0, 6, 14]).is_err());
    assert!(DateWindow::parse(&[8, 0, 6, 14, 8, 0, 5, 20]).is_err());
}

#[test]
fn mb_beacon_checksum_and_reassembly() {
    let mut frags = Vec::new();
    let payload: Vec<u8> = (0..200u32).map(|i| (i * 7) as u8).collect();
    let n = 3;
    for i in 0..n {
        let chunk = &payload[i * 98..((i + 1) * 98).min(payload.len())];
        let mut u = vec![0u8; 112];
        u[7] = i as u8;
        u[0x0A] = i as u8;
        u[0x0B] = n as u8;
        u[0x0C] = chunk.len() as u8;
        u[14..14 + chunk.len()].copy_from_slice(chunk);
        let s = ones_complement_sum16(&u[0x0A..]);
        u[8..10].copy_from_slice(&s.to_le_bytes());
        let m = MbBeacon::parse(&u).unwrap();
        assert!(m.sum_ok());
        assert_eq!(m.to_bytes(), u);
        frags.push(m);
    }
    frags.reverse();
    assert_eq!(reassemble_fixed(&frags).unwrap(), payload);
    frags.pop();
    assert!(reassemble_fixed(&frags).is_none());
    let mut bad = frags[0].to_bytes();
    bad[20] ^= 1;
    assert!(!MbBeacon::parse(&bad).unwrap().sum_ok());
}

#[test]
fn vendor_element_round_trip() {
    let mut b = vec![0x00, 0x09, 0xBF, 0, 0x0a, 0, 0, 0];
    b.extend_from_slice(&[
        1, 0, 0, 8, 0x20, 1, 0x40, 0, 5, 0xc0, 2, 0x0b, 0, 1, 8, 0, 0xaa, 0xbb,
    ]);
    let v = VendorElement::parse(&b).unwrap();
    assert_eq!(
        (
            v.a,
            v.game_info.ggid,
            v.game_info.attribute,
            v.game_info.user.len()
        ),
        (10, 0x0040_0120, 0x0b, 2)
    );
    assert_eq!(v.to_bytes(), b);
    let mut frame = vec![0u8; 36];
    frame.extend_from_slice(&[0, 0, 0xDD, b.len() as u8]);
    frame.extend_from_slice(&b);
    assert_eq!(beacon_vendor_body(&frame), Some(&b[..]));
    b[0] = 1;
    assert!(VendorElement::parse(&b).is_err());
}
