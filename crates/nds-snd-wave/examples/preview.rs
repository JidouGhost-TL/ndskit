//! Render one note of an SDAT bank instrument to WAV.
//!
//! `cargo run --release -p nds-snd-wave --example preview -- <file.sdat> <bank> <program>
//! <key> <velocity> <hold_ms> <out.wav>`; `<bank>` is a record index or a symbol name.

use nds_snd::{Sdat, Section};
use nds_snd_wave::preview::{render_from_sdat, Note};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 8 {
        eprintln!(
            "usage: preview <file.sdat> <bank> <program> <key> <velocity> <hold_ms> <out.wav>"
        );
        std::process::exit(2);
    }
    let sdat = Sdat::parse(&std::fs::read(&a[1]).unwrap()).unwrap();
    let bank = a[2]
        .parse::<usize>()
        .ok()
        .or_else(|| sdat.lookup(Section::Bank, &a[2]))
        .expect("no such bank");
    let note = Note {
        key: a[4].parse().unwrap(),
        velocity: a[5].parse().unwrap(),
        hold_ms: a[6].parse().unwrap(),
        ..Note::default()
    };
    let p = render_from_sdat(&sdat, bank, a[3].parse().unwrap(), &note).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    std::fs::write(&a[7], p.to_wav().unwrap()).unwrap();
    println!(
        "{}\t{} Hz\t{} samples\tkeys {}..={}\toriginal key {}\tADSR {} {} {} {}",
        a[7],
        p.rate,
        p.samples.len(),
        p.low_key,
        p.high_key,
        p.param.original_key,
        p.param.attack,
        p.param.decay,
        p.param.sustain,
        p.param.release
    );
}
