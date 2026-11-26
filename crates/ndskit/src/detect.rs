//! Format identification by magic and structure (never by file extension alone).

use nds_catalog::FormatEntry;
use serde_json::{json, Value};

/// Identify `data` (named `name`, used only for the headerless kinds the asset walker
/// recognizes by their extension set). A cartridge image is recognized by its header
/// CRC-16; anything else by its signature, its compression layer and whether a format
/// crate decodes it.
pub fn detect(name: &str, data: &[u8]) -> Value {
    if crate::rom_tool::is_cartridge(data) {
        let mut ids = vec!["rom.header"];
        let fs_ok = ndskit::fs::FileSystem::parse(data).is_ok();
        if fs_ok {
            ids.push("rom.filesystem");
        }
        return json!({
            "selected": "rom.header",
            "kind": "cartridge-image",
            "evidence": if fs_ok { "header CRC-16 and filesystem tables" } else { "header CRC-16" },
            "candidates": ids,
            "size": data.len(),
        });
    }
    let facts = crate::assets::inspect(name, data);
    let sig = facts["signature"].as_str().unwrap_or("");
    let format = facts["format"].as_str().unwrap_or("");
    let decoded = matches!(facts["status"].as_str(), Some("decoded" | "container"));
    let mut cands: Vec<&FormatEntry> = crate::catalog::by_signature(format);
    if cands.is_empty() {
        cands = crate::catalog::by_signature(sig);
    }
    if cands.is_empty() && decoded {
        let f = format.to_ascii_lowercase();
        cands = crate::catalog::formats()
            .into_iter()
            .filter(|e| e.id.rsplit('.').next() == Some(f.as_str()))
            .collect();
    }
    let mut ids: Vec<&str> = cands.iter().map(|e| e.id).collect();
    // A compression layer the walker removed names the outer format when the content
    // itself is not recognized.
    let layer = facts["compression"].as_str().and_then(compression_id);
    if let Some(id) = layer {
        ids.insert(0, id);
    }
    let selected = if layer.is_some() || decoded {
        ids.first().copied()
    } else {
        None
    };
    json!({
        "selected": selected,
        "kind": if selected.is_some() { "file" } else { "unknown" },
        "evidence": if decoded { "signature and a successful decode" } else if selected.is_some() { "signature" } else { "none" },
        "candidates": ids,
        "signature": sig,
        "format": format,
        "compression": facts["compression"],
        "decoder": facts["decoder"],
        "status": facts["status"],
        "size": data.len(),
    })
}

/// The catalog id of a compression layer as the asset walker labels it.
fn compression_id(label: &str) -> Option<&'static str> {
    let id = match label {
        "lz10" => "compression.lz10",
        "lz11" => "compression.lz11",
        "huff4" | "huff8" => "compression.huffman",
        "rl" => "compression.rle",
        "diff8" | "diff16" => "compression.diff",
        "blz" => "compression.backward",
        l if l.starts_with("LZ77") => "compression.lz77-wrapped",
        _ => return None,
    };
    crate::catalog::formats()
        .iter()
        .any(|e| e.id == id)
        .then_some(id)
}
