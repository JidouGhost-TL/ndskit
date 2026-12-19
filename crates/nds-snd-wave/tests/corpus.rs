//! Golden-corpus tests over real wave data (see `CONVENTIONS.md`, "Corpus tests").
//!
//! Keys:
//! - `snd-swav`, `snd-swar`: single waves and wave archives — parameters, byte-identical
//!   rewrite, hashes of the decoded PCM and the WAV export, and whether re-encoding the
//!   decoded samples reproduces the bytes (PCM must; ADPCM may only decode the same).
//! - `snd-strm`: streams — header fields, per-channel decoded PCM, the WAV export, the
//!   rate-versus-timer quirk, and the re-encode check.
//! - `snd-sbnk-preview`: an instrument bank with the wave archives its bank record links
//!   (multi-file: `args.wave_arcs` names the archive in each of the four slots, `null`
//!   when unused, and `args.curation_files` lists them). Every PCM program is previewed
//!   at its original key and the rendered PCM hashed.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::{BTreeMap, BTreeSet};

use formatkit_corpus_test::{corpus_root, hash_bytes, with_file_hash, Args, Digest, HashStream};
use nds_snd::sbnk::INST_PCM;
use nds_snd::Sbnk;
use nds_snd_wave::preview::{self, Note, PreviewError};
use nds_snd_wave::{Strm, Swar, Swav, WaveData, WaveFormat};
use serde_json::json;

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn pcm_bytes(pcm: &[i16]) -> Vec<u8> {
    pcm.iter().flat_map(|s| s.to_le_bytes()).collect()
}

/// Decode, export and re-encode one wave; returns its digest object.
fn wave_digest(
    w: &WaveData,
    coverage: &mut BTreeSet<String>,
) -> formatkit_core::Result<serde_json::Value> {
    let p = &w.param;
    coverage.insert(format!("format:{}", p.format.label()));
    coverage.insert(format!("loop:{}", p.loop_flag));
    // The stored rate is the timer rate rounded by the converter; flag only real disagreement.
    if u32::from(p.rate).abs_diff(p.timer_rate()) > u32::from(p.rate) / 100 {
        coverage.insert("rate:differs-from-timer".into());
    }
    let pcm = w.decode().map_err(|e| malformed("decode", e))?;
    let wav = w.to_wav().map_err(|e| malformed("wav", e))?;
    let again = WaveData::encode(*p, &pcm, w.adpcm_header());
    let reencode = if again == *w {
        "exact"
    } else if again.decode().map_err(|e| malformed("re-decode", e))? == pcm {
        "decode-equivalent"
    } else {
        "differs"
    };
    coverage.insert(format!(
        "reencode:{}-{reencode}",
        if p.format == WaveFormat::Adpcm {
            "adpcm"
        } else {
            "pcm"
        }
    ));
    Ok(json!({
        "format": p.format.label(),
        "loop": p.loop_flag,
        "rate": p.rate,
        "timer": p.timer,
        "loop_start": p.loop_start,
        "loop_len": p.loop_len,
        "samples": pcm.len(),
        "pcm_hash": hash_bytes(&pcm_bytes(&pcm)),
        "wav_hash": hash_bytes(&wav),
        "reencode": reencode,
    }))
}

struct SwavSubject;

impl Digest for SwavSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let s = Swav::parse(bytes).map_err(|e| malformed("parse", e))?;
        let roundtrip_ok = s.to_bytes() == bytes;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("version:{:#06x}", s.version));
        if !s.block_padding.is_empty() {
            coverage.insert("framing:block-padding".into());
        }
        if !s.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let wave = wave_digest(&s.wave, &mut coverage)?;
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "version": s.version,
                "wave": wave,
            }),
            bytes,
        )
    }
}

struct SwarSubject;

