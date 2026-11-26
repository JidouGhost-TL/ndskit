//! SBNK: an instrument bank.
//!
//! Structures from NitroSDK `include/nitro/snd/common/bank.h`: `SNDBankData` (file
//! header `'SBNK'`, a `'DATA'` block, four `SNDWaveArcLink`s — runtime pointers, zero in
//! files — `instCount`, then one `u32` per program number), `SNDInstParam`,
//! `SNDInstData`, `SNDKeySplit` and `SNDDrumSet`; instrument types are `SNDInstType`.
//! Each table word holds the instrument type in its low 8 bits and the file offset of
//! the instrument's data in the upper 24 (confirmed over the corpus).
//!
//! Instrument semantics are from the NITRO-Composer Bank Data Manual: PCM/PSG/noise
//! instruments (§4.2–4.4), drum sets (§5: one instrument per key `min..=max`), key
//! splits (§6: up to `SND_INST_KEYSPLIT_MAX` regions, each covering keys up to its
//! `key[i]`; unused slots are 0), and ADSR values 0–127 with release 255 =
//! `SND_BANK_DISABLE_RELEASE`. For PCM instruments `wave[0]` is the wave index and
//! `wave[1]` the bank's wave archive slot (0–3, see `NNSSndArcBankInfo::waveArcNo`); for
//! PSG `wave[0]` is the duty (0–6 = 1/8–7/8).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::error::{align_up, count_at, put_u16, put_u32, slice, u32_at, Result, SndError};
use nds_nitro::{NitroFile, Signature, BLOCK_HEADER_SIZE, FILE_HEADER_SIZE};
use serde_json::json;

pub const INST_PCM: u8 = 0x01;
pub const INST_PSG: u8 = 0x02;
pub const INST_NOISE: u8 = 0x03;
pub const INST_DIRECTPCM: u8 = 0x04;
pub const INST_NULL: u8 = 0x05;
pub const INST_DRUM_SET: u8 = 0x10;
pub const INST_KEY_SPLIT: u8 = 0x11;
/// `SND_INST_KEYSPLIT_MAX`.
pub const KEYSPLIT_MAX: usize = 8;
/// `SND_BANK_DISABLE_RELEASE`.
pub const DISABLE_RELEASE: u8 = 255;

/// Offset of the instrument table in the file.
const TABLE_OFFSET: usize = FILE_HEADER_SIZE + BLOCK_HEADER_SIZE + 32 + 4;

/// `SNDInstParam` (10 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InstParam {
    pub wave: [u16; 2],
    pub original_key: u8,
    pub attack: u8,
    pub decay: u8,
    pub sustain: u8,
    pub release: u8,
    pub pan: u8,
}

impl InstParam {
    pub const SIZE: usize = 10;

    fn parse(b: &[u8], off: usize) -> Result<Self> {
        let s = slice(b, off, Self::SIZE, "SNDInstParam")?;
        Ok(Self {
            wave: [
                u16::from_le_bytes([s[0], s[1]]),
                u16::from_le_bytes([s[2], s[3]]),
            ],
            original_key: s[4],
            attack: s[5],
            decay: s[6],
            sustain: s[7],
            release: s[8],
            pan: s[9],
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        put_u16(out, self.wave[0]);
        put_u16(out, self.wave[1]);
        out.extend_from_slice(&[
            self.original_key,
            self.attack,
            self.decay,
            self.sustain,
            self.release,
            self.pan,
        ]);
    }

    fn to_json(self, kind: u8) -> serde_json::Value {
        let mut v = json!({
            "type": type_name(kind),
            "original_key": self.original_key,
            "envelope": {
                "attack": self.attack, "decay": self.decay, "sustain": self.sustain,
                "release": if self.release == DISABLE_RELEASE { json!("DISABLE") } else { json!(self.release) },
            },
            "pan": self.pan,
        });
        match kind {
            INST_PCM | INST_DIRECTPCM => {
                v["wave"] = json!({ "index": self.wave[0], "wave_arc_slot": self.wave[1] })
            }
            INST_PSG => {
                v["duty"] = json!(format!("DUTY_{}_8", self.wave[0] as u32 + 1));
                v["wave_raw"] = json!(self.wave);
            }
            _ => v["wave_raw"] = json!(self.wave),
        }
        v
    }
}

/// `SNDInstData` (12 bytes): a typed instrument inside a drum set or key split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InstData {
    pub kind: u8,
    pub padding: u8,
    pub param: InstParam,
}

impl InstData {
    pub const SIZE: usize = 12;

