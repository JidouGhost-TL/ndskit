//! SDAT tool built on `nds-snd`.
//!
//! ```text
//! sdat list    <archive.sdat>
//! sdat get     <archive.sdat> <section> <name> <out-file>
//! sdat extract <archive.sdat> <out-dir>     # unpacked tree + JSON + MIDI
//! sdat repack  <archive.sdat> <out.sdat>    # parse and write back
//! ```
//!
//! `extract` writes `archive.json`, every file under `<section>/<name>.<ext>`, and the
//! neutral exports next to them: `seq/<name>.mid` and `.smft` (command listing),
//! `seqarc/<name>/<seq>.mid` plus `seqarc/<name>.json` and `.smft`, `bank/<name>.json`.
use nds_snd::{midi, sdat::Section, Sbnk, Sdat, Ssar, Sseq};
use std::path::Path;

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn section(name: &str) -> Section {
    *Section::ALL
        .iter()
        .find(|s| s.name() == name)
        .unwrap_or_else(|| panic!("unknown section {name}"))
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let usage = "usage: sdat list|get|extract|repack <archive.sdat> ...";
    let cmd = a.get(1).expect(usage);
    let bytes = std::fs::read(a.get(2).expect(usage)).expect("read archive");
    let sdat = Sdat::parse(&bytes).expect("parse SDAT");
    match cmd.as_str() {
        "list" => {
            for e in sdat.entries() {
                let size = e
                    .file_id
                    .and_then(|id| sdat.files.get(id as usize))
                    .map(|f| f.data.len());
                println!(
                    "{:<10} {:>5}  {:<40} file {:>6} {:>10}",
                    e.section.name(),
                    e.index,
                    e.display_name(),
                    e.file_id.map_or("-".into(), |f| f.to_string()),
                    size.map_or("-".into(), |s| s.to_string())
                );
            }
        }
        "get" => {
            let data = sdat
                .extract(section(&a[3]), &a[4])
                .unwrap_or_else(|| panic!("no {} named {}", a[3], a[4]));
            std::fs::write(&a[5], data).expect("write");
        }
        "repack" => {
            let out = sdat.to_bytes().expect("write SDAT");
            println!("byte-identical: {}", out == bytes);
            std::fs::write(&a[3], out).expect("write");
        }
        "extract" => {
            let root = Path::new(&a[3]);
            std::fs::create_dir_all(root).unwrap();
            std::fs::write(
                root.join("archive.json"),
                serde_json::to_string_pretty(&sdat.to_json()).unwrap(),
            )
            .unwrap();
            let wave_arc_name = |i: u16| -> Option<String> {
                (i != nds_snd::sdat::INVALID_WAVEARC_NO).then(|| {
                    sdat.entries()
                        .into_iter()
                        .find(|e| e.section == Section::WaveArc && e.index == i as usize)
                        .map_or(format!("wavearc_{i:04}"), |e| e.display_name())
                })
            };
            for e in sdat.entries() {
                let (Some(ext), Some(data)) =
                    (e.section.file_extension(), sdat.file_of(e.section, e.index))
                else {
                    continue;
                };
                let dir = root.join(e.section.name());
                std::fs::create_dir_all(&dir).unwrap();
                let stem = sanitize(&e.display_name());
                std::fs::write(dir.join(format!("{stem}.{ext}")), data).unwrap();
                match e.section {
                    Section::Seq => match Sseq::parse(data) {
                        Ok(s) => {
                            std::fs::write(dir.join(format!("{stem}.smft")), s.data.to_text(&[0]))
                                .unwrap();
                            match midi::sseq_to_smf(&s) {
                                Ok(m) => {
                                    std::fs::write(dir.join(format!("{stem}.mid")), m).unwrap()
                                }
                                Err(err) => eprintln!("{stem}: {err}"),
                            }
                        }
                        Err(err) => eprintln!("{stem}: {err}"),
                    },
                    Section::SeqArc => match Ssar::parse(data) {
                        Ok(s) => {
                            let names = sdat.seq_arc_names(e.index);
                            std::fs::write(
                                dir.join(format!("{stem}.json")),
                                serde_json::to_string_pretty(&s.to_json(names)).unwrap(),
                            )
                            .unwrap();
                            let starts: Vec<u32> =
                                s.entries.iter().filter_map(|e| e.offset).collect();
                            std::fs::write(
                                dir.join(format!("{stem}.smft")),
                                s.data.to_text(&starts),
                            )
                            .unwrap();
                            let sub = dir.join(&stem);
                            std::fs::create_dir_all(&sub).unwrap();
                            for i in 0..s.entries.len() {
                                if s.entries[i].offset.is_none() {
                                    continue;
                                }
                                let n = names
                                    .and_then(|n| n.get(i))
                                    .and_then(|n| n.clone())
                                    .unwrap_or(format!("seq_{i:04}"));
                                match midi::ssar_to_smf(&s, i) {
                                    Ok(m) => {
                                        std::fs::write(sub.join(format!("{}.mid", sanitize(&n))), m)
                                            .unwrap()
                                    }
                                    Err(err) => eprintln!("{stem}/{n}: {err}"),
                                }
                            }
                        }
                        Err(err) => eprintln!("{stem}: {err}"),
                    },
                    Section::Bank => match Sbnk::parse(data) {
                        Ok(b) => {
                            let arcs = sdat.info.banks[e.index]
                                .map(|bi| bi.wave_arc_no.map(wave_arc_name));
                            std::fs::write(
                                dir.join(format!("{stem}.json")),
                                serde_json::to_string_pretty(&b.to_json(arcs)).unwrap(),
                            )
                            .unwrap();
                        }
                        Err(err) => eprintln!("{stem}: {err}"),
                    },
                    _ => {}
                }
            }
        }
        _ => panic!("{usage}"),
    }
}
