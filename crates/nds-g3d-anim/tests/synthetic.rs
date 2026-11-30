//! Synthetic fixtures: models built in code, written, re-parsed, and checked against the
//! documented layout; plus truncation and corruption robustness.

use nds_g3d_anim::anmset::{AnimFile, AnmHeader};
use nds_g3d_anim::bca::FxArray;
use nds_g3d_anim::bca::{srt, NodeTag, Rot3, RotTrack, ScaleTrack, TrackInfo, TransTrack};
use nds_g3d_anim::bma::{MatCAnm, MatCElem, MatCEntry, MatCValue};
use nds_g3d_anim::bta::{SrtElem, SrtValue, TexSrtAnm, TexSrtEntry};
use nds_g3d_anim::btp::{TexPatAnm, TexPatEntry, TexPatKey};
use nds_g3d_anim::file::G3dFrame;
use nds_g3d_anim::frame::FrameStep;
use nds_g3d_anim::{gltf, AnyAnim, JntAnm, ResDict, ResName, Residue, VisAnm};

fn name(s: &str) -> ResName {
    let mut n = [0u8; 16];
    n[..s.len()].copy_from_slice(s.as_bytes());
    ResName(n)
}

fn header(c0: u8, c1: &[u8; 2]) -> AnmHeader {
    AnmHeader {
        category0: c0,
        revision: 0,
        category1: (c1[0] as u16) << 8 | c1[1] as u16,
    }
}

fn file<A>(sig: [u8; 4], block_size: u32, anim: A) -> AnimFile<A> {
    AnimFile {
        frame: G3dFrame::new(sig),
        block_size,
        dict: ResDict::new(vec![(name("anim0"), 0x30)]).unwrap(),
        anims: vec![anim],
        residue: Residue::default(),
    }
}

/// Write, re-parse, compare; returns the bytes.
fn round_trip(a: &AnyAnim) -> Vec<u8> {
    let bytes = a.to_bytes().unwrap();
    let back = AnyAnim::parse(&bytes).unwrap();
    // Equal except for the recomputed fileSize.
    assert_eq!(back.to_json(), a.to_json());
    assert_eq!(AnyAnim::parse(&back.to_bytes().unwrap()).unwrap(), back);
    assert_eq!(back.to_bytes().unwrap(), bytes);
    assert!(back.residue().is_empty());
    bytes
}

fn robustness(bytes: &[u8]) {
    for n in 0..bytes.len() {
        let _ = AnyAnim::parse(&bytes[..n]);
    }
    let mut x = 0x1234_5678u32;
    for _ in 0..4000 {
        let mut b = bytes.to_vec();
        for _ in 0..3 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let i = (x >> 8) as usize % b.len();
            b[i] = (x >> 24) as u8;
        }
        if let Ok(a) = AnyAnim::parse(&b) {
            let _ = a.to_json();
            let _ = a.to_bytes();
        }
    }
}

fn vis() -> AnyAnim {
    AnyAnim::Visibility(file(
        *b"BVA0",
        0x40,
        VisAnm {
            header: header(b'V', b"VA"),
            num_frame: 3,
            num_node: 5,
            dummy: 0,
            // frame 0: nodes 0,1 visible; frame 1: node 4; frame 2: all.
            vis_data: vec![0b11111_10000_00011],
        },
    ))
}

#[test]
fn visibility_layout() {
    let a = vis();
    let b = round_trip(&a);
    assert_eq!(&b[..4], b"BVA0");
    assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()), 0x54);
    assert_eq!(&b[0x14..0x18], b"VIS0");
    assert_eq!(&b[0x44..0x48], b"V\0AV");
    let AnyAnim::Visibility(f) = &a else {
        unreachable!()
    };
    let v = &f.anims[0];
    assert!(v.visible(0, 0) && v.visible(0, 1) && !v.visible(0, 2));
    assert!(v.visible(1, 4) && !v.visible(1, 0));
    assert!((0..5).all(|n| v.visible(2, n)));
    assert_eq!(f.dict.find("anim0"), Some(&0x30));
    robustness(&b);
}

fn texpat() -> AnyAnim {
    let dict = ResDict::new(vec![(
        name("mat0"),
        TexPatEntry {
            num_fv: 2,
            flag: 0,
            ratio_data_frame: 0x0400,
            offset: 0x38,
        },
    )])
    .unwrap();
    AnyAnim::TexPattern(file(
        *b"BTP0",
        0xA0,
        TexPatAnm {
            header: header(b'M', b"TP"),
            num_frame: 8,
            ofs_tex_name: 0x40,
            ofs_pltt_name: 0x60,
            dict,
            keys: vec![vec![
                TexPatKey {
                    idx_frame: 0,
                    id_tex: 0,
                    id_pltt: 0,
                },
                TexPatKey {
                    idx_frame: 4,
                    id_tex: 1,
                    id_pltt: 0,
                },
            ]],
            tex_names: vec![name("tex_a"), name("tex_b")],
            pltt_names: vec![name("pal")],
        },
    ))
}