    fn parse(b: &[u8], off: usize) -> Result<Self> {
        let s = slice(b, off, Self::SIZE, "SNDInstData")?;
        Ok(Self {
            kind: s[0],
            padding: s[1],
            param: InstParam::parse(b, off + 2)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&[self.kind, self.padding]);
        self.param.write(out);
    }
}

/// One program number's entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Instrument {
    /// `SND_INST_INVALID`: no instrument. `raw` is the table word (normally 0).
    Invalid { raw: u32 },
    /// PCM, PSG, noise, direct PCM or null: one `SNDInstParam`.
    Single { kind: u8, param: InstParam },
    /// `SND_INST_DRUM_SET`: `notes[k - min]` plays key `k` for `k` in `min..=max`.
    DrumSet {
        min: u8,
        max: u8,
        notes: Vec<InstData>,
    },
    /// `SND_INST_KEY_SPLIT`: region `i` covers keys up to `keys[i]` (unused slots 0).
    KeySplit {
        keys: [u8; KEYSPLIT_MAX],
        regions: Vec<InstData>,
    },
}

impl Instrument {
    fn kind(&self) -> u8 {
        match self {
            Instrument::Invalid { raw } => *raw as u8,
            Instrument::Single { kind, .. } => *kind,
            Instrument::DrumSet { .. } => INST_DRUM_SET,
            Instrument::KeySplit { .. } => INST_KEY_SPLIT,
        }
    }

    fn data_len(&self) -> usize {
        match self {
            Instrument::Invalid { .. } => 0,
            Instrument::Single { .. } => InstParam::SIZE,
            Instrument::DrumSet { notes, .. } => 2 + notes.len() * InstData::SIZE,
            Instrument::KeySplit { regions, .. } => KEYSPLIT_MAX + regions.len() * InstData::SIZE,
        }
    }

    fn write_data(&self, out: &mut Vec<u8>) {
        match self {
            Instrument::Invalid { .. } => {}
            Instrument::Single { param, .. } => param.write(out),
            Instrument::DrumSet { min, max, notes } => {
                out.extend_from_slice(&[*min, *max]);
                notes.iter().for_each(|n| n.write(out));
            }
            Instrument::KeySplit { keys, regions } => {
                out.extend_from_slice(keys);
                regions.iter().for_each(|n| n.write(out));
            }
        }
    }

