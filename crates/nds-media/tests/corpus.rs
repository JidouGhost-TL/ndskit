//! Golden-corpus tests over real media containers (see `CONVENTIONS.md`, "Corpus tests").
//!
//! One key per container kind: `media-mods`, `media-vx`, `media-labels`, `media-adx`,
//! `media-ahx`, `media-bink`, `media-ogg`, `media-riff`, `media-fmv`. Each digest records typed header
//! fields, a hash of the container metadata, whether the file writes back
//! byte-identically and, where the crate decodes the audio, a hash of the WAV export. Mobiclip
//! and VX movies (in their keys and the reference views) also record the hash of the `.y4m`
//! stream and of each audio track's WAV that `ndskit assets` writes.
//! Codecs the crate lists without decoding are a coverage atom, not a failure.
//!
//! Two reference views check movies against documented encoding settings carried in
//! each sample's `args.documented` (published settings for the middleware's demo data):
//! `media-mods-reference` (frame size, rate, audio codec/tracks/rate, samples per audio
//! packet, keyframe interval) and `media-vx-reference` (frame count, rate, audio
//! rate/tracks, audio length against movie length). A disagreement is an error.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_media::{ogg, Kind, Media, Mods, Riff, Vx};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

/// Which container a key covers. ADX and AHX share a parser but are separate keys.
#[derive(Clone, Copy, PartialEq)]
enum View {
    Kind(Kind),
    Adx,
    Ahx,
}

struct MediaSubject(View);

fn ascii(tag: &[u8]) -> String {
    tag.iter()
        .filter(|b| b.is_ascii_graphic())
        .map(|&b| b as char)
        .collect()
}