#[test]
fn texture_pattern_keys() {
    let a = texpat();
    let b = round_trip(&a);
    let j = a.to_json();
    let frames = &j["animations"][0]["materials"][0]["frames"];
    assert_eq!(frames[3]["tex"], "tex_a");
    assert_eq!(frames[4]["tex"], "tex_b");
    assert_eq!(frames[7]["pltt"], "pal");
    robustness(&b);
}

fn matcolor() -> AnyAnim {
    let c = |v: u16| MatCElem {
        step: FrameStep::One,
        last_interp: 2,
        value: MatCValue::Const(v),
    };
    let elems = [
        MatCElem {
            step: FrameStep::One,
            last_interp: 2,
            value: MatCValue::Rgb {
                offset: 64,
                data: vec![0x001F, 0x7C00],
            },
        },
        c(0x2108),
        c(0),
        c(0),
        MatCElem {
            step: FrameStep::One,
            last_interp: 2,
            value: MatCValue::Alpha {
                offset: 68,
                data: vec![31, 16],
            },
        },
    ];
    let dict = ResDict::new(vec![(name("mat0"), MatCEntry([0; 5]))]).unwrap();
    let mut anim = MatCAnm {
        header: header(b'M', b"MA"),
        num_frame: 2,
        flag: 1,
        dict,
        elems: vec![elems],
    };
    // Entry words as the writer will produce them, so the re-parsed model compares equal.
    let bytes = AnyAnim::MatColor(file(*b"BMA0", 0x78, anim.clone()))
        .to_bytes()
        .unwrap();
    let AnyAnim::MatColor(f) = AnyAnim::parse(&bytes).unwrap() else {
        unreachable!()
    };
    anim.dict = f.anims[0].dict.clone();
    AnyAnim::MatColor(file(*b"BMA0", 0x78, anim))
}

#[test]
fn material_color_samples() {
    let a = matcolor();
    let b = round_trip(&a);
    let AnyAnim::MatColor(f) = &a else {
        unreachable!()
    };
    let e = &f.anims[0].elems[0];
    assert_eq!(e[0].sample(0, false), vec![31, 0, 0]);
    assert_eq!(e[0].sample(1, false), vec![0, 0, 31]);
    assert_eq!(e[1].sample(1, false), vec![8, 8, 8]);
    assert_eq!(e[4].sample(1, true), vec![16]);
    robustness(&b);
}

fn texsrt() -> AnyAnim {
    let c = |v: u32| SrtElem {
        step: FrameStep::One,
        fx16: false,
        last_interp: 2,
        value: SrtValue::Const(v),
    };
    let elems = [
        c(0x1000),
        c(0x1000),
        SrtElem {
            step: FrameStep::One,
            fx16: false,
            last_interp: 2,
            // cos:sin of 0 and 90 degrees.
            value: SrtValue::Rot {
                offset: 84,
                data: vec![0x1000_0000, 0x0000_1000],
            },
        },
        SrtElem {
            step: FrameStep::One,
            fx16: true,
            last_interp: 2,
            value: SrtValue::Fx16 {
                offset: 92,
                data: vec![0, 0x0800],
            },
        },
        c(0),
    ];
    let dict = ResDict::new(vec![(name("mat0"), TexSrtEntry([[0; 2]; 5]))]).unwrap();
    let mut anim = TexSrtAnm {
        header: header(b'M', b"TA"),
        num_frame: 2,
        flag: 0,
        tex_mtx_mode: 0,
        dict,
        elems: vec![elems],
    };
    let bytes = AnyAnim::TexSrt(file(*b"BTA0", 0x90, anim.clone()))
        .to_bytes()
        .unwrap();
    let AnyAnim::TexSrt(f) = AnyAnim::parse(&bytes).unwrap() else {
        unreachable!()
    };
    anim.dict = f.anims[0].dict.clone();
    AnyAnim::TexSrt(file(*b"BTA0", 0x90, anim))
}

#[test]
fn texture_srt_samples() {
    let a = texsrt();
    let b = round_trip(&a);
    let j = a.to_json();
    let m = &j["animations"][0]["materials"][0];
    assert!((m["rot"]["frames"][1]["deg"].as_f64().unwrap() - 90.0).abs() < 1e-9);
    assert_eq!(m["trans_s"]["frames"][1], 0.5);
    assert_eq!(m["scale_t"]["frames"][0], 1.0);
    robustness(&b);
}

