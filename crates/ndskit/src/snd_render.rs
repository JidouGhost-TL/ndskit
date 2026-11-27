//! `ndskit audio render`: play one NITRO-Composer sequence of an SDAT through the NitroSDK
//! SND driver emulation of the standalone `nitro-sequencer` crate and write the mixed output as
//! WAV.
//!
//! The driver (sequencer, envelopes, LFOs, channel allocation, register writes) is a port
//! of the retail ARM7 driver and its per-tick register state is byte-exact against the
//! retail drivers over the `snd-synth-render` corpus key. The PCM mix comes from
//! `nds-spu`'s hardware model, which follows the NITRO Programming Manual's block diagram
//! but is not verified against hardware; the WAV is therefore a model render, not a capture.

use std::fmt::Write as _;

use ndskit::fs::FileSystem;
use ndskit::snd::sdat::{Sdat, Section};
use ndskit::snd::ssar::Ssar;
use nitro_sequencer::{Renderer, SequenceData, Variant, TICK_TIMER_CLOCKS};
use serde_json::json;

use crate::Report;

type R<T> = Result<T, String>;

/// Which sequence to play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeqSel {
    /// The first SEQ record that has a bank.
    First,
    /// SEQ record by index.
    Index(usize),
    /// SEQ record by symbol name.
    Name(String),
    /// Sequence `sub` of SEQARC record `arc`.
    Arc(usize, usize),
}

impl SeqSel {
    /// `N`, `NAME`, or `ARC:SUB`.
    pub fn parse(s: &str) -> Self {
        if let Some((a, b)) = s.split_once(':') {
            if let (Ok(a), Ok(b)) = (a.parse(), b.parse()) {
                return SeqSel::Arc(a, b);
            }
        }
        match s.parse() {
            Ok(i) => SeqSel::Index(i),
            Err(_) => SeqSel::Name(s.to_string()),
        }
    }
}