/// Typed per-kind fields, adding coverage atoms.
fn fields(m: &Media, c: &mut BTreeSet<String>) -> Value {
    match m {
        Media::Mods(x) => {
            c.insert(format!("tag:{}", ascii(&x.tag)));
            c.insert(format!("codec:{}", x.audio_codec_name()));
            c.insert(format!("tracks:{}", x.audio_tracks));
            if !x.trailing.is_empty() {
                c.insert("framing:trailing".into());
            }
            json!({
                "tag": ascii(&x.tag),
                "frames": x.frame_count,
                "size": [x.width, x.height],
                "fps": x.fps(),
                "audio_codec": x.audio_codec,
                "audio_tracks": x.audio_tracks,
                "audio_rate": x.audio_rate,
                "audio_packets": x.audio_packets(),
                "samples_per_packet": x.inferred_samples_per_packet(),
                "keyframes": x.keyframes.len(),
                "codebook_len": x.codebook.len(),
                "trailing_len": x.trailing.len(),
            })
        }
        Media::Vx(x) => {
            c.insert(format!("tracks:{}", x.audio_tracks));
            if !x.trailing.is_empty() {
                c.insert("framing:trailing".into());
            }
            json!({
                "frames": x.frame_count,
                "size": [x.width, x.height],
                "fps": x.fps(),
                "audio_rate": x.audio_rate,
                "audio_tracks": x.audio_tracks,
                "audio_packets": x.audio_packets(),
                "keyframes": x.keyframes.len(),
                "trailing_len": x.trailing.len(),
            })
        }
        Media::Labels(x) => {
            let info = x.info();
            c.insert(format!(
                "line-ends:{}",
                info["line_ends"].as_str().unwrap_or("unknown")
            ));
            c.insert(format!(
                "sections:{}",
                if x.sections().len() > 1 {
                    "several"
                } else {
                    "one"
                }
            ));
            json!({
                "lines": x.lines.len(),
                "defines": x.defines().count(),
                "sections": x.sections().len(),
            })
        }
        Media::Adx(x) => {
            c.insert(format!("encoding:{}", x.encoding));
            c.insert(format!("version:{}", x.version));
            c.insert(format!("channels:{}", x.channels));
            c.insert(format!("loop:{}", x.loop_info().is_some()));
            if !x.trailing.is_empty() {
                c.insert("framing:trailing".into());
            }
            json!({
                "encoding": x.encoding,
                "block_size": x.block_size,
                "bits": x.bits,
                "channels": x.channels,
                "rate": x.sample_rate,
                "samples": x.samples,
                "highpass": x.highpass,
                "version": x.version,
                "flags": x.flags,
                "loop": x.loop_info().map(|l| json!([l.start_sample, l.end_sample])),
                "trailing_len": x.trailing.len(),
            })
        }
        Media::Bink(x) => {
            c.insert(format!("revision:{}", x.revision as char));
            c.insert(format!("tracks:{}", x.tracks.len()));
            if x.padding > 0 {
                c.insert("padding:zero-to-512".into());
            }
            for t in &x.tracks {
                c.insert(format!("track-flags:{:#06x}", t.flags));
            }
            json!({
                "revision": (x.revision as char).to_string(),
                "frames": x.frame_count,
                "size": [x.width, x.height],
                "fps": [x.fps_num, x.fps_den],
                "video_flags": x.video_flags,
                "tracks": x.tracks.iter().map(|t| json!({"rate": t.sample_rate, "flags": t.flags})).collect::<Vec<_>>(),
                "keyframes": x.keyframes(),
            })
        }
        Media::Ogg(x) => {
            let streams = x.streams();
            c.insert(format!("streams:{}", streams.len()));
            let list: Vec<Value> = streams
                .iter()
                .map(|s| {
                    let codec = match s.codec {
                        ogg::Codec::Vorbis { .. } => "vorbis",
                        ogg::Codec::Speex { .. } => "speex",
                        _ => "other",
                    };
                    c.insert(format!("codec:{codec}"));
                    c.insert(format!("channels:{}", s.channels()));
                    c.insert(format!("eos:{}", s.eos));
                    if s.comment("LOOPSTART").is_some() {
                        c.insert("loop:comment".into());
                    }
                    json!({
                        "codec": codec,
                        "rate": s.rate(),
                        "channels": s.channels(),
                        "pages": s.pages,
                        "packets": s.packets,
                        "last_granule": s.last_granule,
                        "eos": s.eos,
                    })
                })
                .collect();
            if !x.trailing.is_empty() {
                c.insert("framing:trailing".into());
            }
            json!({ "pages": x.pages.len(), "streams": list, "trailing_len": x.trailing.len() })
        }
        Media::Riff(x) => {
            c.insert(format!("form:{}", ascii(&x.form)));
            if x.truncated() {
                c.insert("riff:truncated".into());
            }
            if !x.loops().is_empty() {
                c.insert("loop:smpl".into());
            }
            let fmt = x.fmt().map(|f| {
                c.insert(format!("codec:{}", Riff::codec_name(f.tag)));
                c.insert(format!("bits:{}", f.bits));
                c.insert(format!("channels:{}", f.channels));
                json!({
                    "tag": f.tag,
                    "channels": f.channels,
                    "rate": f.rate,
                    "bits": f.bits,
                    "block_align": f.block_align,
                    "samples_per_block": f.samples_per_block,
                })
            });
            json!({
                "form": ascii(&x.form),
                "chunks": x.chunks.iter().map(|ch| ascii(&ch.id)).collect::<Vec<_>>(),
                "fmt": fmt,
                "sample_frames": x.sample_frames(),
                "loops": x.loops(),
                "truncated": x.truncated(),
                "tail_len": x.tail.len(),
                "trailing_len": x.trailing.len(),
            })
        }
        Media::Fmv(x) => {
            c.insert(format!("version:{:#x}", x.version));
            c.insert(format!("tracks:{}", x.tracks.len()));
            c.insert(format!("size:{}x{}", x.width, x.height));
            let [key, frames, empty, audio, other] = x.chunk_counts();
            if empty > 0 {
                c.insert("chunk:FMVn".into());
            }
            if other > 0 {
                c.insert("chunk:other".into());
            }
            json!({
                "version": x.version,
                "size": [x.width, x.height],
                "frames": x.frame_count,
                "flags": x.flags,
                "tracks": x.tracks.iter().map(|t| json!([t.rate, t.bytes])).collect::<Vec<_>>(),
                "chunks": x.chunks.len(),
                "counts": [key, frames, empty, audio, other],
                "payload_hash": hash_bytes(&x.chunks.iter().flat_map(|ch| ch.payload.iter().copied()).collect::<Vec<u8>>()),
            })
        }
    }
}

