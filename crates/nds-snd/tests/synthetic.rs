//! Synthetic fixtures: every command form, every record type, malformed input.

use nds_snd::sbnk::{
    InstData, InstParam, Instrument, INST_DRUM_SET, INST_NOISE, INST_PCM, INST_PSG,
};
use nds_snd::sdat::{
    BankInfo, FileLayout, GroupItem, Info, PlayerInfo, SdatFile, SeqArcSymbols, SeqInfo, StrmInfo,
    StrmPlayerInfo, Symbols, WaveArcInfo,
};
use nds_snd::seq::{ParamOp, VarOp};
use nds_snd::ssar::{SeqParam, SsarEntry};
use nds_snd::{midi, Command, Sbnk, Sdat, Section, SeqData, SeqItem, Ssar, Sseq, Value};

fn all_commands() -> Vec<Command> {
    let mut v = vec![
        Command::Note {
            key: 60,
            velocity: 100,
            length: Value::Const(48),
        },
        Command::Note {
            key: 0,
            velocity: 1,
            length: Value::Const(0x0fff_ffff),
        },
        Command::Note {
            key: 127,
            velocity: 127,
            length: Value::Random { min: 10, max: -20 },
        },
        Command::Note {
            key: 64,
            velocity: 90,
            length: Value::Variable(17),
        },
        Command::Wait(Value::Const(128)),
        Command::Wait(Value::Random { min: 1, max: 5 }),
        Command::Program(Value::Const(32767)),
        Command::Program(Value::Variable(3)),
        Command::OpenTrack {
            track: 15,
            offset: 0x12_3456,
        },
        Command::Jump(0xff_ffff),
        Command::Call(7),
        Command::If(Box::new(Command::Jump(3))),
        Command::If(Box::new(Command::Wait(Value::Random { min: 0, max: 9 }))),
        Command::If(Box::new(Command::Fin)),
        Command::LoopEnd,
        Command::Return,
        Command::AllocTrack(0xfffe),
        Command::Fin,
    ];
    for op in 0xb0..=0xbd {
        if let Some(op) = VarOp::from_opcode(op) {
            v.push(Command::Var {
                op,
                var: 5,
                value: Value::Const(-32768),
            });
            v.push(Command::Var {
                op,
                var: 31,
                value: Value::Random { min: -1, max: 1 },
            });
            v.push(Command::Var {
                op,
                var: 0,
                value: Value::Variable(1),
            });
        }
    }
    for &op in ParamOp::ALL {
        let c = match op.kind() {
            nds_snd::seq::ArgKind::S8 => -128,
            nds_snd::seq::ArgKind::S16 => -32768,
            nds_snd::seq::ArgKind::U16 => 65535,
            _ => 255,
        };
        v.push(Command::Param {
            op,
            value: Value::Const(c),
        });
        v.push(Command::Param {
            op,
            value: Value::Random { min: 0, max: 127 },
        });
        v.push(Command::Param {
            op,
            value: Value::Variable(16),
        });
    }
    v
}

#[test]
fn every_command_round_trips() {
    for c in all_commands() {
        let mut b = Vec::new();
        c.encode(&mut b).unwrap();
        let (d, n) = Command::decode(&b, 0).unwrap();
        assert_eq!(n, b.len(), "{c:?}");
        assert_eq!(d, c);
        assert!(!c.mml().is_empty());
    }
}

