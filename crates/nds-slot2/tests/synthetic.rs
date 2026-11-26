//! Synthetic fixtures: layout offsets, round trips and the documented rules.

use nds_slot2::*;

fn header() -> Vec<u8> {
    let mut b = vec![0u8; HEADER_SIZE];
    b[0..4].copy_from_slice(&0xEA00_002Eu32.to_le_bytes());
    for (i, v) in b[4..4 + LOGO_SIZE].iter_mut().enumerate() {
        *v = i as u8;
    }
    b[0xA0..0xAC].copy_from_slice(b"TITLE NAME 1");
    b[0xAC..0xB0].copy_from_slice(b"ABCD");
    b[0xB0..0xB2].copy_from_slice(b"01");
    b[0xB2] = IS_ROM_CODE;
    b[0xB5..0xB8].copy_from_slice(&[1, 2, 3]);
    b[0xBC] = 2;
    b[0xBD] = 0x5A;
    b[0xBE..0xC0].copy_from_slice(&0x05FEu16.to_le_bytes());
    b
}

#[test]
fn header_fields_at_documented_offsets_and_round_trip() {
    let b = header();
    let h = CtrdgHeader::parse(&b).unwrap();
    assert_eq!(h.start_address, 0xEA00_002E);
    assert_eq!(&h.title_name, b"TITLE NAME 1");
    assert_eq!(&h.game_code, b"ABCD");
    assert_eq!(&h.maker_code, b"01");
    assert!(h.is_rom_cartridge());
    assert_eq!(h.soft_version, 2);
    assert_eq!(h.complement, 0x5A);
    assert_eq!(h.module_id.raw, 0x05FE);
    assert_eq!(h.to_bytes().to_vec(), b);
    assert!(h.logo_matches(&b[4..4 + LOGO_SIZE]));
    assert!(!h.logo_matches(&b[5..5 + LOGO_SIZE]));
    assert_eq!(h.valid_ex_lsi_id(), Some([1, 2, 3]));
}

#[test]
fn header_truncated() {
    assert_eq!(
        CtrdgHeader::parse(&[0u8; 0xBF]),
        Err(Error::Truncated {
            need: 0xC0,
            have: 0xBF
        })
    );
}

#[test]
fn module_id_bitfields_and_negative_logic() {
    let m = ModuleId::from_raw(0x85FE);
    assert_eq!(m.bit_id(), 0xFE);
    assert_eq!(m.number_id(), 5);
    assert!(m.disable_ex_lsi_id());
    assert!(m.has_bits(0x01)); // bit 0 clear: fitted
    assert!(!m.has_bits(0x02));
    assert!(!m.has_bits(0));
    assert!(m.is_number(5) && !m.is_number(4));
    let none = ModuleId::from_raw(0xFFFF);
    assert!((0..8).all(|i| !none.has_bits(1 << i)));
}

#[test]
fn pulse_state_rules() {
    let mut p = PulseState {
        pulse_num: 3,
        rest_time: 15,
        on_time: [15, 15, 15, 0, 0, 0],
        off_time: [15, 15, 15, 0, 0, 0],
        repeat_num: 0,
    };
    assert_eq!(p.check(), None);
    assert_eq!(p.period(), Some(105));
    assert_eq!(p.duty_permille(), Some(428));
    let b = p.to_bytes();
    assert_eq!(PulseState::parse(&b).unwrap(), p);
    assert_eq!(u32::from_le_bytes(b[56..60].try_into().unwrap()), 0);
    p.off_time[1] = 14;
    assert_eq!(p.check(), Some(PulseRule::OffTimeBelowOnTime(1)));
    p.off_time[1] = 15;
    p.on_time[2] = 16;
    assert_eq!(p.check(), Some(PulseRule::OnTime(2)));
    p.on_time[2] = 1;
    p.rest_time = 14;
    assert_eq!(p.check(), Some(PulseRule::RestTime));
    p.rest_time = 15;
    p.pulse_num = 7;
    assert_eq!(p.check(), Some(PulseRule::PulseNum));
    assert_eq!(p.period(), None);
}
