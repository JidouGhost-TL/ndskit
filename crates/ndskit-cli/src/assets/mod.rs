//! `ndskit assets <rom> <outdir>`: walk a whole cartridge image and export every object
//! it can decode to neutral files.
//!
//! Layout of `<outdir>`:
//!
//! - `assets.jsonl`: one row per object (filesystem file, archive member, banner) with
//!   its path, container chain, signature, decoder, status, export files, pairing,
//!   round-trip flag (`--verify`) and errors.
//! - `export/<path>...`: PNG, glTF, WAV, MIDI, JSON and BDF exports, named after the
//!   object's path (archives become directories).
//! - `raw/<aa>/<sha256>.bin`: original bytes of objects that are not stored verbatim
//!   in the ROM (decompressed content), deduplicated by SHA-256. Objects whose bytes sit
//!   in the ROM record `raw.rom_offset`/`raw.length` instead.
//! - `summary.json`: per-signature counts.
//!
//! Errors are recorded per object and never stop the walk.

mod decode;
mod engine;
mod engine_gfx;
mod legacy;
mod nspace;
mod onyx;
mod pair;
mod png;
mod text;
pub(crate) mod walk;

use std::collections::{BTreeMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use formatkit_core::Image;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const USAGE: &str = "ndskit assets <rom.nds> <outdir> [--verify] [--jobs N] [--png-level 1-10] [--anim-frames] [--raw-all|--no-raw] [--pairing <code-pairs.json>]";
const SCHEMA: &str = "ndskit.assets/1";

pub struct Opts {
    pub verify: bool,
    pub jobs: usize,
    pub png_level: u8,
    /// Also write per-frame sampled JSON for joint animations (large).
    pub anim_frames: bool,
    /// `all`: also store bytes that are in the ROM; `none`: never store raw bytes.
    pub raw: RawPolicy,
    /// Keep each object's re-encoded bytes on its [`decode::Outcome`] (rebuild).
    pub keep_written: bool,
    /// Pairings found in the program code, merged over the name pairings (see
    /// [`pair::CodePairs`]).
    pub pairing: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RawPolicy {
    Derived,
    All,
    None,
}

/// Output directory writer with byte and file counters.
pub struct Sink {
    root: PathBuf,
    /// False for a sink that discards every export (re-encoding only).
    enabled: bool,
    png_level: u8,
    dirs: Mutex<HashSet<PathBuf>>,
    raw_seen: Mutex<HashSet<String>>,
    pub bytes: AtomicU64,
    pub files: AtomicU64,
    pub raw_bytes: AtomicU64,
}

impl Sink {
    fn new(root: &Path, png_level: u8) -> Self {
        Self {
            root: root.to_path_buf(),
            enabled: true,
            png_level,
            dirs: Mutex::new(HashSet::new()),
            raw_seen: Mutex::new(HashSet::new()),
            bytes: AtomicU64::new(0),
            files: AtomicU64::new(0),
            raw_bytes: AtomicU64::new(0),
        }
    }

    fn ensure_dir(&self, dir: &Path) -> std::io::Result<()> {
        if self.dirs.lock().unwrap().contains(dir) {
            return Ok(());
        }
        std::fs::create_dir_all(dir)?;
        self.dirs.lock().unwrap().insert(dir.to_path_buf());
        Ok(())
    }

    /// Create `rel` as a directory and return its absolute path.
    pub fn dir(&self, rel: &str) -> std::io::Result<PathBuf> {
        if !self.enabled {
            return Err(std::io::Error::other("exports disabled"));
        }
        let p = self.root.join(rel);
        self.ensure_dir(&p)?;
        Ok(p)
    }

    pub fn write(&self, rel: &str, data: &[u8]) -> std::io::Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let p = self.root.join(rel);
        if let Some(d) = p.parent() {
            self.ensure_dir(d)?;
        }
        std::fs::write(&p, data)?;
        self.bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
        self.files.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    pub fn png(&self, rel: &str, img: &Image) -> std::io::Result<()> {
        if !self.enabled {
            return Ok(());
        }
        if img.width == 0 || img.height == 0 {
            return Err(std::io::Error::other("empty image"));
        }
        let bytes = png::encode(img, self.png_level).map_err(std::io::Error::other)?;
        self.write(rel, &bytes)
    }

    /// Count a file some crate wrote itself.
    pub fn count_file(&self, p: &Path) {
        if let Ok(m) = std::fs::metadata(p) {
            self.bytes.fetch_add(m.len(), Ordering::Relaxed);
            self.files.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Store `data` under `raw/` once per SHA-256; returns the relative path.
    fn raw(&self, sha: &str, data: &[u8]) -> std::io::Result<String> {
        let rel = format!("raw/{}/{sha}.bin", &sha[..2]);
        if self.raw_seen.lock().unwrap().insert(sha.to_string()) {
            self.write(&rel, data)?;
            self.raw_bytes
                .fetch_add(data.len() as u64, Ordering::Relaxed);
        }
        Ok(rel)
    }
}

fn parse_opts(rest: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        verify: false,
        jobs: std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(4),
        png_level: 9,
        anim_frames: false,
        raw: RawPolicy::Derived,
        keep_written: false,
        pairing: None,
    };
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--verify" => o.verify = true,
            "--anim-frames" => o.anim_frames = true,
            "--raw-all" => o.raw = RawPolicy::All,
            "--no-raw" => o.raw = RawPolicy::None,
            "--pairing" => {
                let f = it
                    .next()
                    .ok_or_else(|| format!("--pairing needs a file\n{USAGE}"))?;
                o.pairing = Some(PathBuf::from(f));
            }
            "--jobs" | "--png-level" => {
                let v: usize = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or_else(|| format!("{a} needs a number\n{USAGE}"))?;
                if a == "--jobs" {
                    o.jobs = v.clamp(1, 64);
                } else {
                    o.png_level = v.clamp(1, 10) as u8;
                }
            }
            _ => return Err(format!("unknown option {a}\n{USAGE}")),
        }
    }
    Ok(o)
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

#[derive(Default)]
struct SigStats {
    objects: u64,
    decoded: u64,
    failed: u64,
    unsupported: u64,
    framed: u64,
    verified: u64,
    verify_failed: u64,
    exports: u64,
    bytes: u64,
}

pub fn run(rom_path: &str, out_dir: &str, rest: &[String]) -> Result<(), String> {
    let opts = parse_opts(rest)?;
    let t0 = Instant::now();
    let rom = std::fs::read(rom_path).map_err(|e| format!("{rom_path}: {e}"))?;
    let header = ndskit::rom::Header::parse(&rom).map_err(|e| format!("{rom_path}: {e}"))?;
    let release_key = ndskit::rom::release_key(&header, &rom);
    let rom_sha = hex(&Sha256::digest(&rom));
    let out = Path::new(out_dir);
    std::fs::create_dir_all(out).map_err(|e| format!("{out_dir}: {e}"))?;
    let sink = Sink::new(out, opts.png_level);

    let (walker, _fs) =
        walk::Walker::walk(&rom).map_err(|e| format!("{rom_path}: filesystem: {e}"))?;
    let objs = walker.objs;
    let t_walk = t0.elapsed().as_secs_f64();
    let mut ctx = decode::Ctx::new(&rom, &objs, &opts, &sink);
    let mut code_info = Value::Null;
    if let Some(f) = &opts.pairing {
        let doc: Value = std::fs::read(f)
            .map_err(|e| format!("{}: {e}", f.display()))
            .and_then(|b| {
                serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", f.display()))
            })?;
        let paths: Vec<&str> = objs.iter().map(|o| o.path.as_str()).collect();
        let sigs: Vec<&str> = objs.iter().map(|o| o.sig.as_str()).collect();
        ctx.code = pair::CodePairs::resolve(&doc, &paths, &sigs);
        code_info = json!({
            "schema": doc["schema"], "method_version": doc["method_version"],
            "generated_utc": doc["generated_utc"], "rom_sha256_match": doc["rom_sha256"].as_str().map(|h| h == rom_sha),
            "pairs": ctx.code.len(), "unresolved_subjects": ctx.code.unresolved_subjects,
        });
    }
    let ctx = ctx;

    // Decode in parallel; rows come back in object order.
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<decode::Outcome>>> =
        Mutex::new((0..objs.len()).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..opts.jobs.min(objs.len().max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= objs.len() {
                    break;
                }
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    decode::decode(&ctx, i)
                }));
                let outcome = r.unwrap_or_else(|p| decode::Outcome {
                    decoder: None,
                    status: "error",
                    errors: vec![format!("decoder panicked: {}", panic_text(p.as_ref()))],
                    info: Value::Null,
                    pairing: Value::Null,
                    ..Default::default()
                });
                results.lock().unwrap()[i] = Some(outcome);
            });
        }
    });
    std::panic::set_hook(prev_hook);
    let results = results.into_inner().unwrap();

    // Rows.
    let mut stats: BTreeMap<String, SigStats> = BTreeMap::new();
    let mut jsonl = std::io::BufWriter::new(
        std::fs::File::create(out.join("assets.jsonl.part")).map_err(|e| e.to_string())?,
    );
    let container_sigs = [
        "NARC", "SDAT", "CONCAT", "TBND", "ARCH", "KAPH", "XapA", "RLE!",
    ];
    for (i, (o, r)) in objs.iter().zip(results).enumerate() {
        let r = r.unwrap_or_default();
        let content = o.content.bytes(&rom);
        let sha = hex(&Sha256::digest(content));
        let in_rom = o.content.rom_offset();
        let raw = match (in_rom, opts.raw) {
            (_, RawPolicy::None) => json!({"stored": false}),
            (Some(off), RawPolicy::Derived) => json!({"rom_offset": off, "length": content.len()}),
            (None, RawPolicy::Derived) if container_sigs.contains(&o.sig.as_str()) => {
                json!({"stored": false, "derived": "decompress the stored bytes; members are their own rows"})
            }
            _ if content.is_empty() => json!({"stored": false}),
            _ => match sink.raw(&sha, content) {
                Ok(rel) => {
                    let mut v = json!({"file": rel});
                    if let Some(off) = in_rom {
                        v["rom_offset"] = json!(off);
                        v["length"] = json!(content.len());
                    }
                    v
                }
                Err(e) => json!({"stored": false, "error": e.to_string()}),
            },
        };
        let mut errors = o.walk_errors.clone();
        errors.extend(r.errors.iter().cloned());
        let status =
            if !o.walk_errors.is_empty() && r.status != "error" && r.status != "unsupported" {
                "error"
            } else if r.status.is_empty() {
                "unsupported"
            } else {
                r.status
            };
        // Headerless files are identified by extension, media by the container kind.
        let format = match o.ext.as_str() {
            "nbfp" | "nbfc" | "nbfs" | "ntft" | "ntfp" | "ntfi" if r.decoder.is_some() => {
                o.ext.clone()
            }
            _ => match r.info.get("kind").and_then(Value::as_str) {
                Some(k) if matches!(r.decoder, Some("nds-media" | "nds-text")) => k.to_string(),
                _ => o.sig.clone(),
            },
        };
        let mut row = json!({
            "i": i,
            "path": o.path,
            "chain": o.chain,
            "stored_rom_offset": o.stored.rom_offset(),
            "stored_size": o.stored.len(),
            "compression": o.compression,
            "size": content.len(),
            "sha256": sha,
            "signature": o.sig,
            "format": format,
            "ext": o.ext,
            "parent": o.parent,
            "decoder": r.decoder,
            "status": status,
            "exports": r.exports,
            "verified": r.verified,
            "errors": errors,
            "raw": raw,
        });
        if let Some(n) = &r.verify_note {
            row["verify_note"] = json!(n);
        }
        if !r.info.is_null() {
            row["info"] = r.info;
        }
        if !r.pairing.is_null() {
            row["pairing"] = r.pairing;
        }
        if !o.meta.is_null() {
            row["container_meta"] = o.meta.clone();
        }
        let st = stats.entry(format).or_default();
        st.objects += 1;
        st.bytes += content.len() as u64;
        st.exports += row["exports"].as_array().map_or(0, |a| a.len() as u64);
        match status {
            "decoded" | "container" => st.decoded += 1,
            "framed" => st.framed += 1,
            "unsupported" => st.unsupported += 1,
            _ => st.failed += 1,
        }
        match r.verified {
            Some(true) => st.verified += 1,
            Some(false) => st.verify_failed += 1,
            None => {}
        }
        serde_json::to_writer(&mut jsonl, &row).map_err(|e| e.to_string())?;
        jsonl.write_all(b"\n").map_err(|e| e.to_string())?;
    }
    jsonl.flush().map_err(|e| e.to_string())?;
    drop(jsonl);
    std::fs::rename(out.join("assets.jsonl.part"), out.join("assets.jsonl"))
        .map_err(|e| e.to_string())?;

    let by_sig: BTreeMap<&String, Value> = stats
        .iter()
        .map(|(k, s)| {
            (
                k,
                json!({"objects": s.objects, "decoded": s.decoded, "failed": s.failed,
                       "unsupported": s.unsupported, "framed": s.framed, "verified": s.verified,
                       "verify_failed": s.verify_failed, "exports": s.exports, "bytes": s.bytes}),
            )
        })
        .collect();
    let sum = |f: fn(&SigStats) -> u64| stats.values().map(f).sum::<u64>();
    let summary = json!({
        "schema": SCHEMA,
        "producer": format!("ndskit-cli {}", env!("CARGO_PKG_VERSION")),
        "release_key": release_key,
        "rom_sha256": rom_sha,
        "rom_bytes": rom.len(),
        "options": {"verify": opts.verify, "jobs": opts.jobs, "png_level": opts.png_level,
                    "anim_frames": opts.anim_frames,
                    "raw": match opts.raw { RawPolicy::Derived => "derived", RawPolicy::All => "all", RawPolicy::None => "none" }},
        "objects": objs.len(),
        "decoded": sum(|s| s.decoded),
        "failed": sum(|s| s.failed),
        "unsupported": sum(|s| s.unsupported),
        "framed": sum(|s| s.framed),
        "verified": sum(|s| s.verified),
        "verify_failed": sum(|s| s.verify_failed),
        "export_files": sink.files.load(Ordering::Relaxed),
        "export_bytes": sink.bytes.load(Ordering::Relaxed),
        "raw_bytes": sink.raw_bytes.load(Ordering::Relaxed),
        "walk_sec": (t_walk * 10.0).round() / 10.0,
        "elapsed_sec": (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0,
        "by_format": by_sig,
    });
    let mut summary = summary;
    if !code_info.is_null() {
        summary["code_pairing"] = code_info;
    }
    std::fs::write(
        out.join("summary.json"),
        serde_json::to_vec_pretty(&summary).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    crate::emit(&format!(
        "{release_key}: {} objects, {} decoded, {} failed, {} unsupported{}; {} files, {} bytes in {:.1}s\n",
        objs.len(),
        summary["decoded"],
        summary["failed"],
        summary["unsupported"],
        if opts.verify {
            format!(", {} verified, {} verify failures", summary["verified"], summary["verify_failed"])
        } else {
            String::new()
        },
        summary["export_files"],
        summary["export_bytes"],
        t0.elapsed().as_secs_f64()
    ))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// What re-encoding one object through its format crate gave.
pub struct Reencoded {
    /// The crate that decoded it, if any.
    pub decoder: Option<&'static str>,
    /// The format label `assets` would record (signature, or the headerless kind).
    pub format: String,
    /// `Some(bytes)` when the crate parsed the object and wrote it back.
    pub written: Option<Vec<u8>>,
    /// Why there are no written bytes (unsupported, parse or write failure).
    pub note: Option<String>,
}

/// Parse `data` (an object called `name`; `sig` overrides the sniffed signature) with the
/// decoder `assets` would pick and write it back, without exporting anything. Objects
/// that need partner files to render are re-encoded on their own bytes alone.
pub fn reencode(name: &str, sig: Option<&str>, data: &[u8]) -> Reencoded {
    use std::sync::Arc;
    let buf = Arc::new(data.to_vec());
    let src = walk::Src::Buf(buf, 0, data.len());
    let sig = sig.map(str::to_owned).unwrap_or_else(|| walk::sniff(data));
    let obj = walk::Obj {
        path: name.to_string(),
        key: "object".into(),
        chain: Vec::new(),
        stored: src.clone(),
        compression: None,
        content: src,
        group: "rebuild".into(),
        order: 0,
        name: name.rsplit('/').next().unwrap_or(name).to_string(),
        ext: walk::ext_of(name),
        sig: sig.clone(),
        parent: None,
        meta: Value::Null,
        walk_errors: Vec::new(),
    };
    let opts = Opts {
        verify: true,
        jobs: 1,
        png_level: 1,
        anim_frames: false,
        raw: RawPolicy::None,
        keep_written: true,
        pairing: None,
    };
    let mut sink = Sink::new(Path::new(""), 1);
    sink.enabled = false;
    let objs = [obj];
    let ctx = decode::Ctx::new(&[], &objs, &opts, &sink);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode::decode(&ctx, 0)));
    let out = match r {
        Ok(o) => o,
        Err(p) => {
            return Reencoded {
                decoder: None,
                format: sig,
                written: None,
                note: Some(format!("decoder panicked: {}", panic_text(p.as_ref()))),
            }
        }
    };
    let format = match out.info.get("kind").and_then(Value::as_str) {
        Some(k) if matches!(out.decoder, Some("nds-media" | "nds-text")) => k.to_string(),
        _ => match objs[0].ext.as_str() {
            e @ ("nbfp" | "nbfc" | "nbfs" | "ntft" | "ntfp" | "ntfi") if out.decoder.is_some() => {
                e.to_string()
            }
            _ => sig,
        },
    };
    let note = if out.written.is_some() {
        None
    } else if let Some(n) = out.verify_note {
        Some(n)
    } else if out.decoder.is_none() {
        Some("unsupported".into())
    } else {
        Some(out.errors.join("; "))
    };
    Reencoded {
        decoder: out.decoder,
        format,
        written: out.written,
        note,
    }
}