#[test]
fn varlen_encoding() {
    let enc = |n: i32| {
        let mut b = Vec::new();
        Command::Wait(Value::Const(n)).encode(&mut b).unwrap();
        b
    };
    assert_eq!(enc(0), [0x80, 0x00]);
    assert_eq!(enc(127), [0x80, 0x7f]);
    assert_eq!(enc(128), [0x80, 0x81, 0x00]);
    assert_eq!(enc(0x0fff_ffff), [0x80, 0xff, 0xff, 0xff, 0x7f]);
    // Non-minimal and over-long numbers are rejected.
    assert!(Command::decode(&[0x80, 0x80, 0x01], 0).is_err());
    assert!(Command::decode(&[0x80, 0x81, 0x81, 0x81, 0x81, 0x01], 0).is_err());
    // Out-of-range constants do not encode.
    assert!(Command::Wait(Value::Const(-1))
        .encode(&mut Vec::new())
        .is_err());
    let pan = Command::Param {
        op: ParamOp::Pan,
        value: Value::Const(256),
    };
    assert!(pan.encode(&mut Vec::new()).is_err());
}

#[test]
fn malformed_commands() {
    // Unknown opcode, truncation, prefixes on commands without values, nested _if.
    for bad in [
        &[0x82][..],
        &[0x90],
        &[0xe2, 0, 0],
        &[0x94, 0x00],
        &[0x00, 0x40],
        &[0xa0, 0x94, 0, 0, 0, 0],
        &[0xa1, 0xff, 0],
        &[0xa2, 0xa2, 0xff],
    ] {
        assert!(Command::decode(bad, 0).is_err(), "{bad:02x?}");
    }
}

fn encode(cmds: &[Command]) -> Vec<u8> {
    let mut b = Vec::new();
    for c in cmds {
        c.encode(&mut b).unwrap();
    }
    b
}

#[test]
fn flow_decode_and_relayout() {
    // 0: alloctrack; 3: opentrack 1 -> T1; 8: call SUB; 12: jump LOOP(8)... built by hand.
    let t1 = 0x14u32;
    let sub = 0x1du32;
    let mut b = encode(&[
        Command::AllocTrack(0x0003), // 0x00 (3)
        Command::OpenTrack {
            track: 1,
            offset: t1,
        }, // 0x03 (5)
        Command::Call(sub),          // 0x08 (4)
        Command::Note {
            key: 60,
            velocity: 100,
            length: Value::Const(24),
        }, // 0x0c (3)
        Command::Jump(0x08),         // 0x0f (4)
        Command::Fin,                // 0x13 unreachable
    ]);
    assert_eq!(b.len(), 0x14);
    b.extend(encode(&[
        Command::Param {
            op: ParamOp::LoopStart,
            value: Value::Const(2),
        }, // 0x14 (2)
        Command::Wait(Value::Const(48)), // 0x16 (2)
        Command::LoopEnd,                // 0x18
        Command::Fin,                    // 0x19
    ]));
    b.extend_from_slice(&[0x00, 0x00, 0x00]); // 0x1a: padding, unreachable
    assert_eq!(b.len(), sub as usize);
    b.extend(encode(&[
        Command::Param {
            op: ParamOp::Volume,
            value: Value::Const(100),
        },
        Command::Return,
    ]));
    b.push(0x00);

    let d = SeqData::decode(&b, &[0]).unwrap();
    assert_eq!(d.encode().unwrap(), b);
    assert!(matches!(
        d.items[5],
        SeqItem::Unreachable {
            offset: 0x13,
            command: Command::Fin
        }
    ));
    assert!(d
        .items
        .iter()
        .any(|i| matches!(i, SeqItem::Raw { offset: 0x1a, .. })));
    assert!(d.to_text(&[0]).contains("L_000008:"));

    // Insert a command before the jump target and relayout: the target (the call)
    // moves by the inserted command's size, and so does every later offset.
    let mut e = d.clone();
    let at = e.index_of(0x08).unwrap();
    e.items.insert(
        at,
        SeqItem::Command {
            offset: nds_snd::seq::NEW_ITEM,
            command: Command::Wait(Value::Const(1)),
        },
    );
    let mut entries = [0u32];
    e.relayout(&mut entries).unwrap();
    let out = e.encode().unwrap();
    assert_eq!(out.len(), b.len() + 2);
    let again = SeqData::decode(&out, &entries).unwrap();
    let jump = again.commands().find_map(|(_, c)| match c {
        Command::Jump(t) => Some(*t),
        _ => None,
    });
    assert_eq!(jump, Some(0x0a));

    // MIDI: two tracks plus conductor, notes present, loop markers.
    let smf = midi::seq_to_smf(&d, 0, &midi::ExportOptions::default()).unwrap();
    assert_eq!(&smf[..4], b"MThd");
    assert_eq!(u16::from_be_bytes([smf[10], smf[11]]), 3);
    assert_eq!(u16::from_be_bytes([smf[12], smf[13]]), 48);
    assert!(smf.windows(3).any(|w| w == [0x90, 60, 100]));
    assert!(smf.windows(8).any(|w| w == b"loop_end"));

    // Branches out of range and overlapping commands are errors.
    assert!(SeqData::decode(&encode(&[Command::Jump(0x100)]), &[0]).is_err());
    let overlap = encode(&[Command::Jump(1)]);
    assert!(SeqData::decode(&overlap, &[0]).is_err());
}

