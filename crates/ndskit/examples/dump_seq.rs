//! Scratch tool (not part of the published CLI): dump one SDAT sequence's raw seq/bank/swar
//! bytes plus its offset and ARM7 module, for feeding `nitro-sequencer`'s `snd_replay`
//! example directly (building an `nds-spu` golden corpus outside any repo).
//!
//! `dump_seq <rom_or_sdat> <sdat_index> <seq_selector> <out_dir>`
//! `seq_selector`: `first` (first SEQ with a bank), an index, or a symbol name.

use ndskit::fs::FileSystem;
use ndskit::snd::sdat::{Sdat, Section};
use std::fs;

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn sdats(data: &[u8]) -> (Vec<Vec<u8>>, Option<Vec<u8>>) {
    if data.get(..4) == Some(b"SDAT") {
        return (vec![data.to_vec()], None);
    }
    let fs = FileSystem::parse(data).expect("not an SDAT or cartridge image");
    let mut out = Vec::new();
    for f in fs.files() {
        if let Ok(b) = fs.data(data, f.id) {
            if b.get(..4) == Some(b"SDAT") {
                out.push(b.to_vec());
            }
        }
    }
    let arm7 = (data.len() >= 0x40).then(|| {
        let (off, size) = (u32le(data, 0x30) as usize, u32le(data, 0x3C) as usize);
        data.get(off..off.saturating_add(size)).map(|b| b.to_vec())
    });
    (out, arm7.flatten())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = fs::read(&a[1]).unwrap();
    let idx: usize = a[2].parse().unwrap();
    let sel = a[3].as_str();
    let out_dir = &a[4];
    fs::create_dir_all(out_dir).unwrap();

    let (list, arm7) = sdats(&data);
    let sdat_bytes = &list[idx];
    let sdat = Sdat::parse(sdat_bytes).unwrap();
    let file = |id: u32| sdat.files.get(id as usize).map(|f| f.data.as_slice());

    let n = sdat.info.seqs.len();
    let seq_idx = match sel {
        "first" => (0..n)
            .find(|&i| {
                sdat.info.seqs[i].is_some_and(|q| {
                    sdat.info
                        .banks
                        .get(q.param.bank_no as usize)
                        .is_some_and(|b| b.is_some())
                })
            })
            .expect("no SEQ record with a bank"),
        s => match s.parse::<usize>() {
            Ok(i) => i,
            Err(_) => sdat.lookup(Section::Seq, s).expect("no SEQ named"),
        },
    };
    let q = sdat.info.seqs[seq_idx].unwrap();
    let seq = file(q.file_id).unwrap();
    let bank_no = q.param.bank_no;
    let bi = sdat.info.banks[bank_no as usize].unwrap();
    let bank = file(bi.file_id).unwrap();
    let mut swar_count = 0;
    for (slot, &w) in bi.wave_arc_no.iter().enumerate() {
        if w == 0xFFFF {
            continue;
        }
        if let Some(wa) = sdat.info.wave_arcs.get(w as usize).copied().flatten() {
            if let Some(b) = file(wa.file_id).filter(|b| b.get(..4) == Some(b"SWAR")) {
                fs::write(format!("{out_dir}/swar{slot}"), b).unwrap();
                swar_count += 1;
            }
        }
    }
    fs::write(format!("{out_dir}/seq"), seq).unwrap();
    fs::write(format!("{out_dir}/bank"), bank).unwrap();
    if let Some(a7) = &arm7 {
        fs::write(format!("{out_dir}/arm7"), a7).unwrap();
    }
    let meta = serde_json::json!({
        "offset": 0, "seq_index": seq_idx, "bank_no": bank_no, "swar_count": swar_count,
        "has_arm7": arm7.is_some(),
    });
    fs::write(
        format!("{out_dir}/meta.json"),
        serde_json::to_vec_pretty(&meta).unwrap(),
    )
    .unwrap();
    println!(
        "seq {seq_idx} bank {bank_no}: {} bytes seq, {} bytes bank, {swar_count} swar(s), arm7 {}",
        seq.len(),
        bank.len(),
        arm7.is_some()
    );
}
