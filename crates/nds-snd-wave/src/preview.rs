//! Instrument preview: play one note of an SBNK instrument through its SWAR wave and its
//! ADSR envelope, and export it as WAV.
//!
//! Sources (official only):
//! - NITRO-Composer `BankDataManual` §4.2.5 (original key: the key the wave sounds at),
//!   §4.2.6 (ADSR values 0–127; sustain uses the velocity scale), §4.2.6.1 (release
//!   `DISABLE`: the note plays to the end of the wave), §5–6 (drum sets and key splits),
//!   and appendix §8.1: table 8-1 (attack value → time to peak, ms), table 8-2
//!   (decay/release value → decay speed, dB/ms) and the rule under it (decay stops at the
//!   sustain gain; release stops once the gain, velocity included, is at or below
//!   −72.3 dB), table 8-3 (worst-case release time, used as a cross-check in the tests).
//! - NITRO-Composer `SequenceDataManual` §5.1: velocity is a square-law scale,
//!   `(velocity / 127)² × 100 %`.
//! - NITRO-Composer `SoundSystemManual` §8.3: sound processing runs once per *sound
//!   frame* of about 5.2 ms, and nothing changes faster than that; the envelope is
//!   therefore stepped once per frame.
//! - NitroSDK `bank.h` (`SNDInstParam`, `SND_BANK_DISABLE_RELEASE`) through `nds-snd`, and
//!   NITRO-System `sndarc.h` (`NNSSndArcBankInfo::waveArcNo`) for the wave archive slots.
//!
//! Not documented, so approximated (and stated here so nobody mistakes the render for a
//! hardware capture): the attack curve (the manual gives only the time to peak; this
//! ramps the amplitude linearly from silence), the pitch law (equal temperament,
//! `2^((key − originalKey) / 12)`), and resampling (linear interpolation). Pan is not
//! applied: the preview is mono. PSG, noise and direct-PCM instruments have no wave in
//! the bank's archives and are rejected.
#[allow(unused_imports)]
use crate::prelude::*;

use core::fmt;

use nds_snd::sbnk::{InstParam, Sbnk, DISABLE_RELEASE, INST_PCM};
use nds_snd::sdat::{Sdat, Section, INVALID_WAVEARC_NO};

use crate::{Swar, WaveData, WaveError};

/// Length of one sound frame in milliseconds (`SoundSystemManual` §8.3: "about 5.2 ms").
pub const SOUND_FRAME_MS: f64 = 5.2;
/// Gain at which a releasing note stops (`BankDataManual` §8.1.2).
pub const SILENCE_DB: f64 = -72.3;

/// `BankDataManual` table 8-1: attack value → time to reach the peak, in ms.
pub const ATTACK_TIME_MS: [f64; 128] = [
    8606.1, 4756.3, 3339.3, 2594.4, 2130.7, 1807.7, 1573.3, 1401.4, 1255.5, 1140.9, 1047.1, 963.8,
    896.0, 838.7, 786.6, 745.0, 703.3, 666.8, 630.4, 599.1, 578.3, 547.0, 526.2, 505.3, 484.5,
    468.9, 448.0, 437.6, 416.8, 406.4, 395.9, 385.5, 369.9, 359.5, 349.0, 338.6, 328.2, 323.0,
    312.6, 307.4, 297.0, 291.7, 286.5, 276.1, 270.9, 265.7, 260.5, 255.3, 250.1, 244.9, 239.6,
    234.4, 229.2, 224.0, 218.8, 213.6, 213.6, 208.4, 203.2, 203.2, 198.0, 198.0, 192.8, 192.8,
    182.3, 182.3, 177.1, 177.1, 171.9, 171.9, 166.7, 166.7, 161.5, 161.5, 156.3, 156.3, 151.1,
    151.1, 145.9, 145.9, 145.9, 145.9, 140.7, 140.7, 140.7, 130.2, 130.2, 130.2, 125.0, 125.0,
    125.0, 125.0, 119.8, 119.8, 119.8, 114.6, 114.6, 114.6, 114.6, 109.4, 109.4, 109.4, 109.4,
    109.4, 104.2, 104.2, 104.2, 104.2, 99.0, 93.8, 88.6, 83.4, 78.2, 72.9, 67.7, 62.5, 57.3, 52.1,
    46.9, 41.7, 36.5, 31.3, 26.1, 20.8, 15.6, 10.4, 10.4, 0.0,
];

