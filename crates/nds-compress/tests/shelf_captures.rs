//! Byte-exact check of the backward decoder against DeSmuME RAM captures of compressed
//! overlays. Ignored by default (needs a ROM and captures outside the repo):
//!
//! ```text
//! NDS_BACKWARD_ROM=work/A3PJ.nds \
//! NDS_BACKWARD_CAPTURES=a corpus title's research/overlays/ram directory \
//!   cargo test -p nds-compress --test shelf_captures -- --ignored --nocapture
//! ```
//!
//! Captures named `ovNNNN.bin` are compared with the decoded ARM9 overlay NNNN. A capture
//! taken after the overlay's static initializers ran can legitimately differ where they
//! wrote; use decoder-return captures for a strict comparison.

use nds_compress::{backward, DEFAULT_MAX_OUTPUT};
use nds_fs::{FileSystem, Processor};

#[test]
#[ignore = "needs NDS_BACKWARD_ROM and NDS_BACKWARD_CAPTURES"]
fn overlays_match_ram_captures() {
    let (Ok(rom), Ok(dir)) = (
        std::env::var("NDS_BACKWARD_ROM"),
        std::env::var("NDS_BACKWARD_CAPTURES"),
    ) else {
        eprintln!("NDS_BACKWARD_ROM / NDS_BACKWARD_CAPTURES not set; skipping");
        return;
    };
    let image = std::fs::read(&rom).expect("read rom");
    let fs = FileSystem::parse(&image).expect("parse filesystem");
    let mut checked = 0;
    let mut failures = Vec::new();
    for ov in fs
        .overlays(Processor::Arm9)
        .iter()
        .filter(|o| o.is_compressed())
    {
        let path = std::path::Path::new(&dir).join(format!("ov{:04}.bin", ov.id));
        let Ok(want) = std::fs::read(&path) else {
            continue;
        };
        let stored = fs.data(&image, ov.file_id as u16).expect("overlay data");
        let got =
            backward::decode_overlay(ov.compressed_size, ov.ram_size, stored, DEFAULT_MAX_OUTPUT)
                .unwrap_or_else(|e| panic!("overlay {}: {e}", ov.id));
        checked += 1;
        // The encoder round-trips real code too (not byte-identical to Nintendo's packer).
        if let Some(enc) = backward::encode(&got) {
            assert_eq!(
                backward::decode(&enc, DEFAULT_MAX_OUTPUT).unwrap(),
                got,
                "re-encode overlay {}",
                ov.id
            );
        }
        if want.get(..got.len()) != Some(&got[..]) {
            let at = got.iter().zip(&want).position(|(a, b)| a != b);
            failures.push(format!("overlay {}: first mismatch at {at:?}", ov.id));
        }
    }
    eprintln!("checked {checked} overlays against captures");
    assert!(checked > 0, "no captures matched any compressed overlay");
    assert!(failures.is_empty(), "{failures:#?}");
}
