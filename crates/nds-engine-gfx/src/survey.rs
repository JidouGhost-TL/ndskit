//! Shared by the survey example: parse, write back and decode one file of a group.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::gif::Gif;

pub struct Check {
    pub exact: bool,
    pub decode: Result<(), String>,
    pub atoms: Vec<String>,
}

pub fn check(group: &str, d: &[u8]) -> Result<Check, String> {
    check_named(group, "", d)
}

pub fn check_named(group: &str, name: &str, d: &[u8]) -> Result<Check, String> {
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
        "NTEX" => {
            let g = crate::ntex::Ntex::parse(d).map_err(s)?;
            let mut atoms = vec![format!("{}:fmt{}", g.layout_name(), g.gx_format())];
            if let crate::ntex::Ntex::Header32(h) = &g {
                atoms.push(format!("kind{}", h.kind));
                if !h.trailing.is_empty() {
                    atoms.push("trailing".into());
                }
            }
            let decode = g.to_image().map(|_| ()).map_err(s);
            Ok(Check {
                exact: g.to_bytes() == d,
                decode,
                atoms,
            })
        }
        "FTEX" => {
            let g = crate::ftex::Ftex::parse(d).map_err(s)?;
            let mut atoms = vec![];
            let decode = match &g {
                crate::ftex::Ftex::Texture(t) => {
                    atoms.push(format!("codec:{:?}", t.codec()));
                    atoms.push(format!("fmt:{}", t.format));
                    if !t.has_palette() {
                        atoms.push("palette:external".into());
                    }
                    if let Ok(b) = t.body() {
                        if b.stream_short {
                            atoms.push("lz:short".into());
                        }
                        if b.reference_before_start {
                            atoms.push("lz:before".into());
                        }
                    }
                    t.to_image(None).map(|_| ()).map_err(s)
                }
                crate::ftex::Ftex::Archive(a) => {
                    atoms.push("archive".into());
                    a.images().map(|_| ()).map_err(s)
                }
            };
            Ok(Check {
                exact: g.to_bytes() == d,
                decode,
                atoms,
            })
        }
        "VCHR" => {
            let g = crate::vchr::Vchr::parse(d).map_err(s)?;
            let atoms = vec![format!("bpp:{}", g.bpp())];
            g.sheet(None);
            Ok(Check {
                exact: g.to_bytes() == d,
                decode: Ok(()),
                atoms,
            })
        }
        "VPAL" => {
            let g = crate::vchr::Vpal::parse(d).map_err(s)?;
            Ok(Check {
                exact: g.to_bytes() == d,
                decode: Ok(()),
                atoms: vec![format!("{}x{}", g.colors_per_palette, g.palettes)],
            })
        }
        "VSCR" => {
            let g = crate::vchr::Vscr::parse(d).map_err(s)?;
            Ok(Check {
                exact: g.to_bytes() == d,
                decode: Ok(()),
                atoms: vec![],
            })
        }
        "GRPH" => {
            let g = crate::grph::Grph::parse(d).map_err(s)?;
            let mut atoms = vec![];
            if g.slack > 0 {
                atoms.push("slack".into());
            }
            if g.animations().is_some() {
                atoms.push("ganm".into());
            }
            let pal = g.palette().unwrap();
            let mut decode: Result<(), String> = Ok(());
            for im in g.images() {
                atoms.push(format!(
                    "gimg:{:#x}{}",
                    im.format,
                    if im.is_compressed() { ":rl" } else { "" }
                ));
                match im.render(pal) {
                    Ok((_, m)) => {
                        if m > 0 {
                            atoms.push("out-of-palette".into())
                        }
                    }
                    Err(e) => decode = Err(e.to_string()),
                }
            }
            atoms.sort();
            atoms.dedup();
            Ok(Check {
                exact: g.to_bytes() == d,
                decode,
                atoms,
            })
        }
        "BLDT" => {
            use crate::bldt::{Bldt, Body, Kind};
            let f = Bldt::parse(d).map_err(s)?;
            let ext = name.rsplit('.').next().unwrap_or("");
            let kind = Kind::from_ext(ext);
            let (inner, nested) = f.inner().map_err(s)?;
            let b = Body::parse(kind, &inner).map_err(s)?;
            let mut atoms = vec![
                format!("kind:{}", kind.name()),
                if f.stream.is_some() {
                    "lz".into()
                } else {
                    "plain".into()
                },
            ];
            if nested {
                atoms.push("nested".into());
            }
            if let Body::Characters(c) = &b {
                atoms.push(format!("mode:{}", c.mode));
            }
            let exact = b.to_bytes() == inner && f.to_bytes() == d;
            Ok(Check {
                exact,
                decode: Ok(()),
                atoms,
            })
        }
        "PIFF" => {
            let f = crate::piff::Piff::parse(d).map_err(s)?;
            let mut atoms = vec![];
            let decode = (|| -> Result<(), String> {
                let l = f.load().map_err(s)?;
                let t = l.textures().map_err(s)?;
                if !t.is_empty() {
                    atoms.push("textures".to_string());
                }
                for x in &t {
                    x.to_image().map_err(s)?;
                }
                if let Some(fr) = l.sprite_frames() {
                    fr.map_err(s)?;
                    atoms.push("sprites".into());
                }
                Ok(())
            })();
            Ok(Check {
                exact: f.to_bytes() == d,
                decode,
                atoms,
            })
        }
        _ => Err(format!("no checker for {group}")),
    }
}
