//! The capability manifest (`formatkit.capabilities.v1`), composed from the `FORMATS`
//! records every format crate contributes. `ndskit capabilities` prints it;
//! `CAPABILITIES.md` and `capabilities.json` at the repository root are generated from
//! it and a test fails when they drift.

use nds_catalog::{Capability, FormatEntry};
use serde_json::{json, Value};

pub use nds_catalog::{Category, FormatEntry as Entry};

/// Manifest schema.
pub const SCHEMA: &str = "formatkit.capabilities.v1";
/// The FormatKit release the workspace is built against, read from the workspace
/// `Cargo.lock`'s resolved `formatkit-core` entry by `build.rs` so this cannot drift from
/// the pinned dependency the way a hand-written literal did.
pub const FORMATKIT_VERSION: &str = env!("NDSKIT_FORMATKIT_VERSION");

/// Every crate's records, in crate order.
pub const SOURCES: &[&[FormatEntry]] = &[
    nds_rom::catalog::FORMATS,
    nds_fs::catalog::FORMATS,
    nds_banner::catalog::FORMATS,
    nds_nitro::catalog::FORMATS,
    nds_compress::catalog::FORMATS,
    nds_narc::catalog::FORMATS,
    nds_g2d::catalog::FORMATS,
    nds_g2d_cell::catalog::FORMATS,
    nds_g2d_legacy::catalog::FORMATS,
    nds_g3d::catalog::FORMATS,
    nds_g3d_anim::catalog::FORMATS,
    nds_texobj::catalog::FORMATS,
    nds_onyx::catalog::FORMATS,
    nds_nspace::catalog::FORMATS,
    nds_font::catalog::FORMATS,
    nds_snd::catalog::FORMATS,
    nds_snd_wave::catalog::FORMATS,
    nds_sad::catalog::FORMATS,
    nds_media::catalog::FORMATS,
    nds_text::catalog::FORMATS,
    nds_enginetext::catalog::FORMATS,
    nds_engine_gfx::catalog::FORMATS,
    nds_engine_codec::catalog::FORMATS,
    nds_engine_archive::catalog::FORMATS,
    nds_save::catalog::FORMATS,
    SYNTH,
];

/// Sequence rendering through the standalone `nitro-sequencer` crate (`ndskit audio render`).
pub const SYNTH: &[FormatEntry] = &[FormatEntry {
    id: "audio.snd-sequence-render",
    category: nds_catalog::Category::Audio,
    crate_name: "nitro-sequencer",
    capabilities: nds_catalog::caps::PD,
    tier: 1,
    signatures: &[],
    corpus_keys: &["snd-synth-render"],
    notes: "SSEQ/SSAR sequences played through a port of the retail ARM7 NitroSDK SND driver (NitroSDK 2.x and 3.x+/TwlSDK generations, detected from the ARM7 module) and the DS sound-hardware model, written as WAV: the per-tick sound-register state is byte-exact against the retail drivers; the PCM mix is modelled from the NITRO Programming Manual, not verified against hardware.",
}];

/// Every record, sorted by id.
pub fn formats() -> Vec<&'static FormatEntry> {
    let mut v: Vec<&'static FormatEntry> = SOURCES.iter().flat_map(|s| s.iter()).collect();
    v.sort_by_key(|e| e.id);
    v
}

/// Problems with the composed catalog: malformed records and duplicate ids.
pub fn problems() -> Vec<String> {
    let all = formats();
    let mut p: Vec<String> = all.iter().flat_map(|e| e.problems()).collect();
    for w in all.windows(2) {
        if w[0].id == w[1].id {
            p.push(format!("duplicate id {}", w[0].id));
        }
    }
    p
}

/// Records whose signatures include `sig` (reading order, as the asset walker names it).
pub fn by_signature(sig: &str) -> Vec<&'static FormatEntry> {
    formats()
        .into_iter()
        .filter(|e| e.signatures.contains(&sig))
        .collect()
}

fn entry_json(e: &FormatEntry) -> Value {
    json!({
        "id": e.id,
        "category": e.category.as_str(),
        "crate": e.crate_name,
        "capabilities": e.capabilities.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        "tier": e.tier,
        "signatures": e.signatures,
        "corpus_keys": e.corpus_keys,
        "notes": e.notes,
    })
}

