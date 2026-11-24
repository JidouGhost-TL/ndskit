//! An image whose FNT, FAT and overlay tables are all zero-length (as on flash-cart boot
//! images) has no filesystem: it must parse as empty, not as malformed.

use nds_fs::FileSystem;

fn image_without_filesystem() -> Vec<u8> {
    let mut b = vec![0u8; 0x4000];
    b[..8].copy_from_slice(b"NOFSTEST");
    b[0x0C..0x10].copy_from_slice(b"NOFS");
    b[0x14] = 0; // 128 KiB capacity
    b[0x20..0x24].copy_from_slice(&0x200u32.to_le_bytes()); // arm9 rom offset
    b[0x24..0x28].copy_from_slice(&0x0200_0000u32.to_le_bytes());
    b[0x28..0x2C].copy_from_slice(&0x0200_0000u32.to_le_bytes());
    b[0x2C..0x30].copy_from_slice(&0x100u32.to_le_bytes());
    // FNT/FAT/overlay table pointers at 0x40..0x60 stay zero.
    let crc = nds_rom::header_crc16(&b);
    b[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    b
}

#[test]
fn zero_length_tables_parse_as_empty_filesystem() {
    let image = image_without_filesystem();
    let fs = FileSystem::parse(&image).expect("no-filesystem image parses");
    assert!(fs.files().is_empty());
    assert!(fs.dirs().is_empty());
    assert!(fs.arm9_overlays.is_empty() && fs.arm7_overlays.is_empty());
    assert!(fs.tree().is_empty());
}