fn media_digest(view: View, bytes: &[u8]) -> formatkit_core::Result<(Media, Value)> {
    let m = Media::parse(bytes)
        .map_err(|e| malformed("parse", e))?
        .ok_or_else(|| malformed("probe", "no container signature"))?;
    let ok = match (view, &m) {
        (View::Kind(k), m) => m.kind() == k,
        (View::Adx, Media::Adx(a)) => !a.is_ahx(),
        (View::Ahx, Media::Adx(a)) => a.is_ahx(),
        _ => false,
    };
    if !ok {
        return Err(malformed(
            "probe",
            format!("{} is outside this key", m.kind().name()),
        ));
    }
    let roundtrip_ok = m.to_bytes() == bytes;
    let mut coverage = BTreeSet::new();
    if !roundtrip_ok {
        coverage.insert("roundtrip:differs".to_owned());
    }
    let f = fields(&m, &mut coverage);
    let movie = if nds_media::movie::is_movie(bytes) {
        Some(movie_digest(bytes, &mut coverage)?)
    } else {
        None
    };
    let wav = match m.to_wav() {
        None if movie.is_some() => Value::Null,
        None => {
            coverage.insert("decode:none".into());
            Value::Null
        }
        Some(Ok(w)) => {
            coverage.insert("decode:wav".into());
            Value::String(hash_bytes(&w))
        }
        Some(Err(e)) if e.to_string().contains("is not decoded") => {
            coverage.insert("decode:unsupported-codec".into());
            Value::Null
        }
        Some(Err(e)) => return Err(malformed("decode", e)),
    };
    let digest = json!({
        "coverage": coverage,
        "roundtrip_ok": roundtrip_ok,
        "kind": m.kind().name(),
        "fields": f,
        "info_hash": hash_bytes(m.info().to_string().as_bytes()),
        "wav_hash": wav,
    });
    let digest = match movie {
        Some(mv) => {
            let mut d = digest;
            d["movie"] = mv;
            d
        }
        None => digest,
    };
    Ok((m, digest))
}

/// A Mobiclip / VX movie decoded through `nds_media::movie`: the SHA-256 of the `.y4m`
/// stream `ndskit assets` writes and of each track's WAV.
fn movie_digest(bytes: &[u8], c: &mut BTreeSet<String>) -> formatkit_core::Result<Value> {
    use nds_media::movie::{decode_movie, track_wav, y4m_header, Y4M_FRAME_TAG};
    use sha2::{Digest as _, Sha256};
    if let Some(why) = nds_media::movie::unsupported(bytes) {
        c.insert(format!(
            "decode:movie-unsupported:{}",
            ascii(bytes.get(4..6).unwrap_or(b""))
        ));
        return Ok(json!({ "not_decoded": why }));
    }
    let header = y4m_header(bytes).map_err(|e| malformed("movie", e))?;
    let mut y4m = Sha256::new();
    y4m.update(header.as_bytes());
    let d = decode_movie(bytes, &mut |f| {
        y4m.update(Y4M_FRAME_TAG);
        y4m.update(f);
        Ok(())
    })
    .map_err(|e| malformed("movie", e))?;
    let hex = |h: &[u8]| h.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut wavs = Vec::new();
    for (t, s) in d.tracks.iter().enumerate() {
        let w = track_wav(d.audio_rate, s).map_err(|e| malformed(&format!("track {t}"), e))?;
        wavs.push(json!({"samples": s.len(), "wav_hash": hash_bytes(&w)}));
    }
    c.insert("decode:y4m".into());
    if !d.tracks.is_empty() {
        c.insert("decode:wav-per-track".into());
    }
    let mut out = json!({
        "y4m_header": d.y4m_header,
        "frames": d.frames,
        "frame_bytes": d.frame_bytes,
        "y4m_hash": hex(&y4m.finalize()),
        "audio_codec": d.audio_codec,
        "audio_rate": d.audio_rate,
        "tracks": wavs,
    });
    if let Some(f) = d.stopped_at {
        // the decoder refused this frame (outside the retail clamp table); frames before it are hashed
        out["stopped_at"] = json!(f);
        c.insert("decode:stopped-at-clamp-table".into());
    }
    Ok(out)
}

impl Digest for MediaSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let (_, d) = media_digest(self.0, bytes)?;
        with_file_hash(d, bytes)
    }
}

/// `args.documented` as an object, or an error naming the reference view.
fn documented<'a>(
    args: &'a Args,
    what: &str,
) -> formatkit_core::Result<&'a serde_json::Map<String, Value>> {
    args.get("documented")
        .and_then(Value::as_object)
        .ok_or_else(|| malformed(what, "sample needs args.documented"))
}

/// Compare one documented value with the parsed one; numbers compare numerically.
fn check(what: &str, field: &str, want: &Value, got: Value) -> formatkit_core::Result<()> {
    let same = match (want.as_f64(), got.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() < 1e-9,
        _ => *want == got,
    };
    if same {
        Ok(())
    } else {
        Err(malformed(
            what,
            format!("{field}: documented {want}, parsed {got}"),
        ))
    }
}

struct ModsReference;