/// The manifest for `tool` at `version`.
pub fn manifest(tool: &str, version: &str) -> Value {
    let all = formats();
    let saves: Vec<&str> = all
        .iter()
        .filter(|e| e.category == Category::Save)
        .map(|e| e.id)
        .collect();
    json!({
        "schema": SCHEMA,
        "tool": tool,
        "version": version,
        "formatkit_version": FORMATKIT_VERSION,
        "formats": all.iter().map(|e| entry_json(e)).collect::<Vec<_>>(),
        "save_engines": saves,
        "patch_formats": crate::patch_tool::FORMATS,
        "verified_patches": crate::patch_tool::verified_json(),
        "summary": summary(&all),
    })
}

fn summary(all: &[&FormatEntry]) -> Value {
    let mut tiers = [0usize; 4];
    for e in all {
        tiers[e.tier.min(3) as usize] += 1;
    }
    let caps: serde_json::Map<String, Value> = Capability::ALL
        .iter()
        .map(|c| {
            (
                c.as_str().to_string(),
                json!(all.iter().filter(|e| e.has(*c)).count()),
            )
        })
        .collect();
    json!({
        "formats": all.len(),
        "by_tier": {"0": tiers[0], "1": tiers[1], "2": tiers[2], "3": tiers[3]},
        "by_capability": caps,
    })
}

/// `CAPABILITIES.md`, generated from [`manifest`].
pub fn markdown(tool: &str, version: &str) -> String {
    let all = formats();
    let mut s = String::new();
    s.push_str("# ndskit capabilities\n\n");
    s.push_str(
        "Generated by `ndskit capabilities --markdown` from the `catalog` module of every \
         format crate. Do not edit by hand: `cargo test -p ndskit-cli --test capabilities` \
         fails when this file or `capabilities.json` drifts from the code; regenerate both \
         with `NDSKIT_BLESS=1 cargo test -p ndskit-cli --test capabilities`.\n\n",
    );
    s.push_str(&format!(
        "Tool `{tool}` {version}, FormatKit {FORMATKIT_VERSION}, schema `{SCHEMA}`.\n\n"
    ));
    s.push_str(
        "Capabilities: `parse` (strict structural parse), `decode` (neutral output: pixels, \
         PCM, MIDI, glTF, bytes, text, fields), `reproduce` (byte-identical rewrite), `edit` \
         (modified content written back with its layout recomputed), `author` (new files \
         from neutral input or parts).\n\n\
         Tiers: `2` = the external golden corpus keys listed pass in required mode \
         (`tools/run-corpus-safe.sh`); `1` = synthetic producer tests only; `0` = no \
         recorded acceptance test. No format claims tier `3` (independent native consumer).\n\n",
    );
    let sum = summary(&all);
    s.push_str("| | formats | tier 2 | tier 1 | tier 0 |\n|---|---:|---:|---:|---:|\n");
    s.push_str(&format!(
        "| all | {} | {} | {} | {} |\n\n",
        all.len(),
        sum["by_tier"]["2"],
        sum["by_tier"]["1"],
        sum["by_tier"]["0"]
    ));
    let mut cats: Vec<Category> = all.iter().map(|e| e.category).collect();
    cats.sort();
    cats.dedup();
    for c in cats {
        s.push_str(&format!("## {}\n\n", c.as_str()));
        s.push_str("| id | crate | capabilities | tier | signatures | corpus keys | notes |\n");
        s.push_str("|---|---|---|---:|---|---|---|\n");
        for e in all.iter().filter(|e| e.category == c) {
            let caps: Vec<&str> = e.capabilities.iter().map(|c| c.as_str()).collect();
            s.push_str(&format!(
                "| `{}` | {} | {} | {} | {} | {} | {} |\n",
                e.id,
                e.crate_name,
                caps.join(", "),
                e.tier,
                e.signatures
                    .iter()
                    .map(|x| format!("`{x}`"))
                    .collect::<Vec<_>>()
                    .join(" "),
                e.corpus_keys
                    .iter()
                    .map(|x| format!("`{x}`"))
                    .collect::<Vec<_>>()
                    .join(" "),
                e.notes.replace('|', "\\|")
            ));
        }
        s.push('\n');
    }
    s
}
