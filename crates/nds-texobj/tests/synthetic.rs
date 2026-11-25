//! A hand-built texture object inside a container: parse, write, identities.

use nds_texobj::{Container, Form, Member, TexFile, TextureObject};

#[test]
fn object_in_container() {
    let o = TextureObject {
        format: 3,
        s_size: 0,
        t_size: 1,
        // 8 wide at 4 bits: 4-byte rows; 8 of the 16 rows the size code allows.
        texels: vec![0x11; 32],
        palette: Some(vec![0; 32]),
        palette2: None,
    };
    let b = o.to_bytes();
    assert_eq!(TextureObject::parse(&b).unwrap(), o);
    assert_eq!(o.rows(), 8);
    let c = Container {
        name: b"TexturePack".to_vec(),
        form: Form::Table,
        members: vec![Member::Object(o), Member::Raw(vec![1, 2, 3])],
        tail: 0,
    };
    let d = c.to_bytes();
    let t = TexFile::parse(&d).unwrap();
    assert_eq!(t.to_bytes(), d);
    assert_eq!(t.objects().len(), 1);
    let mut bad = d.clone();
    bad.push(1);
    assert!(TexFile::parse(&bad).is_err());
}
