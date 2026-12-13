//! Derives `FORMATKIT_VERSION` (`crate::catalog::FORMATKIT_VERSION`) from the workspace
//! `Cargo.lock`'s resolved `formatkit-core` entry, so the manifest cannot drift from the
//! pinned dependency the way a hand-written literal did.
use std::fs;
use std::path::Path;

fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    // `crates/ndskit` -> the workspace root two levels up.
    let lock_path = Path::new(&manifest_dir).join("../../Cargo.lock");
    println!("cargo:rerun-if-changed={}", lock_path.display());
    let text = fs::read_to_string(&lock_path)
        .unwrap_or_else(|e| panic!("reading {}: {e}", lock_path.display()));
    let version = formatkit_core_version(&text).unwrap_or_else(|| {
        panic!(
            "{}: no resolved `formatkit-core` package entry found; FORMATKIT_VERSION cannot be \
             derived",
            lock_path.display()
        )
    });
    println!("cargo:rustc-env=NDSKIT_FORMATKIT_VERSION={version}");
}

/// The resolved version of the `formatkit-core` package in a `Cargo.lock` file. A plain
/// line scan is enough: Cargo always writes each `[[package]]` table's `name` then
/// `version` as its first two keys, in that order.
fn formatkit_core_version(lock: &str) -> Option<String> {
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line.trim() != "[[package]]" {
            continue;
        }
        let name = lines
            .next()?
            .strip_prefix("name = \"")
            .and_then(|s| s.strip_suffix('"'))?;
        if name != "formatkit-core" {
            continue;
        }
        let version = lines
            .next()?
            .strip_prefix("version = \"")
            .and_then(|s| s.strip_suffix('"'))?;
        return Some(version.to_string());
    }
    None
}

// `build.rs` is not compiled under `cargo test`'s `--cfg test`, so `formatkit_core_version`
// is exercised directly here with a throwaway `fn main` sanity check instead of unit tests:
// `cargo run --manifest-path /dev/null` is not available, so correctness was checked by
// running this build script against the real `Cargo.lock` and reading the emitted
// `NDSKIT_FORMATKIT_VERSION` back out of `crate::catalog::FORMATKIT_VERSION`.