/// `BankDataManual` table 8-2: decay/release value → decay speed, in dB/ms (negative).
pub const DECAY_DB_PER_MS: [f64; 128] = [
    -0.0002, -0.0005, -0.0008, -0.0011, -0.0014, -0.0017, -0.0020, -0.0023, -0.0026, -0.0029,
    -0.0032, -0.0035, -0.0038, -0.0041, -0.0044, -0.0047, -0.0050, -0.0053, -0.0056, -0.0059,
    -0.0062, -0.0065, -0.0068, -0.0071, -0.0074, -0.0077, -0.0080, -0.0083, -0.0086, -0.0089,
    -0.0092, -0.0095, -0.0098, -0.0101, -0.0104, -0.0107, -0.0110, -0.0113, -0.0116, -0.0119,
    -0.0122, -0.0125, -0.0128, -0.0131, -0.0134, -0.0137, -0.0140, -0.0143, -0.0146, -0.0149,
    -0.0152, -0.0154, -0.0156, -0.0158, -0.0160, -0.0163, -0.0165, -0.0167, -0.0170, -0.0172,
    -0.0175, -0.0178, -0.0180, -0.0183, -0.0186, -0.0189, -0.0192, -0.0196, -0.0199, -0.0202,
    -0.0206, -0.0210, -0.0214, -0.0218, -0.0222, -0.0226, -0.0231, -0.0235, -0.0240, -0.0245,
    -0.0251, -0.0256, -0.0262, -0.0268, -0.0275, -0.0281, -0.0288, -0.0296, -0.0304, -0.0312,
    -0.0321, -0.0330, -0.0339, -0.0350, -0.0361, -0.0372, -0.0385, -0.0398, -0.0412, -0.0427,
    -0.0444, -0.0462, -0.0481, -0.0502, -0.0524, -0.0549, -0.0577, -0.0607, -0.0641, -0.0679,
    -0.0721, -0.0769, -0.0824, -0.0888, -0.0962, -0.1049, -0.1154, -0.1282, -0.1442, -0.1648,
    -0.1923, -0.2308, -0.2885, -0.3846, -0.5769, -1.1538, -2.2897, -9.8460,
];

/// `BankDataManual` table 8-3: release value → longest release time (all volume
/// parameters at maximum), in ms.
pub const MAX_RELEASE_TIME_MS: [f64; 128] = [
    481228.8, 160409.6, 96241.6, 68744.0, 53466.4, 43747.6, 37013.6, 32078.8, 28303.6, 25324.0,
    22911.2, 20919.6, 19245.2, 17820.4, 16593.2, 15522.0, 14580.8, 13748.8, 13005.2, 12334.4,
    11736.4, 11190.4, 10691.2, 10238.8, 9817.6, 9432.8, 9079.2, 8746.4, 8439.6, 8153.6, 7888.4,
    7633.6, 7399.6, 7181.2, 6973.2, 6775.6, 6588.4, 6411.6, 6245.2, 6089.2, 5938.4, 5792.8, 5657.6,
    5527.6, 5402.8, 5283.2, 5174.0, 5064.8, 4960.8, 4856.8, 4758.0, 4695.6, 4633.2, 4570.8, 4508.4,
    4446.0, 4383.6, 4321.2, 4258.8, 4196.4, 4134.0, 4071.6, 4009.2, 3946.8, 3884.4, 3822.0, 3759.6,
    3692.0, 3629.6, 3567.2, 3504.8, 3442.4, 3380.0, 3317.6, 3255.2, 3192.8, 3130.4, 3068.0, 3005.6,
    2943.2, 2880.8, 2818.4, 2756.0, 2693.6, 2631.2, 2568.8, 2506.4, 2438.8, 2376.4, 2314.0, 2251.6,
    2189.2, 2126.8, 2064.4, 2002.0, 1939.6, 1877.2, 1814.8, 1752.4, 1690.0, 1627.6, 1565.2, 1502.8,
    1440.4, 1378.0, 1315.6, 1253.2, 1185.6, 1123.2, 1060.8, 998.4, 936.0, 873.6, 811.2, 748.8,
    686.4, 624.0, 561.6, 499.2, 436.8, 374.4, 312.0, 249.6, 187.2, 124.8, 62.4, 31.2, 5.2,
];

/// A value on the square-law velocity scale (`SequenceDataManual` §5.1), as dB.
/// 0 is silence (`-inf`).
pub fn square_law_db(value: u8) -> f64 {
    40.0 * (f64::from(value.min(127)) / 127.0).log10()
}