impl Digest for SwarSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let s = Swar::parse(bytes).map_err(|e| malformed("parse", e))?;
        let roundtrip_ok = s.to_bytes() == bytes;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("version:{:#06x}", s.version));
        if s.waves.is_empty() {
            coverage.insert("waves:none".into());
        }
        if !s.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        if s.top_link != 0 || s.reserved.iter().any(|&r| r != 0) {
            coverage.insert("header:reserved-nonzero".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let mut formats: BTreeMap<&'static str, usize> = BTreeMap::new();
        let mut reencode: BTreeMap<String, usize> = BTreeMap::new();
        let mut pcm = HashStream::new();
        let mut wav = HashStream::new();
        let mut samples = 0u64;
        for w in &s.waves {
            let d = wave_digest(w, &mut coverage)?;
            *formats.entry(w.param.format.label()).or_default() += 1;
            *reencode
                .entry(d["reencode"].as_str().unwrap_or_default().to_owned())
                .or_default() += 1;
            samples += d["samples"].as_u64().unwrap_or_default();
            pcm.update(d["pcm_hash"].as_str().unwrap_or_default().as_bytes());
            wav.update(d["wav_hash"].as_str().unwrap_or_default().as_bytes());
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "version": s.version,
                "waves": s.waves.len(),
                "formats": formats,
                "reencode": reencode,
                "samples": samples,
                "pcm_hash": pcm.finish(),
                "wav_hash": wav.finish(),
            }),
            bytes,
        )
    }
}

struct StrmSubject;

impl Digest for StrmSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let s = Strm::parse(bytes).map_err(|e| malformed("parse", e))?;
        let roundtrip_ok = s.to_bytes() == bytes;
        let h = &s.head;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("version:{:#06x}", s.version));
        coverage.insert(format!("format:{}", h.format.label()));
        coverage.insert(format!("channels:{}", h.channels));
        coverage.insert(format!("loop:{}", h.loop_flag));
        if !h.rate_matches_timer() {
            coverage.insert("rate:differs-from-timer".into());
        }
        if h.block_count == 1 {
            coverage.insert("blocks:single".into());
        }
        if s.last_stride != h.last_block_len {
            coverage.insert("last-block:stride-differs".into());
        }
        if !s.data_padding.is_empty() {
            coverage.insert("framing:data-padding".into());
        }
        if s.framing == nds_snd_wave::StrmFraming::PayloadSizedData {
            coverage.insert("framing:payload-sized-data".into());
        }
        if !s.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let pcm = s.decode().map_err(|e| malformed("decode", e))?;
        let wav = s.to_wav().map_err(|e| malformed("wav", e))?;
        let again = s.with_pcm(&pcm).map_err(|e| malformed("re-encode", e))?;
        let reencode = if again.to_bytes() == bytes {
            "exact"
        } else if again.decode().map_err(|e| malformed("re-decode", e))? == pcm {
            "decode-equivalent"
        } else {
            "differs"
        };
        coverage.insert(format!(
            "reencode:{}-{reencode}",
            if h.format == WaveFormat::Adpcm {
                "adpcm"
            } else {
                "pcm"
            }
        ));
        let channel_hashes: Vec<String> = pcm.iter().map(|c| hash_bytes(&pcm_bytes(c))).collect();
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "version": s.version,
                "format": h.format.label(),
                "channels": h.channels,
                "loop": h.loop_flag,
                "rate": h.rate,
                "timer": h.timer,
                "timer_rate": h.timer_rate(),
                "loop_start": h.loop_start,
                "sample_count": h.sample_count,
                "block_count": h.block_count,
                "block_len": h.block_len,
                "block_samples": h.block_samples,
                "last_block_len": h.last_block_len,
                "last_block_samples": h.last_block_samples,
                "last_stride": s.last_stride,
                "pcm_hashes": channel_hashes,
                "wav_hash": hash_bytes(&wav),
                "reencode": reencode,
            }),
            bytes,
        )
    }
}

const PREVIEW_KEY: &str = "snd-sbnk-preview";

struct PreviewSubject;

