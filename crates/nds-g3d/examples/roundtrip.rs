//! `roundtrip <files...>`: parse and rewrite, report mismatches.
fn main() {
    let (mut ok, mut bad) = (0, 0);
    for p in std::env::args().skip(1) {
        let data = std::fs::read(&p).unwrap();
        match nds_g3d::G3dFile::parse(&data) {
            Ok(f) => {
                let out = f.write();
                if out == data {
                    ok += 1;
                } else {
                    bad += 1;
                    let at = out
                        .iter()
                        .zip(&data)
                        .position(|(a, b)| a != b)
                        .unwrap_or(out.len().min(data.len()));
                    println!(
                        "MISMATCH {p} at {at:#x} (len {} vs {})",
                        out.len(),
                        data.len()
                    );
                }
            }
            Err(e) => {
                bad += 1;
                println!("ERR {p}: {e}");
            }
        }
    }
    println!("ok {ok} bad {bad}");
}
