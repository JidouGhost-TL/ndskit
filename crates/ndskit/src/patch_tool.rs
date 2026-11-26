//! `ndskit patch`: apply and create IPS, BPS and UPS patches (`formatkit-patch`).

use formatkit_patch::{bps, ips, ups};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::Report;

type R<T> = Result<T, String>;

/// Largest image a patch may produce (a DS cartridge is at most 512 MiB; DSi up to 4 GiB
/// is out of scope here).
pub const MAX_OUTPUT: usize = 1 << 30;

/// Patch formats, by their manifest names.
pub const FORMATS: [&str; 3] = ["bps", "ips", "ups"];

/// The patch format of `patch`, by its magic.
pub fn sniff(patch: &[u8]) -> Option<&'static str> {
    if patch.starts_with(b"BPS1") {
        Some("bps")
    } else if patch.starts_with(b"UPS1") {
        Some("ups")
    } else if patch.starts_with(b"PATCH") {
        Some("ips")
    } else {
        None
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn read(path: &str) -> R<Vec<u8>> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

/// Apply `patch_path` to `source_path` and return the patched bytes with a report.
/// `format` overrides the magic. BPS and UPS check their source/target CRC-32s; IPS
/// records are applied in order (later records win) and may grow the image.
pub fn apply(source_path: &str, patch_path: &str, format: Option<&str>) -> R<(Vec<u8>, Report)> {
    let source = read(source_path)?;
    let patch = read(patch_path)?;
    let fmt = match format {
        Some(f) => f,
        None => {
            sniff(&patch).ok_or_else(|| format!("{patch_path}: not an IPS, BPS or UPS patch"))?
        }
    };
    let e = |x: formatkit_core::Error| format!("{patch_path}: {fmt}: {x}");
    let out = match fmt {
        "bps" => bps::BpsPatch::parse(&patch)
            .and_then(|p| p.apply_with_limit(&source, MAX_OUTPUT))
            .map_err(e)?,
        "ups" => ups::UpsPatch::parse(&patch)
            .and_then(|p| p.apply_with_limit(&source, MAX_OUTPUT))
            .map_err(e)?,
        "ips" => {
            let p = ips::Patch::parse(&patch).map_err(e)?;
            p.apply(
                &source,
                ips::ApplyOptions {
                    overlaps: ips::OverlapPolicy::LastWriteWins,
                    growth: ips::GrowthPolicy::ZeroFill,
                    max_output_size: MAX_OUTPUT,
                },
            )
            .map_err(e)?
        }
        other => return Err(format!("unknown patch format {other:?} (bps, ips, ups)")),
    };
    let sha = hex(&Sha256::digest(&out));
    let text = format!(
        "{fmt}: {} -> {} bytes, sha256 {sha}\n",
        source.len(),
        out.len()
    );
    let doc = json!({"format": fmt, "source_bytes": source.len(), "output_bytes": out.len(),
        "output_sha256": sha});
    Ok((out, Report::new(text, doc)))
}

/// A patch in `format` that turns `source_path` into `target_path`.
pub fn create(source_path: &str, target_path: &str, format: &str) -> R<(Vec<u8>, Report)> {
    let source = read(source_path)?;
    let target = read(target_path)?;
    let patch = match format {
        "bps" => bps::BpsPatch::create(&source, &target, None),
        "ups" => ups::UpsPatch::create(&source, &target),
        "ips" => ips::create(&source, &target).map_err(|e| format!("ips: {e}"))?,
        other => return Err(format!("unknown patch format {other:?} (bps, ips, ups)")),
    };
    let text = format!("{format}: {} byte patch\n", patch.len());
    let doc = json!({"format": format, "source_bytes": source.len(), "target_bytes": target.len(),
        "patch_bytes": patch.len()});
    Ok((patch, Report::new(text, doc)))
}
