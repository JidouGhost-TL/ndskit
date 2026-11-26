//! `CAPABILITIES.md` and `capabilities.json` at the repository root must match what
//! `ndskit capabilities` generates from the crate catalogs. Regenerate both with
//! `NDSKIT_BLESS=1 cargo test -p ndskit-cli --test capabilities`.

use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn ndskit(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ndskit"))
        .args(args)
        .output()
        .expect("run ndskit");
    assert!(out.status.success(), "ndskit {args:?} failed");
    String::from_utf8(out.stdout).expect("utf-8")
}

fn check(name: &str, generated: &str) {
    let path = root().join(name);
    if std::env::var_os("NDSKIT_BLESS").is_some() {
        std::fs::write(&path, generated).expect("write");
        return;
    }
    let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        on_disk == generated,
        "{name} drifted from `ndskit capabilities`; regenerate with \
         NDSKIT_BLESS=1 cargo test -p ndskit-cli --test capabilities"
    );
}

#[test]
fn catalog_is_well_formed() {
    let p = ndskit::catalog::problems();
    assert!(p.is_empty(), "catalog problems: {p:#?}");
}

#[test]
fn generated_manifests_match_the_repository() {
    check("capabilities.json", &ndskit(&["capabilities", "--json"]));
    check("CAPABILITIES.md", &ndskit(&["capabilities", "--markdown"]));
}

#[test]
fn manifest_follows_the_schema() {
    let m: serde_json::Value =
        serde_json::from_str(&ndskit(&["capabilities", "--json"])).expect("json");
    assert_eq!(m["schema"], "formatkit.capabilities.v1");
    assert_eq!(m["tool"], "ndskit");
    let allowed = ["parse", "decode", "reproduce", "edit", "author"];
    let formats = m["formats"].as_array().expect("formats");
    assert!(!formats.is_empty());
    for f in formats {
        for c in f["capabilities"].as_array().expect("capabilities") {
            assert!(allowed.contains(&c.as_str().unwrap_or("")), "{f}");
        }
        let tier = f["tier"].as_u64().expect("tier");
        assert!(tier <= 3, "{f}");
    }
}

/// With a corpus configured, every tier-2 claim names corpus keys that exist there.
#[test]
fn tier_two_claims_name_existing_corpus_keys() {
    let Some(dir) = std::env::var_os("FORMATKIT_CORPUS_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    for e in ndskit::catalog::formats() {
        if e.tier < 2 {
            continue;
        }
        for k in e.corpus_keys {
            assert!(
                dir.join(k).join("spec.json").is_file(),
                "{}: corpus key {k} has no spec.json",
                e.id
            );
        }
    }
}
