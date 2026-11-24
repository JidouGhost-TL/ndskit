//! Export waves to WAV.
//!
//! `export <out-dir> <input>...` where each input is a `.swav`, `.swar` or `.strm` file, or
//! `<file.sdat>#<fat id>` for a member of a sound archive. A SWAV or STRM becomes one
//! `<name>.wav`; a SWAR becomes `<name>_<index>.wav` per wave. Looping waves carry a
//! `smpl` loop; the rate is the one the timer plays at. Prints one line per WAV.

use std::path::Path;

use nds_snd_wave::{sdat_walk, Strm, Swar, Swav};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: export <out-dir> <input>...");
        std::process::exit(2);
    }
    let out = Path::new(&a[1]);
    std::fs::create_dir_all(out).unwrap();
    for input in &a[2..] {
        let (path, id) = match input.rsplit_once('#') {
            Some((p, id)) => (p, Some(id.parse::<u32>().unwrap())),
            None => (input.as_str(), None),
        };
        let file = std::fs::read(path).unwrap();
        let stem = Path::new(path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let (name, bytes): (String, &[u8]) = match id {
            Some(id) => {
                let files = sdat_walk::files(&file).unwrap();
                let (_, b) = files
                    .into_iter()
                    .find(|(i, _)| *i == id)
                    .expect("no such FAT id");
                (format!("{stem}_{id}"), b)
            }
            None => (stem, &file),
        };
        let emit = |n: String, wav: Vec<u8>, what: String| {
            let p = out.join(format!("{n}.wav"));
            std::fs::write(&p, wav).unwrap();
            println!("{}\t{what}", p.display());
        };
        match &bytes[0..4] {
            b"SWAV" => {
                let s = Swav::parse(bytes).unwrap();
                let p = s.wave.param;
                emit(name, s.wave.to_wav().unwrap(), describe(&p));
            }
            b"SWAR" => {
                let s = Swar::parse(bytes).unwrap();
                for (i, w) in s.waves.iter().enumerate() {
                    emit(
                        format!("{name}_{i:03}"),
                        w.to_wav().unwrap(),
                        describe(&w.param),
                    );
                }
            }
            b"STRM" => {
                let s = Strm::parse(bytes).unwrap();
                let h = &s.head;
                let what = format!(
                    "STRM {} x{} {} Hz (timer {}), {} samples, {}",
                    h.format.label(),
                    h.channels,
                    h.timer_rate(),
                    h.timer,
                    h.sample_count,
                    if h.loop_flag {
                        format!("loop {}..{}", h.loop_start, h.sample_count)
                    } else {
                        "no loop".into()
                    }
                );
                emit(name, s.to_wav().unwrap(), what);
            }
            m => panic!("{input}: unsupported signature {m:?}"),
        }
    }
}

fn describe(p: &nds_snd_wave::WaveParam) -> String {
    format!(
        "{} {} Hz (timer {}, declared {}), {} samples, {}",
        p.format.label(),
        p.timer_rate(),
        p.timer,
        p.rate,
        p.sample_count(),
        if p.loop_flag {
            format!("loop {}..{}", p.loop_start_sample(), p.sample_count())
        } else {
            "no loop".into()
        }
    )
}
