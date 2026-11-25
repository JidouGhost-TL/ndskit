//! Survey a directory of files of one format: parse / decode / rewrite counts.
//! `cargo run --release --example survey -- <kind> <dir>`
use std::collections::BTreeMap;

use nds_engine_archive as ea;
use nds_engine_codec as ec;

fn sig(d: &[u8]) -> String {
    match d.get(..4) {
        Some(m) if m.iter().all(|c| (0x20..0x7F).contains(c)) => String::from_utf8_lossy(m).into(),
        _ => "bin".into(),
    }
}

type Out = Result<(bool, Vec<String>), String>;

fn one(kind: &str, d: &[u8]) -> Out {
    let e = |x: &dyn std::fmt::Display| x.to_string();
    match kind {
        "lzo1" => {
            let f = ec::lzo1::Lzo1File::parse(d).map_err(|x| e(&x))?;
            let out = f.decode().map_err(|x| e(&x))?;
            let re = ec::lzo1::Lzo1File::encode(&out).to_bytes();
            assert_eq!(ec::lzo1::decode(&re).unwrap(), out);
            Ok((
                f.to_bytes() == d,
                vec![
                    format!("reencode-identical:{}", re == d),
                    format!("inner:{}", sig(&out)),
                ],
            ))
        }
        "pack" => {
            let f = ec::pack::PackFile::parse(d).map_err(|x| e(&x))?;
            let out = f.decode().map_err(|x| e(&x))?;
            let mut rules = "none".to_string();
            for r in nds_compress::lz::Rules::ALL {
                if nds_compress::lz::encode(&out, r).ok().as_deref() == Some(&f.stream[..]) {
                    rules = r.name();
                    break;
                }
            }
            Ok((
                f.to_bytes() == d,
                vec![
                    format!("reencode-rules:{rules}"),
                    format!("more:{}", f.more),
                    format!("inner:{}", sig(&out)),
                ],
            ))
        }
        "arch" => {
            let a = ea::arch::Arch::parse(d).map_err(|x| e(&x))?;
            let mut v = vec![format!("layout:{}", a.layout())];
            for m in a.members() {
                assert_eq!(&d[m.offset..m.offset + m.stored.len()], &m.stored[..]);
                match ea::arch::decode_member(&m) {
                    Ok(x) => v.push(format!("member:{}", sig(&x))),
                    Err(x) => v.push(format!("member-err:{x}")),
                }
            }
            Ok((a.to_bytes() == d, v))
        }
        "lmp" => {
            let f = ec::lmp::LmpFile::parse(d).map_err(|x| e(&x))?;
            let out = f.decode().map_err(|x| e(&x))?;
            if f.kind == ec::lmp::Kind::Zlib {
                assert_eq!(
                    ec::lmp::decode(&ec::lmp::LmpFile::encode_zlib(&out).to_bytes()).unwrap(),
                    out
                );
            }
            Ok((
                f.to_bytes() == d,
                vec![
                    format!("kind:{}", f.kind.name()),
                    format!("inner:{}", sig(&out)),
                ],
            ))
        }
        "rle" => {
            let f = ec::rle::RleFile::parse(d).map_err(|x| e(&x))?;
            let mut re = f.clone();
            for b in &mut re.blocks {
                *b = ec::rle::Block::encode(&b.decode().unwrap(), b.mode).unwrap();
            }
            Ok((
                f.to_bytes() == d,
                vec![
                    format!("reencode-identical:{}", re.to_bytes() == d),
                    format!("blocks:{}", f.blocks.len().min(3)),
                    format!("final-pad:{}", f.final_pad),
                ],
            ))
        }
        "asba" => {
            let out = ec::asba::decode(d).map_err(|x| e(&x))?;
            let re = ec::asba::encode(&out).map_err(|x| e(&x))?;
            Ok((
                true,
                vec![
                    format!("reencode-identical:{}", re == d),
                    format!("inner:{}", sig(&out)),
                ],
            ))
        }
        "kaph" => {
            let a = ea::kaph::Kaph::parse(d).map_err(|x| e(&x))?;
            let mut v = vec![format!("layout:{}", a.layout())];
            for m in a.members() {
                assert_eq!(&d[m.offset..m.offset + m.stored.len()], &m.stored[..]);
                v.push(format!("member:{}", sig(&m.stored)));
            }
            Ok((a.to_bytes() == d, v))
        }
        "xapa" => {
            let a = ea::xapa::Xapa::parse(d).map_err(|x| e(&x))?;
            let mut v = vec![format!("named:{}", a.named)];
            let mut all = true;
            for (m, x) in a.members().iter().zip(&a.entries) {
                assert_eq!(&d[m.offset..m.offset + m.stored.len()], &m.stored[..]);
                let out = ea::xapa::decode_entry(x).unwrap();
                v.push(format!("member:{}", sig(&out)));
                if m.codec.is_some() {
                    all &= ec::xap_lz::encode_member(&out) == m.stored;
                }
            }
            v.push(format!("reencode-identical:{all}"));
            Ok((a.to_bytes() == d, v))
        }
        k => panic!("kind {k}"),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (kind, dir) = (&a[1], &a[2]);
    let mut c: BTreeMap<String, usize> = BTreeMap::new();
    let mut shown = 0;
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let d = std::fs::read(&p).unwrap();
        match one(kind, &d) {
            Ok((rt, atoms)) => {
                *c.entry("ok".into()).or_default() += 1;
                *c.entry(format!("roundtrip:{rt}")).or_default() += 1;
                for x in atoms {
                    *c.entry(x).or_default() += 1;
                }
            }
            Err(x) => {
                *c.entry(format!("err:{}", x.chars().take(50).collect::<String>()))
                    .or_default() += 1;
                if shown < 5 {
                    eprintln!("{}: {x}", p.display());
                    shown += 1;
                }
            }
        }
    }
    for (k, v) in c {
        println!("{v:8} {k}");
    }
}