#[test]
fn sseq_and_ssar_round_trip() {
    let data = encode(&[
        Command::Param {
            op: ParamOp::Tempo,
            value: Value::Const(140),
        },
        Command::Note {
            key: 72,
            velocity: 80,
            length: Value::Const(12),
        },
        Command::Fin,
    ]);
    let mut padded = data.clone();
    padded.resize(8, 0);
    let s = Sseq {
        version: 0x0100,
        data: SeqData::decode(&padded, &[0]).unwrap(),
        gap: vec![],
        trailing: vec![],
    };
    let bytes = s.to_bytes().unwrap();
    assert_eq!(&bytes[..4], b"SSEQ");
    assert_eq!(
        u32::from_le_bytes(bytes[0x18..0x1c].try_into().unwrap()),
        0x1c
    );
    assert_eq!(Sseq::parse(&bytes).unwrap(), s);
    assert!(midi::sseq_to_smf(&s)
        .unwrap()
        .windows(3)
        .any(|w| w == [0x90, 72, 80]));

    let param = SeqParam {
        bank_no: 3,
        volume: 127,
        channel_prio: 64,
        player_prio: 64,
        player_no: 1,
        reserved: 0,
    };
    let ssar = Ssar {
        version: 0x0100,
        entries: vec![
            SsarEntry {
                offset: Some(0),
                param,
            },
            SsarEntry {
                offset: None,
                param: SeqParam::default(),
            },
            SsarEntry {
                offset: Some(3),
                param,
            },
        ],
        data: SeqData::decode(&padded, &[0, 3]).unwrap(),
        gap: vec![],
        trailing: vec![0; 4],
    };
    let bytes = ssar.to_bytes().unwrap();
    assert_eq!(&bytes[..4], b"SSAR");
    let back = Ssar::parse(&bytes).unwrap();
    assert_eq!(back, ssar);
    assert_eq!(back.to_bytes().unwrap(), bytes);
    assert!(midi::ssar_to_smf(&back, 1).is_err());
    assert!(midi::ssar_to_smf(&back, 2).is_ok());
    assert_eq!(
        back.to_json(None)["sequences"][1]["offset"],
        serde_json::Value::Null
    );

    // Bad signature and truncation.
    let mut bad = bytes.clone();
    bad[0] = b'X';
    assert!(Ssar::parse(&bad).is_err());
    assert!(Ssar::parse(&bytes[..20]).is_err());
    assert!(Sseq::parse(&bytes).is_err());
}

fn param(w: u16, key: u8) -> InstParam {
    InstParam {
        wave: [w, 1],
        original_key: key,
        attack: 127,
        decay: 100,
        sustain: 90,
        release: 255,
        pan: 64,
    }
}