/// The ADSR envelope of one instrument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Envelope {
    pub attack: u8,
    pub decay: u8,
    pub sustain: u8,
    /// 0–127, or [`DISABLE_RELEASE`].
    pub release: u8,
}

impl Envelope {
    pub fn from_param(p: &InstParam) -> Self {
        Self {
            attack: p.attack,
            decay: p.decay,
            sustain: p.sustain,
            release: p.release,
        }
    }

    /// Envelope gain in dB for each sound frame: attack, decay to the sustain level,
    /// sustain until `hold_frames`, then release until the gain plus `velocity_db` reaches
    /// [`SILENCE_DB`] (the last frame is the first one at or below it). With release
    /// `DISABLE` the sustain level holds for all `max_frames`. Values above 127 are
    /// clamped.
    pub fn frames(&self, velocity_db: f64, hold_frames: usize, max_frames: usize) -> Vec<f64> {
        let attack_frames =
            (ATTACK_TIME_MS[usize::from(self.attack.min(127))] / SOUND_FRAME_MS).round() as usize;
        let decay_step = DECAY_DB_PER_MS[usize::from(self.decay.min(127))] * SOUND_FRAME_MS;
        let sustain_db = square_law_db(self.sustain).max(SILENCE_DB);
        let mut out = Vec::new();
        let mut level = 0.0f64;
        for f in 0..max_frames {
            if f >= hold_frames && self.release != DISABLE_RELEASE {
                break;
            }
            level = if f < attack_frames {
                // Undocumented curve: linear amplitude from silence to the peak.
                20.0 * ((f + 1) as f64 / (attack_frames + 1) as f64).log10()
            } else if f == attack_frames {
                0.0
            } else {
                (level + decay_step).max(sustain_db)
            };
            out.push(level);
        }
        if self.release != DISABLE_RELEASE {
            let step = DECAY_DB_PER_MS[usize::from(self.release.min(127))] * SOUND_FRAME_MS;
            while out.len() < max_frames {
                level += step;
                out.push(level);
                if level + velocity_db <= SILENCE_DB {
                    break;
                }
            }
        }
        out
    }
}

/// One note to render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    /// MIDI-style key, 60 = `cn4`.
    pub key: u8,
    /// 0–127 (square-law scale).
    pub velocity: u8,
    /// Time from note-on to note-off (release), in ms.
    pub hold_ms: f64,
    /// Hard cap on the render length, in ms (long releases run for minutes).
    pub max_ms: f64,
    /// Output sample rate; `None` uses the wave's own timer rate.
    pub rate: Option<u32>,
}

impl Default for Note {
    fn default() -> Self {
        Self {
            key: 60,
            velocity: 127,
            hold_ms: 500.0,
            max_ms: 10_000.0,
            rate: None,
        }
    }
}

/// Why a note could not be rendered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewError {
    /// No program with that number, or it plays nothing at that key.
    NoInstrument { program: usize, key: u8 },
    /// The region is not a wave-archive PCM instrument (PSG, noise, direct PCM, null).
    Unsupported { kind: u8 },
    /// The bank's wave archive slot is unused, missing or out of range.
    NoWaveArchive { slot: u16 },
    /// The wave index is past the end of its archive.
    NoWave { slot: u16, index: u16 },
    /// The bank, its archive or the wave failed to parse or decode.
    Data(String),
}

impl fmt::Display for PreviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoInstrument { program, key } => {
                write!(f, "program {program} has no instrument at key {key}")
            }
            Self::Unsupported { kind } => write!(
                f,
                "{} instruments have no wave to preview",
                nds_snd::sbnk::type_name(*kind)
            ),
            Self::NoWaveArchive { slot } => write!(f, "wave archive slot {slot} is not set"),
            Self::NoWave { slot, index } => {
                write!(f, "wave {index} is not in the archive of slot {slot}")
            }
            Self::Data(s) => f.write_str(s),
        }
    }
}

impl core::error::Error for PreviewError {}

impl From<WaveError> for PreviewError {
    fn from(e: WaveError) -> Self {
        Self::Data(e.to_string())
    }
}

/// A rendered note.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub rate: u32,
    pub samples: Vec<i16>,
    /// The key range and parameters of the region that played.
    pub low_key: u8,
    pub high_key: u8,
    pub param: InstParam,
}

impl Preview {
    /// Mono 16-bit WAV.
    pub fn to_wav(&self) -> Result<Vec<u8>, WaveError> {
        crate::wav::write(self.rate, 1, 16, &self.samples, None)
    }
}