    /// Every (key range, instrument data) this program plays.
    pub fn regions(&self) -> Vec<(u8, u8, u8, InstParam)> {
        match self {
            Instrument::Invalid { .. } => vec![],
            Instrument::Single { kind, param } => vec![(0, 127, *kind, *param)],
            Instrument::DrumSet { min, notes, .. } => notes
                .iter()
                .enumerate()
                .map(|(i, n)| (min + i as u8, min + i as u8, n.kind, n.param))
                .collect(),
            Instrument::KeySplit { keys, regions } => {
                let mut lo = 0u8;
                regions
                    .iter()
                    .enumerate()
                    .map(|(i, n)| {
                        let r = (lo, keys[i], n.kind, n.param);
                        lo = keys[i].saturating_add(1);
                        r
                    })
                    .collect()
            }
        }
    }
}

/// Human name of an `SNDInstType`.
pub fn type_name(kind: u8) -> &'static str {
    match kind {
        0 => "INVALID",
        INST_PCM => "PCM",
        INST_PSG => "PSG",
        INST_NOISE => "NOISE",
        INST_DIRECTPCM => "DIRECTPCM",
        INST_NULL => "NULL",
        INST_DRUM_SET => "DRUM_SET",
        INST_KEY_SPLIT => "KEY_SPLIT",
        _ => "UNKNOWN",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sbnk {
    pub version: u16,
    /// The four `SNDWaveArcLink` slots as stored (runtime pointers; zero in files).
    pub wave_arc_links: [u8; 32],
    /// Indexed by program number.
    pub instruments: Vec<Instrument>,
    /// Data placement: `placement[prg]` is the ordinal of the program's data record in
    /// file order (`None` for invalid entries). The converter does not always store
    /// records in program order (key splits, for one, can follow their own order), and
    /// programs may share one record; [`Sbnk::canonical_placement`] gives program order.
    pub placement: Vec<Option<u32>>,
    /// Bytes stored before each data record that no program references (orphaned
    /// records left by the converter), indexed by record ordinal; empty normally.
    pub gaps: Vec<Vec<u8>>,
    /// Bytes after the last instrument up to the end of the block (alignment).
    pub tail: Vec<u8>,
    /// Bytes after the file's `fileSize` (alignment padding added by the archive).
    pub trailing: Vec<u8>,
}

impl Sbnk {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let file = NitroFile::parse_expecting(bytes, b"SBNK")?;
        if file.header.header_size as usize != FILE_HEADER_SIZE
            || file.blocks.len() != 1
            || !file.blocks[0].kind.is(b"DATA")
            || !file.slack().is_empty()
        {
            return Err(SndError::Malformed(
                "SBNK must hold exactly one DATA block".into(),
            ));
        }
        let b = file.bytes;
        let mut wave_arc_links = [0u8; 32];
        wave_arc_links.copy_from_slice(slice(
            b,
            FILE_HEADER_SIZE + BLOCK_HEADER_SIZE,
            32,
            "SBNK links",
        )?);
        let count = count_at(b, TABLE_OFFSET - 4, "SBNK instCount")? as usize;
        let mut instruments = Vec::with_capacity(count);
        let mut offsets = Vec::with_capacity(count);
        for i in 0..count {
            let word = u32_at(b, TABLE_OFFSET + i * 4, "SBNK instOffset")?;
            let kind = word as u8;
            let off = (word >> 8) as usize;
            let inst = match kind {
                0 => Instrument::Invalid { raw: word },
                INST_PCM..=INST_NULL => Instrument::Single {
                    kind,
                    param: InstParam::parse(b, off)?,
                },
                INST_DRUM_SET => {
                    let s = slice(b, off, 2, "SNDDrumSet")?;
                    let (min, max) = (s[0], s[1]);
                    if min > max || max > 127 {
                        return Err(SndError::InvalidField {
                            what: "drum set key range",
                            offset: off,
                            value: ((min as u64) << 8) | max as u64,
                        });
                    }
                    let notes = (0..=(max - min) as usize)
                        .map(|k| InstData::parse(b, off + 2 + k * InstData::SIZE))
                        .collect::<Result<_>>()?;
                    Instrument::DrumSet { min, max, notes }
                }
                INST_KEY_SPLIT => {
                    let mut keys = [0u8; KEYSPLIT_MAX];
                    keys.copy_from_slice(slice(b, off, KEYSPLIT_MAX, "SNDKeySplit")?);
                    // Unused slots are 0, but the first slot may legitimately be key
                    // 0, so the list ends at the first 0 after slot 0. (Keys are not
                    // always ascending in real banks.)
                    let n = (1..KEYSPLIT_MAX)
                        .find(|&i| keys[i] == 0)
                        .unwrap_or(KEYSPLIT_MAX);
                    if keys[n..].iter().any(|&k| k != 0) {
                        return Err(SndError::InvalidField {
                            what: "key split with a used slot after an unused one",
                            offset: off,
                            value: u64::from_le_bytes(keys),
                        });
                    }
                    let regions = (0..n)
                        .map(|k| InstData::parse(b, off + KEYSPLIT_MAX + k * InstData::SIZE))
                        .collect::<Result<_>>()?;
                    Instrument::KeySplit { keys, regions }
                }
                _ => {
                    return Err(SndError::InvalidField {
                        what: "instrument type",
                        offset: TABLE_OFFSET + i * 4,
                        value: kind.into(),
                    })
                }
            };
            offsets.push((!matches!(inst, Instrument::Invalid { .. })).then_some(off));
            instruments.push(inst);
        }
        // Records must tile the data area exactly; shared records must agree.
        let mut uniq: Vec<(usize, usize)> = offsets
            .iter()
            .enumerate()
            .filter_map(|(i, o)| o.map(|o| (o, i)))
            .collect();
        uniq.sort();
        uniq.dedup_by_key(|(o, _)| *o);
        let mut pos = TABLE_OFFSET + count * 4;
        let mut gaps = Vec::with_capacity(uniq.len());
        for &(off, prg) in &uniq {
            if off < pos {
                return Err(SndError::Malformed(format!(
                    "instrument {prg} data at {off:#x} overlaps the record before it (ends {pos:#x})"
                )));
            }
            gaps.push(b[pos..off].to_vec());
            pos = off + instruments[prg].data_len();
        }
        let placement = offsets
            .iter()
            .enumerate()
            .map(|(i, o)| {
                o.map(|o| {
                    let k = uniq.binary_search_by_key(&o, |(u, _)| *u).unwrap();
                    if instruments[uniq[k].1] != instruments[i] {
                        return Err(SndError::Malformed(format!(
                            "programs {} and {i} share data at {o:#x} but decode differently",
                            uniq[k].1
                        )));
                    }
                    Ok(k as u32)
                })
                .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        if pos > b.len() {
            return Err(SndError::Truncated {
                what: "SBNK instruments",
                offset: pos,
                need: pos - b.len(),
            });
        }
        Ok(Self {
            version: file.header.version,
            wave_arc_links,
            instruments,
            placement,
            gaps: if gaps.iter().all(|g| g.is_empty()) {
                Vec::new()
            } else {
                gaps
            },
            tail: b[pos..].to_vec(),
            trailing: file.trailing.to_vec(),
        })
    }

    /// One record per valid program, in program order.
    pub fn canonical_placement(&self) -> Vec<Option<u32>> {
        let mut k = 0;
        self.instruments
            .iter()
            .map(|i| {
                (!matches!(i, Instrument::Invalid { .. })).then(|| {
                    k += 1;
                    k - 1
                })
            })
            .collect()
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.placement.len() != self.instruments.len() {
            return Err(SndError::Malformed(
                "SBNK placement length differs from instruments".into(),
            ));
        }
        // Record k's owner is the first program placed there.
        let slots = self
            .placement
            .iter()
            .flatten()
            .map(|&k| k as usize + 1)
            .max()
            .unwrap_or(0);
        let mut owner: Vec<Option<usize>> = vec![None; slots];
        for (prg, p) in self.placement.iter().enumerate() {
            match (p, &self.instruments[prg]) {
                (None, Instrument::Invalid { .. }) => {}
                (Some(k), inst) if !matches!(inst, Instrument::Invalid { .. }) => {
                    match owner[*k as usize] {
                        None => owner[*k as usize] = Some(prg),
                        Some(o) if self.instruments[o] == *inst => {}
                        Some(o) => {
                            return Err(SndError::Malformed(format!(
                                "programs {o} and {prg} share a record but differ"
                            )))
                        }
                    }
                }
                _ => {
                    return Err(SndError::Malformed(format!(
                        "program {prg}: placement does not match its type"
                    )))
                }
            }
        }
        if !self.gaps.is_empty() && self.gaps.len() != slots {
            return Err(SndError::Malformed(
                "SBNK gaps length differs from the record count".into(),
            ));
        }
        let gap = |k: usize| self.gaps.get(k).map_or(&[][..], |g| g.as_slice());
        let mut at = Vec::with_capacity(slots);
        let mut pos = TABLE_OFFSET + self.instruments.len() * 4;
        for (k, o) in owner.iter().enumerate() {
            let o = o.ok_or(SndError::Malformed(
                "SBNK placement leaves an empty record".into(),
            ))?;
            pos += gap(k).len();
            at.push(pos);
            pos += self.instruments[o].data_len();
        }
        if pos > 0xff_ffff {
            return Err(SndError::Malformed("SBNK larger than 16 MiB".into()));
        }
        let mut out = Vec::with_capacity(pos);
        out.extend_from_slice(&self.wave_arc_links);
        put_u32(&mut out, self.instruments.len() as u32);
        for (inst, p) in self.instruments.iter().zip(&self.placement) {
            put_u32(
                &mut out,
                match (inst, p) {
                    (Instrument::Invalid { raw }, _) => *raw,
                    (_, Some(k)) => (at[*k as usize] as u32) << 8 | inst.kind() as u32,
                    _ => unreachable!(),
                },
            );
        }
        for (k, o) in owner.iter().flatten().enumerate() {
            out.extend_from_slice(gap(k));
            self.instruments[*o].write_data(&mut out);
        }
        out.extend_from_slice(&self.tail);
        let mut file = nds_nitro::write_file(
            Signature(*b"SBNK"),
            self.version,
            &[(Signature(*b"DATA"), &out)],
        );
        file.extend_from_slice(&self.trailing);
        Ok(file)
    }

    /// [`tail`](Self::tail) for the canonical 4-byte alignment of the current model.
    pub fn canonical_tail_len(&self) -> usize {
        let end = TABLE_OFFSET
            + self.instruments.len() * 4
            + self.instruments.iter().map(|i| i.data_len()).sum::<usize>();
        align_up(end, 4) - end
    }

    /// Neutral JSON: one record per program number.
    pub fn to_json(&self, wave_arcs: Option<[Option<String>; 4]>) -> serde_json::Value {
        let insts: Vec<_> = self
            .instruments
            .iter()
            .enumerate()
            .filter(|(_, i)| !matches!(i, Instrument::Invalid { .. }))
            .map(|(prg, inst)| match inst {
                Instrument::Invalid { .. } => unreachable!(),
                Instrument::Single { kind, param } => {
                    let mut v = param.to_json(*kind);
                    v["program"] = prg.into();
                    v
                }
                Instrument::DrumSet { min, max, notes } => json!({
                    "program": prg, "type": "DRUM_SET", "min": min, "max": max,
                    "keys": notes.iter().enumerate().map(|(k, n)| {
                        let mut v = n.param.to_json(n.kind);
                        v["key"] = (*min as usize + k).into();
                        v
                    }).collect::<Vec<_>>(),
                }),
                Instrument::KeySplit { keys, regions } => {
                    let mut lo = 0u32;
                    json!({
                        "program": prg, "type": "KEY_SPLIT",
                        "regions": regions.iter().enumerate().map(|(i, n)| {
                            let mut v = n.param.to_json(n.kind);
                            v["key_min"] = lo.into();
                            v["key_max"] = keys[i].into();
                            lo = keys[i] as u32 + 1;
                            v
                        }).collect::<Vec<_>>(),
                    })
                }
            })
            .collect();
        let mut v = json!({
            "format": "SBNK",
            "version": self.version,
            "program_count": self.instruments.len(),
            "instruments": insts,
        });
        if let Some(w) = wave_arcs {
            v["wave_arcs"] = json!(w);
        }
        v
    }
}
