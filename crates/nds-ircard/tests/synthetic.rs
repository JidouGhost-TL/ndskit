//! Synthetic fixtures for the transport rules derived from the decompiles.

use nds_ircard::*;

#[test]
fn checksum_folds_big_endian_words() {
    assert_eq!(checksum(&[]), 0);
    assert_eq!(checksum(&[0x12, 0x34]), 0x1234);
    assert_eq!(checksum(&[0x12, 0x34, 0x56]), 0x1234 + 0x5600);
    // carry fold: 0xFFFF + 0x0002 = 0x10001 -> 0x0002
    assert_eq!(checksum(&[0xFF, 0xFF, 0x00, 0x02]), 0x0002);
}

#[test]
fn frame_round_trip_and_obfuscation() {
    let f = Frame {
        kind: 0xF4,
        session: 0x00,
        payload: vec![1, 2, 3, 4, 5],
    };
    let wire = f.encode_send();
    assert_eq!(wire[0], CMD_SEND);
    assert_eq!(wire.len(), 1 + HEADER + 5);
    let plain = f.plain();
    assert!(wire[1..].iter().zip(&plain).all(|(w, p)| w ^ XOR_KEY == *p));
    assert_eq!(Frame::decode_send(&wire).unwrap(), f);
    let mut bad = wire.clone();
    bad[6] ^= 1;
    assert!(matches!(
        Frame::decode_send(&bad),
        Err(Error::Checksum { .. })
    ));
    assert_eq!(
        Frame::decode_send(&[CMD_RECEIVE]),
        Err(Error::BadCommand(CMD_RECEIVE))
    );
}

#[test]
fn receive_length_cap() {
    let mut rx = vec![3, 1 ^ XOR_KEY, 2 ^ XOR_KEY, 3 ^ XOR_KEY, 0xFF];
    assert_eq!(decode_receive(&rx).unwrap(), vec![1, 2, 3]);
    rx[0] = MAX_RECEIVE + 1;
    assert_eq!(decode_receive(&rx).unwrap(), Vec::<u8>::new());
    assert_eq!(decode_receive(&[5, 0]), Err(Error::Truncated));
}

#[test]
fn chip_select_control_words() {
    assert_eq!(SPICNT_HOLD & !0x40, SPICNT_LAST);
    assert_eq!(spicnt_for(0, 3), SPICNT_HOLD);
    assert_eq!(spicnt_for(2, 3), SPICNT_LAST);
}