/// The region of `program` that plays `key`: `(low, high, kind, param)`.
pub fn region(bank: &Sbnk, program: usize, key: u8) -> Option<(u8, u8, u8, InstParam)> {
    bank.instruments
        .get(program)?
        .regions()
        .into_iter()
        .find(|&(lo, hi, _, _)| (lo..=hi).contains(&key))
}

/// Render `note` on `program` of `bank`. `archives[slot]` is the wave archive in bank slot
/// `slot` (`NNSSndArcBankInfo::waveArcNo`, resolved by the caller), `None` when unused.
pub fn render(
    bank: &Sbnk,
    program: usize,
    archives: &[Option<&Swar>],
    note: &Note,
) -> Result<Preview, PreviewError> {
    let (lo, hi, kind, param) =
        region(bank, program, note.key).ok_or(PreviewError::NoInstrument {
            program,
            key: note.key,
        })?;
    if kind != INST_PCM {
        return Err(PreviewError::Unsupported { kind });
    }
    let slot = param.wave[1];
    let swar = archives
        .get(usize::from(slot))
        .copied()
        .flatten()
        .ok_or(PreviewError::NoWaveArchive { slot })?;
    let wave = swar
        .waves
        .get(usize::from(param.wave[0]))
        .ok_or(PreviewError::NoWave {
            slot,
            index: param.wave[0],
        })?;
    let samples = render_wave(wave, &param, note)?;
    let rate = note.rate.unwrap_or_else(|| wave.param.timer_rate());
    Ok(Preview {
        rate,
        samples,
        low_key: lo,
        high_key: hi,
        param,
    })
}

/// Render `note` on program `program` of bank record `bank_no` of `sdat`, loading the
/// bank's wave archives from the archive.
pub fn render_from_sdat(
    sdat: &Sdat,
    bank_no: usize,
    program: usize,
    note: &Note,
) -> Result<Preview, PreviewError> {
    let data = |e: String| PreviewError::Data(e);
    let info = sdat
        .info
        .banks
        .get(bank_no)
        .copied()
        .flatten()
        .ok_or_else(|| data(format!("no bank record {bank_no}")))?;
    let bank_bytes = sdat
        .file_of(Section::Bank, bank_no)
        .ok_or_else(|| data(format!("bank {bank_no} has no file")))?;
    let bank = Sbnk::parse(bank_bytes).map_err(|e| data(format!("bank {bank_no}: {e}")))?;
    let mut archives: Vec<Option<Swar>> = Vec::with_capacity(4);
    for no in info.wave_arc_no {
        let swar = if no == INVALID_WAVEARC_NO {
            None
        } else {
            sdat.file_of(Section::WaveArc, usize::from(no))
                .map(Swar::parse)
                .transpose()
                .map_err(|e| data(format!("wave archive {no}: {e}")))?
        };
        archives.push(swar);
    }
    let refs: Vec<Option<&Swar>> = archives.iter().map(Option::as_ref).collect();
    render(&bank, program, &refs, note)
}

