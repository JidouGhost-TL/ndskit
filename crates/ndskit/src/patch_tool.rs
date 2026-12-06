//! `ndskit patch`: apply and create IPS, BPS and UPS patches (`formatkit-patch`), and apply the
//! verified micro-patches of the generated `ndskit-patches` registry (debug-menu enablements proven in
//! an emulator against the retail image; each is bound to its base and target SHA-256).

use formatkit_patch::{bps, ips, ups, PatchFormat};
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
    match PatchFormat::detect(patch)? {
        PatchFormat::Bps => Some("bps"),
        PatchFormat::Ips => Some("ips"),
        PatchFormat::Ups => Some("ups"),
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
            .and_then(|p| p.apply(&source, MAX_OUTPUT))
            .map_err(e)?,
        "ups" => ups::UpsPatch::parse(&patch)
            .and_then(|p| p.apply(&source, MAX_OUTPUT))
            .map_err(e)?,
        "ips" => {
            let p = ips::Patch::parse(&patch).map_err(e)?;
            p.apply(
                &source,
                ips::ApplyOptions {
                    overlaps: ips::OverlapPolicy::LastWriteWins,
                    growth: ips::GrowthPolicy::ZeroFill,
                },
                MAX_OUTPUT,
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

/// The verified micro-patch registry (generated `ndskit-patches` crate), sorted by id.
pub fn verified() -> &'static [ndskit_patches::PatchEntry] {
    ndskit_patches::PATCHES
}

/// Registry entries as JSON (no payload bytes): for `capabilities` and listings.
pub fn verified_json() -> serde_json::Value {
    serde_json::Value::Array(
        verified()
            .iter()
            .map(|e| {
                json!({"id": e.id, "title": e.title, "category": e.category,
                    "base_sha256": e.base_sha256, "target_sha256": e.target_sha256,
                    "ips_sha256": e.ips_sha256, "ips_bytes": e.ips_bytes.len(), "tags": e.tags})
            })
            .collect(),
    )
}

/// Apply a verified micro-patch to `source_path`: the entry named `id`, or the one whose base SHA-256 is
/// the source's. Refuses a source whose SHA-256 is not the entry's base, and checks the result against the
/// entry's target SHA-256.
pub fn apply_verified(source_path: &str, id: Option<&str>) -> R<(Vec<u8>, Report)> {
    let source = read(source_path)?;
    let sha = hex(&Sha256::digest(&source));
    let entry = match id {
        Some(i) => {
            ndskit_patches::find_by_id(i).ok_or_else(|| format!("no verified patch {i:?}"))?
        }
        None => {
            let all: Vec<&str> = verified()
                .iter()
                .filter(|e| e.base_sha256.eq_ignore_ascii_case(&sha))
                .map(|e| e.id)
                .collect();
            if all.len() > 1 {
                return Err(format!(
                    "{source_path}: {} verified patches apply to sha256 {sha}; pick one with --id ({})",
                    all.len(),
                    all.join(", ")
                ));
            }
            ndskit_patches::find_by_base_sha256(&sha)
                .ok_or_else(|| format!("{source_path}: no verified patch for sha256 {sha}"))?
        }
    };
    if !entry.base_sha256.eq_ignore_ascii_case(&sha) {
        return Err(format!(
            "{source_path}: sha256 {sha} is not the base of {} ({})",
            entry.id, entry.base_sha256
        ));
    }
    let p = ips::Patch::parse(entry.ips_bytes).map_err(|e| format!("{}: ips: {e}", entry.id))?;
    let out = p
        .apply(
            &source,
            ips::ApplyOptions {
                overlaps: ips::OverlapPolicy::LastWriteWins,
                growth: ips::GrowthPolicy::ZeroFill,
            },
            MAX_OUTPUT,
        )
        .map_err(|e| format!("{}: ips: {e}", entry.id))?;
    let out_sha = hex(&Sha256::digest(&out));
    if !entry.target_sha256.is_empty() && !entry.target_sha256.eq_ignore_ascii_case(&out_sha) {
        return Err(format!(
            "{}: result sha256 {out_sha} is not the recorded target",
            entry.id
        ));
    }
    let text = format!(
        "{}: {} ({} patch bytes), sha256 {out_sha}\n",
        entry.id,
        entry.title,
        entry.ips_bytes.len()
    );
    let doc = json!({"id": entry.id, "title": entry.title, "category": entry.category,
        "source_sha256": sha, "output_sha256": out_sha, "output_bytes": out.len()});
    Ok((out, Report::new(text, doc)))
}