fn joint() -> AnyAnim {
    let cs = ScaleTrack::Const {
        scale: 0x1000,
        inv: 0x1000,
    };
    let tag1 = NodeTag {
        flag: 1 << srt::NODE_SHIFT
            | srt::CONST_TY
            | srt::CONST_TZ
            | srt::CONST_R
            | srt::CONST_SX
            | srt::CONST_SY
            | srt::CONST_SZ,
        trans: Some([
            TransTrack::Anim {
                info: TrackInfo {
                    step: FrameStep::Two,
                    fx16: true,
                    last_interp: 4,
                },
                offset: 76,
                data: FxArray::Fx16(vec![0, 0x1000, 0x2000]),
            },
            TransTrack::Const(0x3000),
            TransTrack::Const(-0x1000),
        ]),
        rot: Some(RotTrack::Const(0x8000)),
        scale: Some([cs.clone(), cs.clone(), cs]),
    };
    AnyAnim::Joint(file(
        *b"BCA0",
        0x8C,
        JntAnm {
            header: header(b'J', b"CA"),
            num_frame: 5,
            flag: 0,
            ofs_rot3: 84,
            ofs_rot5: 92,
            ofs_tag: vec![24, 28],
            tags: vec![
                NodeTag {
                    flag: srt::IDENTITY,
                    trans: None,
                    rot: None,
                    scale: None,
                },
                tag1,
            ],
            // Pivot 8 (z), C = -B: rows (0 1 0), (-1 0 0), (0 0 1).
            rot3: vec![Rot3 {
                info: 8 | 0x20,
                a: 0,
                b: 0x1000,
            }],
            rot5: vec![],
            packed3: vec![],
            packed5: vec![],
        },
    ))
}

#[test]
fn joint_tracks_and_gltf() {
    let a = joint();
    let b = round_trip(&a);
    let AnyAnim::Joint(f) = &a else {
        unreachable!()
    };
    let an = &f.anims[0];
    let p = an.sample(1, 1);
    assert_eq!(p.trans, Some([0x0800, 0x3000, -0x1000]));
    assert_eq!(an.sample(1, 4).trans.unwrap()[0], 0x2000);
    assert_eq!(p.rot, Some([0, 0x1000, 0, -0x1000, 0, 0, 0, 0, 0x1000]));
    assert_eq!(an.sample(0, 0).scale, Some([0x1000; 3]));
    let (doc, st) = gltf::nsbca_to_gltf(f, &gltf::GltfOptions::default());
    assert_eq!(st.animations, 1);
    assert_eq!(st.channels, 6);
    assert_eq!(doc["nodes"].as_array().unwrap().len(), 2);
    robustness(&b);
}

#[test]
fn frame_counts_follow_the_step_rule() {
    use nds_g3d_anim::frame::data_count;
    // 30 frames, step 4: frames 0,4,…,28 then 29.
    let li = FrameStep::Four.documented_last_interp(30);
    assert_eq!(li, 28);
    assert_eq!(data_count(FrameStep::Four, li, 30).unwrap(), 9);
    assert!(data_count(FrameStep::Four, 30, 30).is_err());
}

#[test]
fn dictionary_tree_lookup() {
    let names = [
        "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta",
    ];
    let d = ResDict::new(
        names
            .iter()
            .enumerate()
            .map(|(i, n)| (name(n), i as u32))
            .collect(),
    )
    .unwrap();
    assert!(d.tree_is_canonical());
    for (i, n) in names.iter().enumerate() {
        assert_eq!(d.find(n), Some(&(i as u32)));
    }
    assert_eq!(d.find("iota"), None);
    assert!(ResDict::new(vec![(name("x"), 0u32), (name("x"), 1)]).is_err());
}

#[test]
fn rejects_bad_framing() {
    let mut b = vis().to_bytes().unwrap();
    assert!(nds_g3d_anim::Nsbca::parse(&b).is_err());
    b[0x44] = b'J';
    assert!(AnyAnim::parse(&b).is_err());
    let mut b = vis().to_bytes().unwrap();
    b[12] = 20; // headerSize
    assert!(AnyAnim::parse(&b).is_err());
    assert!(AnyAnim::parse(b"NCLR").is_err());
}

#[test]
fn packed_rotations_match_the_axis_forms() {
    use nds_g3d_anim::bca::{packed_euler_matrix, packed_pivot_matrix, sin_cos_index};
    assert_eq!(sin_cos_index(0), (0, 4096));
    assert_eq!(sin_cos_index(1024), (4096, 0));
    assert_eq!(packed_euler_matrix(0), [4096, 0, 0, 0, 4096, 0, 0, 0, 4096]);
    // x only: [1 0 0; 0 c s; 0 -s c]; quarter turn = angle index 1024 = field 256.
    assert_eq!(
        packed_euler_matrix(256),
        [4096, 0, 0, 0, 0, 4096, 0, -4096, 0]
    );
    // y only: [c 0 -s; 0 1 0; s 0 c].
    assert_eq!(
        packed_euler_matrix(256 << 10),
        [0, 0, -4096, 0, 4096, 0, 4096, 0, 0]
    );
    // z only: [c s 0; -s c 0; 0 0 1].
    assert_eq!(
        packed_euler_matrix(256 << 20),
        [0, 4096, 0, -4096, 0, 0, 0, 0, 4096]
    );
    // Pivot 8, A = sin(index 1024) = 1, B = 0, negate the last A: rows (1 0 0), (0 -1 0), (0 0 1).
    let w = 8 << 22 | 512 | 1 << 31;
    assert_eq!(
        packed_pivot_matrix(w),
        [4096, 0, 0, 0, -4096, 0, 0, 0, 4096]
    );
}