/// Play one wave at `note`'s key and velocity through the envelope of `param`.
pub fn render_wave(wave: &WaveData, param: &InstParam, note: &Note) -> Result<Vec<i16>, WaveError> {
    let pcm = wave.decode()?;
    let wave_rate = f64::from(wave.param.timer_rate().max(1));
    let out_rate = f64::from(note.rate.unwrap_or(wave.param.timer_rate()).max(1));
    let ratio = 2f64.powf((f64::from(note.key) - f64::from(param.original_key)) / 12.0);
    let step = ratio * wave_rate / out_rate;
    let looped = wave.param.loop_flag && wave.param.loop_start_sample() < pcm.len();
    let loop_start = wave.param.loop_start_sample() as f64;
    let loop_len = pcm.len() as f64 - loop_start;

    let frame_len = out_rate * SOUND_FRAME_MS / 1000.0;
    let frames = |ms: f64| (ms.max(0.0) / SOUND_FRAME_MS).ceil() as usize;
    let velocity_db = square_law_db(note.velocity);
    let env = Envelope::from_param(param).frames(
        velocity_db,
        frames(note.hold_ms),
        frames(note.max_ms).max(1),
    );

    let mut out = Vec::new();
    let mut pos = 0f64;
    'frames: for (f, db) in env.iter().enumerate() {
        let gain = 10f64.powf((db + velocity_db) / 20.0);
        let end = ((f + 1) as f64 * frame_len).round() as usize;
        while out.len() < end {
            if pos >= pcm.len() as f64 {
                if !looped || loop_len <= 0.0 {
                    break 'frames;
                }
                pos -= loop_len * ((pos - loop_start) / loop_len).floor();
            }
            let i = pos as usize;
            let frac = pos - i as f64;
            let a = f64::from(pcm[i]);
            let next = if i + 1 < pcm.len() {
                pcm[i + 1]
            } else if looped {
                pcm[loop_start as usize]
            } else {
                pcm[i]
            };
            let s = a + (f64::from(next) - a) * frac;
            out.push((s * gain).round().clamp(-32768.0, 32767.0) as i16);
            pos += step;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;
    use crate::wave::{WaveFormat, WaveParam};

    fn env(a: u8, d: u8, s: u8, r: u8) -> Envelope {
        Envelope {
            attack: a,
            decay: d,
            sustain: s,
            release: r,
        }
    }

    #[test]
    fn square_law() {
        assert_eq!(square_law_db(127), 0.0);
        assert!((square_law_db(64) - 40.0 * (64f64 / 127.0).log10()).abs() < 1e-12);
        assert_eq!(square_law_db(0), f64::NEG_INFINITY);
    }

    #[test]
    fn instant_attack_full_sustain_then_release() {
        let e = env(127, 127, 127, 100).frames(0.0, 10, 100_000);
        assert!(e[..10].iter().all(|&v| v == 0.0));
        let release = e.len() - 10;
        // Table 8-3 gives the worst-case release time; the frame-stepped release must
        // finish within one frame of it.
        let ms = release as f64 * SOUND_FRAME_MS;
        assert!(
            (ms - MAX_RELEASE_TIME_MS[100]).abs() < 1.01 * SOUND_FRAME_MS,
            "{ms}"
        );
        assert!(*e.last().unwrap() <= SILENCE_DB);
    }

    #[test]
    fn release_times_track_table_8_3() {
        for r in [20u8, 40, 64, 90, 110, 120] {
            let e = env(127, 127, 127, r).frames(0.0, 1, 1_000_000);
            let ms = (e.len() - 1) as f64 * SOUND_FRAME_MS;
            let want = MAX_RELEASE_TIME_MS[usize::from(r)];
            assert!(
                (ms - want).abs() / want < 0.02,
                "release {r}: {ms} vs {want}"
            );
        }
    }

    #[test]
    fn attack_reaches_peak_on_time_and_decay_stops_at_sustain() {
        let e = env(100, 120, 64, DISABLE_RELEASE).frames(0.0, 0, 400);
        let peak = (ATTACK_TIME_MS[100] / SOUND_FRAME_MS).round() as usize;
        assert!(e[..peak].iter().all(|&v| v < 0.0));
        assert_eq!(e[peak], 0.0);
        assert!(e.windows(2).skip(peak).all(|w| w[1] <= w[0]));
        assert!((e[399] - square_law_db(64)).abs() < 1e-9);
        // DISABLE never releases: it runs to the cap.
        assert_eq!(e.len(), 400);
    }

    #[test]
    fn renders_pitch_and_loop() {
        // A looping PCM16 ramp at timer 1024; one octave up doubles the read speed.
        let pcm: Vec<i16> = (0..64).map(|i| i * 256).collect();
        let param = WaveParam {
            format: WaveFormat::Pcm16,
            loop_flag: true,
            rate: 16364,
            timer: 1024,
            loop_start: 16,
            loop_len: 16,
        };
        let wave = WaveData::encode(param, &pcm, None);
        let inst = InstParam {
            wave: [0, 0],
            original_key: 60,
            attack: 127,
            decay: 127,
            sustain: 127,
            release: 127,
            pan: 64,
        };
        let base = Note {
            key: 60,
            hold_ms: 50.0,
            max_ms: 1000.0,
            ..Note::default()
        };
        let a = render_wave(&wave, &inst, &base).unwrap();
        assert_eq!(&a[..4], &[0, 256, 512, 768]);
        // Looping wave: it keeps playing past the 64 samples until the release ends.
        assert!(a.len() > 64 * 4);
        let up = render_wave(&wave, &inst, &Note { key: 72, ..base }).unwrap();
        assert_eq!(&up[..3], &[0, 512, 1024]);
        let quiet = render_wave(
            &wave,
            &inst,
            &Note {
                velocity: 64,
                ..base
            },
        )
        .unwrap();
        let g = 10f64.powf(square_law_db(64) / 20.0);
        assert_eq!(quiet[3], (768.0 * g).round() as i16);
    }
}