fn sample_bank() -> Sbnk {
    let instruments = vec![
        Instrument::Single {
            kind: INST_PCM,
            param: param(4, 60),
        },
        Instrument::Invalid { raw: 0 },
        Instrument::Single {
            kind: INST_PSG,
            param: param(3, 69),
        },
        Instrument::Single {
            kind: INST_NOISE,
            param: param(0, 60),
        },
        Instrument::DrumSet {
            min: 36,
            max: 38,
            notes: (0..3)
                .map(|k| InstData {
                    kind: INST_PCM,
                    padding: 0,
                    param: param(k, 36 + k as u8),
                })
                .collect(),
        },
        Instrument::KeySplit {
            keys: [0, 59, 127, 0, 0, 0, 0, 0],
            regions: (0..3)
                .map(|k| InstData {
                    kind: INST_PCM,
                    padding: 0,
                    param: param(10 + k, 60),
                })
                .collect(),
        },
    ];
    let mut b = Sbnk {
        version: 0x0100,
        wave_arc_links: [0; 32],
        instruments,
        placement: vec![],
        gaps: vec![],
        tail: vec![],
        trailing: vec![],
    };
    b.placement = b.canonical_placement();
    b.tail = vec![0; b.canonical_tail_len()];
    b
}

#[test]
fn sbnk_round_trip() {
    let b = sample_bank();
    let bytes = b.to_bytes().unwrap();
    assert_eq!(bytes.len() % 4, 0);
    let back = Sbnk::parse(&bytes).unwrap();
    assert_eq!(back, b);
    assert_eq!(
        back.instruments[5].regions()[0].0..=back.instruments[5].regions()[0].1,
        0..=0
    );
    let j = back.to_json(None);
    assert_eq!(j["instruments"][3]["type"], "DRUM_SET");
    assert_eq!(j["instruments"][0]["envelope"]["release"], "DISABLE");

    // Reordered and shared records keep their placement.
    let mut r = b.clone();
    r.placement = vec![Some(4), None, Some(3), Some(2), Some(1), Some(0)];
    let rb = r.to_bytes().unwrap();
    assert_eq!(Sbnk::parse(&rb).unwrap(), r);
    let mut s = b.clone();
    s.instruments[1] = s.instruments[0].clone();
    s.placement[1] = Some(0);
    s.placement[2..].iter_mut().for_each(|p| *p = p.map(|k| k));
    let sb = s.to_bytes().unwrap();
    assert_eq!(Sbnk::parse(&sb).unwrap(), s);

    // Unknown instrument type, drum range inverted, truncated.
    let mut bad = bytes.clone();
    bad[0x3c] = 0x07;
    assert!(Sbnk::parse(&bad).is_err());
    let mut bad = bytes.clone();
    let drum = u32::from_le_bytes(bad[0x3c + 16..0x3c + 20].try_into().unwrap());
    assert_eq!(drum as u8, INST_DRUM_SET);
    let off = (drum >> 8) as usize;
    bad.swap(off, off + 1);
    assert!(Sbnk::parse(&bad).is_err());
    assert!(Sbnk::parse(&bytes[..0x40]).is_err());
}