impl Digest for ModsReference {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<Value> {
        let doc = documented(args, "MODS reference")?;
        let m = Mods::parse(bytes).map_err(|e| malformed("parse", e))?;
        let max_key_gap = m.keyframes.windows(2).map(|w| w[1].0 - w[0].0).max();
        for (field, want) in doc {
            let got = match field.as_str() {
                "width" => json!(m.width),
                "height" => json!(m.height),
                "fps" => json!(m.fps()),
                "audio_codec" => json!(m.audio_codec),
                "audio_tracks" => json!(m.audio_tracks),
                "audio_rate" => json!(m.audio_rate),
                "samples_per_packet" => json!(m.inferred_samples_per_packet()),
                // Documented as a maximum interval in frames: the parsed gap must not exceed it.
                "keyframe_max_interval" => {
                    let limit = want
                        .as_u64()
                        .ok_or_else(|| malformed(field, "not a number"))?;
                    if max_key_gap.is_some_and(|g| u64::from(g) > limit) {
                        return Err(malformed(field, format!("keyframe gap {max_key_gap:?}")));
                    }
                    continue;
                }
                other => {
                    return Err(malformed(
                        "MODS reference",
                        format!("unknown field {other}"),
                    ))
                }
            };
            check("MODS reference", field, want, got)?;
        }
        let mut coverage: BTreeSet<String> =
            doc.keys().map(|k| format!("documented:{k}")).collect();
        coverage.insert(format!("codec:{}", m.audio_codec_name()));
        coverage.insert(format!("tracks:{}", m.audio_tracks));
        let roundtrip_ok = m.to_bytes() == bytes;
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let movie = movie_digest(bytes, &mut coverage)?;
        with_file_hash(
            json!({
                "coverage": coverage,
                "documented_ok": true,
                "documented": doc,
                "roundtrip_ok": roundtrip_ok,
                "max_keyframe_gap": max_key_gap,
                "movie": movie,
            }),
            bytes,
        )
    }
}

struct VxReference;

impl Digest for VxReference {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<Value> {
        let doc = documented(args, "VX reference")?;
        let v = Vx::parse(bytes).map_err(|e| malformed("parse", e))?;
        // Audio is 128 samples per packet; its length must match the movie's to a frame.
        let audio_secs =
            (v.audio_rate != 0).then(|| v.audio_packets() as f64 * 128.0 / f64::from(v.audio_rate));
        for (field, want) in doc {
            let got = match field.as_str() {
                "frame_count" => json!(v.frame_count),
                "fps" => json!(v.fps()),
                "audio_rate" => json!(v.audio_rate),
                "audio_tracks" => json!(v.audio_tracks),
                "audio_matches_duration" => json!(audio_secs
                    .map(|a| (a - v.duration_secs()).abs() < 2.0 / v.fps())
                    .unwrap_or(false)),
                other => return Err(malformed("VX reference", format!("unknown field {other}"))),
            };
            check("VX reference", field, want, got)?;
        }
        let mut coverage: BTreeSet<String> =
            doc.keys().map(|k| format!("documented:{k}")).collect();
        coverage.insert(format!("tracks:{}", v.audio_tracks));
        let roundtrip_ok = v.to_bytes() == bytes;
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let movie = movie_digest(bytes, &mut coverage)?;
        with_file_hash(
            json!({
                "coverage": coverage,
                "documented_ok": true,
                "documented": doc,
                "roundtrip_ok": roundtrip_ok,
                "movie": movie,
            }),
            bytes,
        )
    }
}

#[test]
fn media_mods_matches_spec() {
    formatkit_corpus_test::run_dir("media-mods", &MediaSubject(View::Kind(Kind::Mods)));
}

#[test]
fn media_vx_matches_spec() {
    formatkit_corpus_test::run_dir("media-vx", &MediaSubject(View::Kind(Kind::Vx)));
}

#[test]
fn media_labels_matches_spec() {
    formatkit_corpus_test::run_dir("media-labels", &MediaSubject(View::Kind(Kind::Labels)));
}

#[test]
fn media_adx_matches_spec() {
    formatkit_corpus_test::run_dir("media-adx", &MediaSubject(View::Adx));
}

#[test]
fn media_ahx_matches_spec() {
    formatkit_corpus_test::run_dir("media-ahx", &MediaSubject(View::Ahx));
}

#[test]
fn media_bink_matches_spec() {
    formatkit_corpus_test::run_dir("media-bink", &MediaSubject(View::Kind(Kind::Bink)));
}

#[test]
fn media_ogg_matches_spec() {
    formatkit_corpus_test::run_dir("media-ogg", &MediaSubject(View::Kind(Kind::Ogg)));
}

#[test]
fn media_riff_matches_spec() {
    formatkit_corpus_test::run_dir("media-riff", &MediaSubject(View::Kind(Kind::Riff)));
}

#[test]
fn media_fmv_matches_spec() {
    formatkit_corpus_test::run_dir("media-fmv", &MediaSubject(View::Kind(Kind::Fmv)));
}

#[test]
fn media_mods_reference_matches_spec() {
    formatkit_corpus_test::run_dir("media-mods-reference", &ModsReference);
}

#[test]
fn media_vx_reference_matches_spec() {
    formatkit_corpus_test::run_dir("media-vx-reference", &VxReference);
}
