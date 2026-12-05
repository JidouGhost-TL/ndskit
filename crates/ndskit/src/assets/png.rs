//! PNG output for the asset exports.
//!
//! Every PNG goes through formatkit's compressing encoder
//! (`encode_rgba_png_with` + `PngEncodeOptions::COMPRESSED`: real DEFLATE with adaptive
//! scanline filters). Models are exported with `nds_g3d::gltf::ExportOptions::compressed`;
//! any other glTF binary is passed through [`recompress_glb`], which re-encodes embedded
//! stored-deflate PNGs in place.

use formatkit_codec::png::{encode_rgba_png_with, PngCompression, PngEncodeOptions, PngFilter};
use formatkit_core::Image;

/// Largest PNG accepted from one image.
const MAX_PNG_BYTES: usize = 256 << 20;

/// Encode `image` as a compressed PNG at deflate `level` (1-10; 9 is formatkit's
/// `COMPRESSED` default).
pub fn encode(image: &Image, level: u8) -> Result<Vec<u8>, String> {
    let opts = PngEncodeOptions::default()
        .with_compression(PngCompression::Deflate {
            level: level.clamp(1, 10),
        })
        .with_filter(PngFilter::Adaptive);
    encode_rgba_png_with(image, MAX_PNG_BYTES, &opts).map_err(|e| e.to_string())
}

/// Re-encode the PNG images embedded in a glTF binary (`.glb`) with [`encode`],
/// re-packing the binary chunk. Returns `None` (keep the input) when the file is not a
/// plain single-buffer GLB or nothing got smaller.
pub fn recompress_glb(glb: &[u8], level: u8) -> Option<Vec<u8>> {
    use serde_json::{json, Value};
    let u32_at = |o: usize| -> Option<usize> {
        glb.get(o..o + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
    };
    if glb.get(..4)? != b"glTF" || u32_at(4)? != 2 {
        return None;
    }
    let jlen = u32_at(12)?;
    if glb.get(16..20)? != b"JSON" {
        return None;
    }
    let mut doc: Value = serde_json::from_slice(glb.get(20..20 + jlen)?).ok()?;
    let bo = 20 + jlen;
    let blen = u32_at(bo)?;
    if glb.get(bo + 4..bo + 8)? != b"BIN\0" {
        return None;
    }
    let bin = glb.get(bo + 8..bo + 8 + blen)?;
    if doc["buffers"].as_array().map_or(0, Vec::len) != 1 {
        return None;
    }
    let views = doc["bufferViews"].as_array()?.clone();
    let mut replace: std::collections::HashMap<usize, Vec<u8>> = Default::default();
    for img in doc["images"].as_array().cloned().unwrap_or_default() {
        if img["mimeType"] != "image/png" {
            continue;
        }
        let Some(v) = img["bufferView"].as_u64().map(|v| v as usize) else {
            continue;
        };
        let view = views.get(v)?;
        let off = view["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = view["byteLength"].as_u64()? as usize;
        let src = bin.get(off..off + len)?;
        let Ok(image) = formatkit_codec::decode_png_rgba(src, 1 << 26) else {
            continue;
        };
        let Ok(re) = encode(&image, level) else {
            continue;
        };
        if re.len() < src.len() {
            replace.insert(v, re);
        }
    }
    if replace.is_empty() {
        return None;
    }
    let mut nbin = Vec::with_capacity(bin.len());
    let mut nviews = Vec::with_capacity(views.len());
    for (k, view) in views.iter().enumerate() {
        let off = view["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = view["byteLength"].as_u64()? as usize;
        let bytes = match replace.get(&k) {
            Some(b) => b.as_slice(),
            None => bin.get(off..off + len)?,
        };
        while !nbin.len().is_multiple_of(4) {
            nbin.push(0);
        }
        let mut nv = view.clone();
        nv["byteOffset"] = json!(nbin.len());
        nv["byteLength"] = json!(bytes.len());
        nbin.extend_from_slice(bytes);
        nviews.push(nv);
    }
    while !nbin.len().is_multiple_of(4) {
        nbin.push(0);
    }
    doc["bufferViews"] = Value::Array(nviews);
    doc["buffers"][0]["byteLength"] = json!(nbin.len());
    let mut j = serde_json::to_vec(&doc).ok()?;
    while !j.len().is_multiple_of(4) {
        j.push(b' ');
    }
    let total = 12 + 8 + j.len() + 8 + nbin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(j.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&j);
    out.extend_from_slice(&(nbin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&nbin);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn glb(doc: &serde_json::Value, bin: &[u8]) -> Vec<u8> {
        let mut j = serde_json::to_vec(doc).unwrap();
        while !j.len().is_multiple_of(4) {
            j.push(b' ');
        }
        let mut b = bin.to_vec();
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
        let mut out = b"glTF".to_vec();
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&((28 + j.len() + b.len()) as u32).to_le_bytes());
        out.extend_from_slice(&(j.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&j);
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&b);
        out
    }

    #[test]
    fn glb_textures_are_recompressed_and_views_repacked() {
        let img = Image {
            width: 64,
            height: 64,
            rgba: [10u8, 20, 30, 255].repeat(64 * 64),
        };
        let stored = formatkit_codec::encode_rgba_png(&img, 1 << 20).unwrap();
        let geometry = [1u8, 2, 3, 4, 5, 6, 7, 8];
        let mut bin = geometry.to_vec();
        bin.extend_from_slice(&stored);
        let doc = json!({
            "asset": {"version": "2.0"},
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 8},
                {"buffer": 0, "byteOffset": 8, "byteLength": stored.len()},
            ],
            "images": [{"bufferView": 1, "mimeType": "image/png"}],
        });
        let packed = recompress_glb(&glb(&doc, &bin), 9).expect("smaller");
        let jlen = u32::from_le_bytes(packed[12..16].try_into().unwrap()) as usize;
        let d: serde_json::Value = serde_json::from_slice(&packed[20..20 + jlen]).unwrap();
        let b = &packed[28 + jlen..];
        assert_eq!(&b[..8], &geometry);
        let v = &d["bufferViews"][1];
        let (o, n) = (
            v["byteOffset"].as_u64().unwrap() as usize,
            v["byteLength"].as_u64().unwrap() as usize,
        );
        assert!(n < stored.len() / 4);
        assert_eq!(
            formatkit_codec::decode_png_rgba(&b[o..o + n], 1 << 20).unwrap(),
            img
        );
        assert_eq!(
            u32::from_le_bytes(packed[8..12].try_into().unwrap()) as usize,
            packed.len()
        );
    }
}