fn sample_sdat() -> Sdat {
    let seq = Sseq {
        version: 0x0100,
        data: SeqData::decode(
            &encode(&[
                Command::Note {
                    key: 60,
                    velocity: 100,
                    length: Value::Const(48),
                },
                Command::Fin,
            ]),
            &[0],
        )
        .unwrap(),
        gap: vec![],
        trailing: vec![],
    };
    let files = vec![
        SdatFile {
            offset: 0,
            data: seq.to_bytes().unwrap(),
            mem: 0,
            reserved: 0,
        },
        SdatFile {
            offset: 0,
            data: sample_bank().to_bytes().unwrap(),
            mem: 0,
            reserved: 0,
        },
        SdatFile {
            offset: 0,
            data: b"SWAR-opaque".to_vec(),
            mem: 0,
            reserved: 0,
        },
    ];
    let p = SeqParam {
        bank_no: 0,
        volume: 100,
        channel_prio: 64,
        player_prio: 64,
        player_no: 0,
        reserved: 0,
    };
    let info = Info {
        seqs: vec![
            Some(SeqInfo {
                file_id: 0,
                param: p,
            }),
            None,
        ],
        seq_arcs: vec![],
        banks: vec![Some(BankInfo {
            file_id: 1,
            wave_arc_no: [0, 0xffff, 0xffff, 0xffff],
        })],
        wave_arcs: vec![Some(WaveArcInfo {
            file_id: 2,
            flags: 1,
        })],
        players: vec![Some(PlayerInfo {
            seq_max: 1,
            padding: 0,
            alloc_ch_bit_flag: 0xffff,
            heap_size: 0,
        })],
        groups: vec![Some(vec![GroupItem {
            kind: 0,
            load_flag: 0xff,
            padding: 0,
            index: 0,
        }])],
        strm_players: vec![Some(StrmPlayerInfo {
            num_channels: 1,
            ch_no_list: [0xff; 23],
        })],
        strms: vec![
            None,
            Some(StrmInfo {
                file_id: 2,
                volume: 127,
                player_prio: 64,
                player_no: 0,
                flags: 0,
                reserved: 0,
            }),
        ],
        reserved: [0; 24],
    };
    let mut names: [Option<Vec<Option<String>>>; 8] = Default::default();
    names[0] = Some(vec![Some("SEQ_A".into()), None]);
    names[2] = Some(vec![Some("BANK_A".into())]);
    names[3] = Some(vec![Some("WAVE_A".into())]);
    names[4] = Some(vec![Some("PLAYER_A".into())]);
    names[5] = Some(vec![Some("GROUP_A".into())]);
    names[6] = Some(vec![None]);
    names[7] = Some(vec![None, Some("STRM_B".into())]);
    let symbols = Symbols {
        names,
        seq_arcs: Some(vec![]),
        reserved: [0; 24],
    };
    Sdat {
        version: 0x0100,
        header_reserved: vec![0; 16],
        symbols: Some(symbols),
        symbols_raw: None,
        info,
        files,
        file_layout: FileLayout::Aligned(32),
        trailing: vec![],
    }
}

#[test]
fn sdat_unresolvable_symbols_kept_verbatim() {
    let bytes = sample_sdat().to_bytes().unwrap();
    // Point the first sequence symbol past the end of SYMB, as an overwritten block does.
    let symb = u32::from_le_bytes(bytes[0x10..0x14].try_into().unwrap()) as usize;
    let seq_tab =
        symb + u32::from_le_bytes(bytes[symb + 8..symb + 12].try_into().unwrap()) as usize;
    let mut bad = bytes.clone();
    bad[seq_tab + 4..seq_tab + 8].copy_from_slice(&0x674e_2f26u32.to_le_bytes());
    let s = Sdat::parse(&bad).unwrap();
    assert!(s.symbols.is_none());
    assert!(s.symbols_raw.is_some());
    assert_eq!(s.to_bytes().unwrap(), bad);
}

