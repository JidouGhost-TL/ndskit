//! Golden-corpus tests over real banners (see `CONVENTIONS.md`, "Corpus tests").
//!
//! - `rom-banner`: one banner file per sample, cut to its stored size.
//! - `rom-banner-embedded`: one cartridge image per sample; the banner is located
//!   through the header.
//!
//! The digest records the kind, every checksum slot (stored and recomputed), whether the
//! banner writes back byte-identically, and content hashes of the decoded icon, the
//! titles, the JSON export and every rendered animation key. Skips unless
//! `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest, HashStream};
use nds_banner::{Banner, EndMode, Kind};
use serde_json::json;

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::V1 => "v1",
        Kind::V2 => "v2",
        Kind::V3 => "v3",
        Kind::Twl => "twl",
    }
}

/// Digest of a banner parsed from the start of `data`.
fn banner_digest(
    b: &Banner,
    data: &[u8],
    coverage: &mut BTreeSet<String>,
) -> formatkit_core::Result<serde_json::Value> {
    let size = b.kind.size();
    coverage.insert(format!("kind:{}", kind_name(b.kind)));
    let out = b.to_bytes().map_err(|e| malformed("write", e))?;
    let roundtrip_ok = data.get(..size) == Some(&out[..]);
    if !roundtrip_ok {
        coverage.insert("roundtrip:differs".into());
    }
    let crcs = b.crc_status().map_err(|e| malformed("crc", e))?;
    let crc: Vec<_> = crcs
        .iter()
        .map(|c| {
            coverage.insert(format!(
                "crc-{}:{}",
                c.slot.name(),
                if c.ok() { "ok" } else { "mismatch" }
            ));
            json!({"slot": c.slot.name(), "stored": c.stored, "computed": c.computed})
        })
        .collect();
    if b.reserved.iter().any(|&x| x != 0) {
        coverage.insert("header:reserved-nonzero".into());
    }
    if b.twl_reserved.iter().any(|&x| x != 0) {
        coverage.insert("twl:reserved-nonzero".into());
    }
    let mut titles = HashStream::new();
    let mut empty_titles = 0usize;
    for t in &b.titles {
        if t[0] == 0 {
            empty_titles += 1;
        }
        for u in t {
            titles.update(&u.to_le_bytes());
        }
    }
    if empty_titles > 0 {
        coverage.insert("titles:some-empty".into());
    }
    let icon = b.icon.to_image();
    let png = b.icon_png().map_err(|e| malformed("png", e))?;
    let animation = match &b.animation {
        None => serde_json::Value::Null,
        Some(a) => {
            coverage.insert(format!(
                "animation:{}",
                match a.end_mode() {
                    Some(EndMode::Loop) => "loop".to_owned(),
                    Some(EndMode::Stop) => "stop".to_owned(),
                    Some(EndMode::Other(v)) => format!("end-{v}"),
                    None => "empty".to_owned(),
                }
            ));
            let mut frames = HashStream::new();
            for k in a.keys() {
                let img = a.render_key(*k);
                frames.update(&img.rgba);
                if k.flip_h() || k.flip_v() {
                    coverage.insert("animation:flip".into());
                }
            }
            json!({"keys": a.keys().len(), "frames_hash": frames.finish()})
        }
    };
    if data.len() > size {
        coverage.insert("stored:trailing".into());
    }
    Ok(json!({
        "kind": kind_name(b.kind),
        "size": size,
        "roundtrip_ok": roundtrip_ok,
        "crc": crc,
        "titles": b.titles.len(),
        "empty_titles": empty_titles,
        "titles_hash": titles.finish(),
        "icon_rgba_hash": hash_bytes(&icon.rgba),
        "icon_png_hash": hash_bytes(&png),
        "json_hash": hash_bytes(b.to_json().to_string().as_bytes()),
        "animation": animation,
    }))
}

struct BannerFile;

impl Digest for BannerFile {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let b = Banner::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let mut d = banner_digest(&b, bytes, &mut coverage)?;
        d["coverage"] = json!(coverage);
        with_file_hash(d, bytes)
    }
}

struct EmbeddedBanner;

impl Digest for EmbeddedBanner {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let h = nds_rom::Header::parse(bytes).map_err(|e| malformed("header", e))?;
        let b = Banner::from_rom(bytes)
            .map_err(|e| malformed("parse", e))?
            .ok_or_else(|| malformed("banner", "the header declares no banner"))?;
        let data = &bytes[h.banner_offset as usize..];
        let mut coverage = BTreeSet::new();
        let mut d = banner_digest(&b, data, &mut coverage)?;
        // The image continues past the banner, so trailing data says nothing here.
        coverage.remove("stored:trailing");
        coverage.insert(
            if h.banner_offset % 0x200 == 0 {
                "offset:512-aligned"
            } else {
                "offset:unaligned"
            }
            .into(),
        );
        d["coverage"] = json!(coverage);
        d["banner_offset"] = json!(h.banner_offset);
        with_file_hash(d, bytes)
    }
}

#[test]
fn rom_banner_matches_spec() {
    formatkit_corpus_test::run_dir("rom-banner", &BannerFile);
}

#[test]
fn rom_banner_embedded_matches_spec() {
    formatkit_corpus_test::run_dir("rom-banner-embedded", &EmbeddedBanner);
}
