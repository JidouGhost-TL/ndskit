//! Shared by the survey example: parse, write back and decode one file of a group.

use crate::gif::Gif;

pub struct Check {
    pub exact: bool,
    pub decode: Result<(), String>,
    pub atoms: Vec<String>,
}

pub fn check(group: &str, d: &[u8]) -> Result<Check, String> {
    let s = |e: crate::Error| e.to_string();
    match group {
        "GIF8" => {
            let g = Gif::parse(d).map_err(s)?;
            let mut atoms = vec![format!("version:{}", String::from_utf8_lossy(&g.version))];
            let n = g.images().count();
            atoms.push(format!("frames:{}", n.min(2)));
            if g.images().any(|i| i.interlaced()) {
                atoms.push("interlaced".into());
            }
            for im in g.images() {
                let want = im.width as usize * im.height as usize;
                match crate::gif::lzw_decode(im.min_code_size, &im.data.joined(), want) {
                    Ok(v) if v.len() < want => atoms.push("lzw:short".into()),
                    _ => {}
                }
            }
            if !g.trailing.is_empty() {
                atoms.push("trailing".into());
            }
            let decode = g.frames().map(|_| ()).map_err(s);
            Ok(Check {
                exact: g.to_bytes() == d,
                decode,
                atoms,
            })
        }
        "NIMG" => {
            let g = crate::nimg::Nimg::parse(d).map_err(s)?;
            let mut atoms = vec![format!("type:{}", g.pixel_type.name())];
            atoms.push(match g.pixels {
                crate::nimg::Pixels::Raw(_) => "chunk:IPXL".into(),
                _ => "chunk:CPXL".into(),
            });
            if g.size_is_decoded() {
                atoms.push("size:decoded".into());
            }
            let decode = g.to_image().map(|_| ()).map_err(s);
            Ok(Check {
                exact: g.to_bytes() == d,
                decode,
                atoms,
            })
        }
        "RGCA" => {
            let (g, lenient) = match crate::rgca::Rgca::parse(d) {
                Ok(g) => (g, false),
                Err(e) => (crate::rgca::Rgca::parse_lenient(d).map_err(|_| s(e))?, true),
            };
            let mut atoms = vec![
                format!("bpp:{:?}", g.bpp()),
                format!("mapping:{:#x}", g.mapping),
            ];
            if lenient {
                atoms.push("lenient".into());
            }
            if g.is_cut() {
                atoms.push("cut".into());
            }
            if !g.trailing.is_empty() {
                atoms.push("trailing".into());
            }
            let c = g.characters();
            let decode = nds_g2d::render_character_sheet(&c, &vec![0u16; 256], Default::default())
                .map(|_| ())
                .map_err(|e| e.to_string());
            Ok(Check {
                exact: g.to_bytes() == d,
                decode,
                atoms,
            })
        }
        _ => Err(format!("no checker for {group}")),
    }
}