#[test]
fn sdat_round_trip_lookup_and_repack() {
    let s = sample_sdat();
    let bytes = s.to_bytes().unwrap();
    assert_eq!(&bytes[..4], b"SDAT");
    let back = Sdat::parse(&bytes).unwrap();
    assert_eq!(back, s);
    assert_eq!(back.to_bytes().unwrap(), bytes);
    assert_eq!(
        back.extract(Section::Seq, "SEQ_A"),
        Some(&s.files[0].data[..])
    );
    assert_eq!(
        back.extract(Section::Strm, "STRM_B"),
        Some(&b"SWAR-opaque"[..])
    );
    assert_eq!(back.lookup(Section::Bank, "nope"), None);
    assert_eq!(back.entries().len(), 2 + 1 + 1 + 1 + 1 + 1 + 2);
    assert!(back.to_json()["sections"]["seq"][1]["absent"]
        .as_bool()
        .unwrap());
    for f in &back.files {
        let off = bytes
            .windows(f.data.len())
            .position(|w| w == &f.data[..])
            .unwrap();
        assert_eq!(off % 32, 0);
    }

    // Sequence archives with names, absent tables, and several archives.
    let mut a = s.clone();
    a.info.seq_arcs = vec![Some(0), Some(0), None];
    a.symbols.as_mut().unwrap().seq_arcs = Some(vec![
        SeqArcSymbols {
            name: Some("ARC_A".into()),
            sequences: Some(vec![Some("A0".into()), None, Some("A2".into())]),
        },
        SeqArcSymbols {
            name: None,
            sequences: None,
        },
        SeqArcSymbols {
            name: Some("ARC_C".into()),
            sequences: Some(vec![Some("C0".into())]),
        },
    ]);
    let ab = a.to_bytes().unwrap();
    let back = Sdat::parse(&ab).unwrap();
    assert_eq!(back, a);
    assert_eq!(back.seq_arc_names(2).unwrap()[0].as_deref(), Some("C0"));

    // Packed layout and growth.
    let mut p = s.clone();
    p.file_layout = FileLayout::Aligned(4);
    let pb = p.to_bytes().unwrap();
    assert!(pb.len() < bytes.len());
    assert_eq!(
        Sdat::parse(&pb).unwrap().file_layout,
        FileLayout::Aligned(4)
    );
    let mut g = s.clone();
    g.replace_file(2, vec![0x5a; 100]).unwrap();
    let gb = g.to_bytes().unwrap();
    assert_eq!(Sdat::parse(&gb).unwrap().files[2].data, vec![0x5a; 100]);
    assert!(g.replace_file(9, vec![]).is_err());

    // Without symbols.
    let mut n = s.clone();
    n.symbols = None;
    let nb = n.to_bytes().unwrap();
    assert_eq!(u16::from_le_bytes([nb[14], nb[15]]), 3);
    assert_eq!(Sdat::parse(&nb).unwrap(), n);

    // Malformed: truncated, bad block offset, FILE count mismatch.
    assert!(Sdat::parse(&bytes[..bytes.len() - 1]).is_err());
    let mut bad = bytes.clone();
    bad[0x18] ^= 0x04;
    assert!(Sdat::parse(&bad).is_err());
    let file_off = u32::from_le_bytes(bytes[0x28..0x2c].try_into().unwrap()) as usize;
    let mut bad = bytes.clone();
    bad[file_off + 8] += 1;
    assert!(Sdat::parse(&bad).is_err());
}

#[test]
fn sdat_explicit_layout_is_kept() {
    let s = sample_sdat();
    let mut bytes = s.to_bytes().unwrap();
    // Dirty a padding byte between two images: the layout becomes explicit, still exact.
    let fat = u32::from_le_bytes(bytes[0x20..0x24].try_into().unwrap()) as usize;
    // The last image (11 bytes) is followed by zero padding to the block end.
    let e = fat + 12 + 2 * 16;
    let end = u32::from_le_bytes(bytes[e..e + 4].try_into().unwrap()) as usize
        + u32::from_le_bytes(bytes[e + 4..e + 8].try_into().unwrap()) as usize;
    assert_eq!(end % 32, 11);
    bytes[end] = 0xee;
    let p = Sdat::parse(&bytes).unwrap();
    assert!(matches!(p.file_layout, FileLayout::Explicit { .. }));
    assert_eq!(p.to_bytes().unwrap(), bytes);
}

#[test]
fn parsed_files_record_their_archive_offsets() {
    let sdat = sample_sdat();
    let bytes = sdat.to_bytes().unwrap();
    let back = Sdat::parse(&bytes).unwrap();
    for f in &back.files {
        let o = f.offset as usize;
        assert_eq!(&bytes[o..o + f.data.len()], f.data.as_slice());
    }
}
