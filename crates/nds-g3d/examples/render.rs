//! `render <file.nsbmd> <out.png> [model-index] [yaw-degrees] [textures.nsbtx]`
//!
//! A small software rasterizer over the bind-pose scene, for checking the evaluation
//! (matrices, envelopes, UVs, texture decode) by eye. Orthographic, z-buffered, textured
//! with nearest sampling, shaded by the face normal.
use nds_g3d::{scene, G3dFile, TexSet};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let f = G3dFile::parse(&std::fs::read(&a[1]).unwrap()).unwrap();
    let mi: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
    let yaw: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(30.0);
    let ext = a
        .get(5)
        .map(|p| G3dFile::parse(&std::fs::read(p).unwrap()).unwrap());
    let sets: Vec<&TexSet> = f
        .textures()
        .into_iter()
        .chain(ext.as_ref().and_then(|e| e.textures()))
        .collect();
    let m = &f.models().unwrap().models[mi];
    let sc = scene::evaluate(m).unwrap();
    let bind = m.materials.bindings();
    // decoded textures per material
    let tex: Vec<Option<formatkit_core::Image>> = bind
        .iter()
        .map(|(tn, pn)| {
            let tn = (*tn)?;
            let (ts, ti) = sets
                .iter()
                .find_map(|s| s.texture_index(&tn).map(|i| (*s, i)))?;
            let pi = pn
                .and_then(|p| ts.palette_index(&p))
                .or_else(|| ts.guess_palette(ti));
            ts.decode(ti, pi).ok().map(|d| d.image)
        })
        .collect();
    let (cy, sy) = (yaw.to_radians().cos(), yaw.to_radians().sin());
    let (cp, sp) = (20f64.to_radians().cos(), 20f64.to_radians().sin());
    let view = |p: [f64; 3]| {
        let x = cy * p[0] + sy * p[2];
        let z = -sy * p[0] + cy * p[2];
        let y = cp * p[1] - sp * z;
        let z2 = sp * p[1] + cp * z;
        [x, y, z2]
    };
    let mut pts = Vec::new();
    for d in &sc.draws {
        for v in &d.triangles {
            pts.push(view(v.pos));
        }
    }
    if pts.is_empty() {
        eprintln!("no geometry");
        return;
    }
    let (mut mn, mut mx) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in &pts {
        for k in 0..2 {
            mn[k] = mn[k].min(p[k]);
            mx[k] = mx[k].max(p[k]);
        }
    }
    let size = 512usize;
    let scale = (size as f64 - 16.0) / (mx[0] - mn[0]).max(mx[1] - mn[1]).max(1e-6);
    let to_px = |p: [f64; 3]| {
        [
            8.0 + (p[0] - mn[0]) * scale,
            size as f64 - 8.0 - (p[1] - mn[1]) * scale,
            p[2],
        ]
    };
    let mut img = vec![40u8; size * size * 4];
    for px in img.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let mut zb = vec![f64::MIN; size * size];
    for d in &sc.draws {
        if !d.visible {
            continue;
        }
        let mat = d
            .material
            .and_then(|i| m.materials.materials.get(i as usize));
        let t = d
            .material
            .and_then(|i| tex.get(i as usize).cloned().flatten());
        let base = mat.map(|m| m.diffuse()).unwrap_or(0x7fff);
        let bc = [
            (base & 31) as f64 / 31.0,
            ((base >> 5) & 31) as f64 / 31.0,
            ((base >> 10) & 31) as f64 / 31.0,
        ];
        for tri in d.triangles.chunks_exact(3) {
            let w: Vec<[f64; 3]> = tri.iter().map(|v| view(v.pos)).collect();
            let e1 = [w[1][0] - w[0][0], w[1][1] - w[0][1], w[1][2] - w[0][2]];
            let e2 = [w[2][0] - w[0][0], w[2][1] - w[0][1], w[2][2] - w[0][2]];
            let n = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            let nl = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
            let shade = 0.35 + 0.65 * (n[2] / nl).abs();
            let p: Vec<[f64; 3]> = w.iter().map(|&q| to_px(q)).collect();
            let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1])
                - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
            if area.abs() < 1e-9 {
                continue;
            }
            let x0 = p.iter().map(|q| q[0]).fold(f64::MAX, f64::min).max(0.0) as usize;
            let x1 = (p
                .iter()
                .map(|q| q[0])
                .fold(f64::MIN, f64::max)
                .min(size as f64 - 1.0)) as usize;
            let y0 = p.iter().map(|q| q[1]).fold(f64::MAX, f64::min).max(0.0) as usize;
            let y1 = (p
                .iter()
                .map(|q| q[1])
                .fold(f64::MIN, f64::max)
                .min(size as f64 - 1.0)) as usize;
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
                    let b0 =
                        ((p[1][0] - fx) * (p[2][1] - fy) - (p[2][0] - fx) * (p[1][1] - fy)) / area;
                    let b1 =
                        ((p[2][0] - fx) * (p[0][1] - fy) - (p[0][0] - fx) * (p[2][1] - fy)) / area;
                    let b2 = 1.0 - b0 - b1;
                    if b0 < 0.0 || b1 < 0.0 || b2 < 0.0 {
                        continue;
                    }
                    let z = b0 * p[0][2] + b1 * p[1][2] + b2 * p[2][2];
                    let i = y * size + x;
                    if z <= zb[i] {
                        continue;
                    }
                    let mut c = [bc[0], bc[1], bc[2], 1.0];
                    if let Some(vc) = tri[0].color {
                        c = [vc[0], vc[1], vc[2], 1.0];
                    }
                    if let (Some(t), Some(_)) = (&t, tri[0].uv) {
                        let uv = |k: usize| tri[k].uv.unwrap_or([0.0; 2]);
                        let u = b0 * uv(0)[0] + b1 * uv(1)[0] + b2 * uv(2)[0];
                        let v = b0 * uv(0)[1] + b1 * uv(1)[1] + b2 * uv(2)[1];
                        let tx = (u.floor() as i64).rem_euclid(t.width as i64) as usize;
                        let ty = (v.floor() as i64).rem_euclid(t.height as i64) as usize;
                        let o = (ty * t.width as usize + tx) * 4;
                        let s = &t.rgba[o..o + 4];
                        if s[3] < 128 {
                            continue;
                        }
                        c = [
                            c[0] * s[0] as f64 / 255.0,
                            c[1] * s[1] as f64 / 255.0,
                            c[2] * s[2] as f64 / 255.0,
                            1.0,
                        ];
                    }
                    zb[i] = z;
                    for k in 0..3 {
                        img[i * 4 + k] = (c[k] * shade * 255.0).clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }
    let png = formatkit_image::encode_png_rgba(
        &formatkit_core::Image {
            width: size as u32,
            height: size as u32,
            rgba: img,
        },
        formatkit_image::PngEncodeOptions::STORED,
        64 << 20,
    )
    .unwrap();
    std::fs::write(&a[2], png).unwrap();
    println!(
        "{} triangles, warnings: {:?}",
        sc.triangle_count(),
        sc.warnings
            .iter()
            .map(|w| w.kind())
            .collect::<std::collections::BTreeSet<_>>()
    );
}