impl Digest for PreviewSubject {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let bank = Sbnk::parse(bytes).map_err(|e| malformed("bank", e))?;
        let slots = args
            .get("wave_arcs")
            .and_then(|v| v.as_array())
            .filter(|a| a.len() == 4)
            .ok_or_else(|| malformed("args", "wave_arcs must name four archive slots"))?;
        let dir = corpus_root("instrument preview wave archives")
            .ok_or_else(|| malformed("corpus", "no corpus configured"))?
            .join(PREVIEW_KEY);
        let mut archives: Vec<Option<Swar>> = Vec::with_capacity(4);
        let mut coverage = BTreeSet::new();
        for slot in slots {
            archives.push(match slot.as_str() {
                Some(name) => {
                    let data = std::fs::read(dir.join(name)).map_err(|e| malformed(name, e))?;
                    Some(Swar::parse(&data).map_err(|e| malformed("wave archive", e))?)
                }
                None => None,
            });
        }
        coverage.insert(format!(
            "slots:{}",
            archives.iter().filter(|a| a.is_some()).count()
        ));
        let refs: Vec<Option<&Swar>> = archives.iter().map(Option::as_ref).collect();
        let note = Note {
            hold_ms: 20.0,
            max_ms: 100.0,
            ..Note::default()
        };
        let mut rendered = Vec::new();
        let mut skipped: BTreeMap<&'static str, usize> = BTreeMap::new();
        for (prg, inst) in bank.instruments.iter().enumerate() {
            let Some(&(lo, hi, _, param)) = inst.regions().iter().find(|r| r.2 == INST_PCM) else {
                continue;
            };
            let key = if (lo..=hi).contains(&param.original_key) {
                param.original_key
            } else {
                lo
            };
            match preview::render(&bank, prg, &refs, &Note { key, ..note }) {
                Ok(p) => {
                    let wav = p.to_wav().map_err(|e| malformed("preview wav", e))?;
                    rendered.push(json!({
                        "program": prg,
                        "key": key,
                        "rate": p.rate,
                        "samples": p.samples.len(),
                        "pcm_hash": hash_bytes(&pcm_bytes(&p.samples)),
                        "wav_hash": hash_bytes(&wav),
                    }));
                }
                Err(PreviewError::Data(e)) => return Err(malformed("preview", e)),
                Err(e) => {
                    let reason = match e {
                        PreviewError::NoWaveArchive { .. } => "slot-unset",
                        PreviewError::NoWave { .. } => "wave-past-archive-end",
                        PreviewError::Unsupported { .. } => "unsupported-kind",
                        _ => "no-instrument",
                    };
                    coverage.insert(format!("skip:{reason}"));
                    *skipped.entry(reason).or_default() += 1;
                }
            }
        }
        if rendered.is_empty() {
            coverage.insert("preview:none".into());
        } else {
            coverage.insert("preview:rendered".into());
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "programs": bank.instruments.len(),
                "rendered": rendered,
                "skipped": skipped,
            }),
            bytes,
        )
    }
}

#[test]
fn snd_swav_matches_spec() {
    formatkit_corpus_test::run_dir("snd-swav", &SwavSubject);
}

#[test]
fn snd_swar_matches_spec() {
    formatkit_corpus_test::run_dir("snd-swar", &SwarSubject);
}

#[test]
fn snd_strm_matches_spec() {
    formatkit_corpus_test::run_dir("snd-strm", &StrmSubject);
}

#[test]
fn snd_sbnk_preview_matches_spec() {
    formatkit_corpus_test::run_dir(PREVIEW_KEY, &PreviewSubject);
}

/// `snd-voice-stream`: engine voice streams (`STRM` signature, no NITRO header). The
/// spec is written by the retail decoder run in an emulator (ds-research
/// `voice_codec_golden.py`); this digest recomputes the same fields from
/// [`nds_snd_wave::VoiceStream`], so a passing key means sample-exact output.
struct VoiceSubject;

impl Digest for VoiceSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        use nds_snd_wave::VoiceStream;
        let s = VoiceStream::parse(bytes).map_err(|e| malformed("parse", e))?;
        let pcm = s.decode().map_err(|e| malformed("decode", e))?;
        let sat = pcm
            .iter()
            .filter(|&&v| v == i16::MAX || v == i16::MIN)
            .count();
        let mut coverage = vec!["pcm:s16le"];
        if sat > 0 {
            coverage.push("clamp:saturates");
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "fields": {"frames": s.frames.len(), "samples": pcm.len(), "saturated_samples": sat},
                "pcm16_hash": hash_bytes(&pcm_bytes(&pcm)),
                "roundtrip_ok": s.to_bytes() == bytes,
            }),
            bytes,
        )
    }
}

#[test]
fn snd_voice_stream_matches_retail_decoder() {
    formatkit_corpus_test::run_dir("snd-voice-stream", &VoiceSubject);
}
