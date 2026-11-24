//! Re-pack decoded modules (e.g. `ndskit unpack-code` output) with the backward encoder and
//! check that decoding restores them: `cargo run --release --example backward_roundtrip -- f...`
fn main() {
    let mut failed = false;
    for path in std::env::args().skip(1) {
        let data = std::fs::read(&path).expect("read");
        match nds_compress::backward::encode(&data) {
            None => println!("{path}: {} bytes, not compressible", data.len()),
            Some(enc) => {
                let ok = nds_compress::backward::decode(&enc, nds_compress::DEFAULT_MAX_OUTPUT)
                    .is_ok_and(|d| d == data);
                failed |= !ok;
                println!(
                    "{path}: {} -> {} bytes, round trip {}",
                    data.len(),
                    enc.len(),
                    if ok { "ok" } else { "FAILED" }
                );
            }
        }
    }
    std::process::exit(i32::from(failed));
}