/// Options of a render.
#[derive(Debug, Clone)]
pub struct RenderOpts {
    pub seq: SeqSel,
    /// Which SDAT of a cartridge image (in filesystem order).
    pub sdat: usize,
    /// Stop after this many seconds even if the sequence loops.
    pub seconds: f64,
    /// `nitro2` / `nitro4` / `auto` (detect from the image's ARM7 module).
    pub driver: String,
    /// Scale the output so its peak is at -1 dBFS.
    pub normalize: bool,
    /// Also write the per-tick sound-register states (0x120 bytes per tick) here.
    pub registers: Option<String>,
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// The SDATs of a file: the file itself, or every SDAT in a cartridge image's filesystem,
/// with the ARM7 module when there is one.
/// Named SDAT images plus the ARM7 module.
type Found = (Vec<(String, Vec<u8>)>, Option<Vec<u8>>);

fn sdats(path: &str, data: &[u8]) -> R<Found> {
    if data.get(..4) == Some(b"SDAT") {
        return Ok((vec![(path.to_string(), data.to_vec())], None));
    }
    let fs = FileSystem::parse(data)
        .map_err(|e| format!("{path}: not an SDAT or cartridge image ({e})"))?;
    let mut out = Vec::new();
    for f in fs.files() {
        if let Ok(b) = fs.data(data, f.id) {
            if b.get(..4) == Some(b"SDAT") {
                out.push((f.display_path(), b.to_vec()));
            }
        }
    }
    let arm7 = (data.len() >= 0x40).then(|| {
        let (off, size) = (u32le(data, 0x30) as usize, u32le(data, 0x3C) as usize);
        data.get(off..off.saturating_add(size)).map(|b| b.to_vec())
    });
    Ok((out, arm7.flatten()))
}

/// Render one sequence to WAV at `output`.
pub fn render(path: &str, output: &str, o: &RenderOpts) -> R<Report> {
    let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let (list, arm7) = sdats(path, &data)?;
    let (sdat_name, sdat_bytes) = list
        .get(o.sdat)
        .ok_or_else(|| format!("{path}: no SDAT #{} ({} found)", o.sdat, list.len()))?;
    let sdat = Sdat::parse(sdat_bytes).map_err(|e| format!("{sdat_name}: {e}"))?;

    // the sequence, its offset and its bank number
    let file = |id: u32| sdat.files.get(id as usize).map(|f| f.data.as_slice());
    let (label, seq, offset, bank_no) = match &o.seq {
        SeqSel::Arc(a, i) => {
            let fid = sdat
                .info
                .file_id(Section::SeqArc, *a)
                .ok_or(format!("no SEQARC {a}"))?;
            let bytes = file(fid).ok_or(format!("SEQARC {a}: no file"))?;
            let ssar = Ssar::parse(bytes).map_err(|e| format!("SEQARC {a}: {e}"))?;
            let e = ssar
                .entries
                .get(*i)
                .ok_or(format!("SEQARC {a} has no sequence {i}"))?;
            let off = e.offset.ok_or(format!("SEQARC {a}:{i} is empty"))?;
            (format!("seqarc {a}:{i}"), bytes, off, e.param.bank_no)
        }
        sel => {
            let n = sdat.info.seqs.len();
            let idx = match sel {
                SeqSel::Index(i) => *i,
                SeqSel::Name(s) => sdat
                    .lookup(Section::Seq, s)
                    .ok_or(format!("no SEQ named {s}"))?,
                _ => (0..n)
                    .find(|&i| {
                        sdat.info.seqs[i].is_some_and(|q| {
                            sdat.info
                                .banks
                                .get(q.param.bank_no as usize)
                                .is_some_and(|b| b.is_some())
                        })
                    })
                    .ok_or("no SEQ record with a bank")?,
            };
            let q = sdat
                .info
                .seqs
                .get(idx)
                .copied()
                .flatten()
                .ok_or(format!("no SEQ {idx}"))?;
            let bytes = file(q.file_id).ok_or(format!("SEQ {idx}: no file"))?;
            let name = sdat
                .symbols
                .as_ref()
                .and_then(|s| s.name(Section::Seq, idx))
                .map(|n| format!(" ({n})"))
                .unwrap_or_default();
            (format!("seq {idx}{name}"), bytes, 0, q.param.bank_no)
        }
    };
    let bi = sdat
        .info
        .banks
        .get(bank_no as usize)
        .copied()
        .flatten()
        .ok_or(format!("bank {bank_no} not in the archive"))?;
    let bank = file(bi.file_id).ok_or(format!("bank {bank_no}: no file"))?;
    let mut waves: [Option<&[u8]>; 4] = [None; 4];
    for (slot, &w) in bi.wave_arc_no.iter().enumerate() {
        if w == 0xFFFF {
            continue;
        }
        if let Some(wa) = sdat.info.wave_arcs.get(w as usize).copied().flatten() {
            waves[slot] = file(wa.file_id).filter(|b| b.get(..4) == Some(b"SWAR"));
        }
    }

    // driver generation
    let detected = arm7.as_deref().and_then(Variant::detect);
    let (variant, source) = match o.driver.as_str() {
        "nitro2" => (Variant::NITRO_2, "option"),
        "nitro4" => (Variant::NITRO_4, "option"),
        _ => match detected {
            Some(v) => (v, "detected from the ARM7 module"),
            None => (Variant::NITRO_4, "default (no ARM7 driver found)"),
        },
    };
    let vname = if variant == Variant::NITRO_2 {
        "nitro2"
    } else {
        "nitro4"
    };

    let sd = SequenceData {
        seq,
        offset,
        bank,
        wave_archives: waves,
    };
    let mut r = Renderer::new(&sd, variant).map_err(|e| format!("{label}: {e}"))?;
    let (num, den) = nds_spu_rate();
    let max_ticks = ((o.seconds.max(0.0) * num as f64 / den as f64 * 512.0)
        / TICK_TIMER_CLOCKS as f64)
        .ceil() as u64;
    let mut pcm: Vec<i16> = Vec::new();
    let mut regs: Vec<u8> = Vec::new();
    let mut finished = false;
    for _ in 0..max_ticks.max(1) {
        r.tick();
        if o.registers.is_some() {
            regs.extend_from_slice(r.registers());
        }
        r.render_interval(&mut pcm);
        if r.is_finished() {
            finished = true;
            break;
        }
    }
    let peak = pcm.iter().map(|&s| i32::from(s).abs()).max().unwrap_or(0);
    let mut gain = 1.0f64;
    if o.normalize && peak > 0 {
        gain = 32767.0 * 0.891_250_938 / peak as f64;
        for s in &mut pcm {
            *s = (f64::from(*s) * gain).round().clamp(-32768.0, 32767.0) as i16;
        }
    }
    let rate = nitro_sequencer::nds_spu::OUTPUT_RATE_HZ;
    let wav = ndskit::snd_wave::wav::write(rate, 2, 16, &pcm, None).map_err(|e| e.to_string())?;
    std::fs::write(output, &wav).map_err(|e| format!("{output}: {e}"))?;
    if let Some(p) = &o.registers {
        std::fs::write(p, &regs).map_err(|e| format!("{p}: {e}"))?;
    }
    let frames = pcm.len() / 2;
    let doc = json!({
        "schema": "ndskit.audio-render/1",
        "input": path, "sdat": sdat_name, "sequence": label, "bank": bank_no,
        "driver": vname, "driver_source": source,
        "ticks": r.ticks(), "finished": finished,
        "frames": frames, "rate": rate, "seconds": frames as f64 / f64::from(rate),
        "peak": peak, "gain": gain, "output": output, "registers": o.registers,
        "accuracy": "driver register state byte-exact (snd-synth-render corpus key); PCM mix modelled from the NITRO Programming Manual, not hardware-verified",
    });
    let mut text = String::new();
    let _ = writeln!(
        text,
        "{label} of {sdat_name}: {} ticks, {:.2} s at {rate} Hz, driver {vname} ({source}){}",
        r.ticks(),
        frames as f64 / f64::from(rate),
        if finished {
            ""
        } else {
            ", stopped at the time limit"
        }
    );
    let _ = writeln!(text, "wrote {output}");
    Ok(Report::new(text, doc))
}

fn nds_spu_rate() -> (u32, u32) {
    nitro_sequencer::nds_spu::OUTPUT_RATE_FRACTION
}
