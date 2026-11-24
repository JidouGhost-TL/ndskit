//! Pair a joint animation with its model: write the model's glTF (from `nds-g3d`) with
//! the animations added.
//!
//! Usage: `cargo run --example animate -- <model.nsbmd> <anim.nsbca> <out.glb>`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mdl = std::fs::read(&a[1]).unwrap();
    let anim = std::fs::read(&a[2]).unwrap();
    let file = nds_g3d::G3dFile::parse(&mdl).expect("model");
    let models = file.models().expect("model set");
    let model = &models.models[0];
    let glb = nds_g3d::gltf::export_file(&file, None, 0)
        .expect("model export")
        .glb;
    let bca = nds_g3d_anim::Nsbca::parse(&anim).expect("animation");
    let opts = nds_g3d_anim::gltf::GltfOptions::from_model(model);
    let (out, stats) = nds_g3d_anim::gltf::animate_model_glb(&glb, &bca, &opts).expect("merge");
    std::fs::write(&a[3], out).unwrap();
    println!("{stats:?}");
}
