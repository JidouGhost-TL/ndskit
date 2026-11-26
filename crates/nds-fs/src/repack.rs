//! Write (possibly modified) files back into a cartridge image.
//!
//! The original image is the template: the header, static modules, banner, the
//! name table, every inter-block gap (the ARM9 footer area, alignment padding, a TWL
//! region) and the tail fill are carried over untouched. Files, the FAT, and both
//! overlay tables are then written from the [`Repacker`]'s file set. Each file is
//! written at its FAT extent, so an unmodified repack reproduces the input byte for
//! byte, including allocation order, alignment and padding.
//!
//! # Layout policy for modified files
//!
//! 1. **In place when it fits.** A file's *slot* runs from its FAT start to the start
//!    of the next allocated block (any other file or system block), counting only the
//!    run of padding bytes after its current end (unknown non-padding data in a gap is
//!    never overwritten). The last block's slot extends to the declared cartridge
//!    capacity. A replacement no longer than its slot is written at the same start;
//!    a shrunk file's freed tail is filled with the padding byte that followed it.
//! 2. **Otherwise relocated to the end.** Files that do not fit, files whose extent is
//!    shared with another FAT entry (copy-on-write), and previously empty `{0, 0}`
//!    ids are appended after the last allocated byte, in file-id order, each aligned
//!    to 512 bytes (makerom's default `AlignAll`, NitroSDK 3.0 makerom reference),
//!    with alignment gaps and the vacated old extent filled with the image's file-area
//!    padding byte. No other file moves.
//! 3. **Header upkeep.** The FAT and overlay tables are rewritten in place (their
//!    sizes never change). The "application final ROM offset" (header 0x080) grows to
//!    cover appended data, and the header CRC-16 is recomputed only when header bytes
//!    changed. The image length is kept, or grown when appended data runs past it.
//! 4. **Refusals.** Exceeding the header's declared capacity, and relocation in a
//!    TWL-enhanced image (unit code bit 1, whose extra regions this crate does not yet
//!    model), are errors rather than silent corruption.
//!
//! Padding bytes are inferred from the image: the file-area padding is the first byte
//! of the first gap between two files (`Padding`, makerom reference); the tail fill
//! is the last image byte past the used area (`RomFootPadding`). With no evidence the
//! makerom default `Padding` of 0x00 is used.
#[allow(unused_imports)]
use crate::prelude::*;

use alloc::collections::BTreeMap;

use crate::fat::FatEntry;
use crate::overlay::{self, OverlayEntry, Processor};
use crate::{FileSystem, FsError};

/// Alignment for relocated files: makerom's default `AlignAll` (512).
pub const RELOCATION_ALIGN: usize = 512;
/// Banner size used to reserve the banner block (`BannerFile`, version 1, 2112 bytes,
/// NitroROM File System Specifications section 1(g)).
const BANNER_V1_LEN: u32 = 0x840;

/// A rebuilt image and a summary of what moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepackOutput {
    pub image: Vec<u8>,
    /// Replaced files written at their original start.
    pub in_place: Vec<u16>,
    /// Replaced files appended at a new offset.
    pub relocated: Vec<u16>,
}

/// Collects replacement files (and overlay-record edits) for one image.
#[derive(Debug, Clone)]
pub struct Repacker<'a> {
    image: &'a [u8],
    fs: FileSystem,
    files: BTreeMap<u16, Vec<u8>>,
    arm9_overlays: Vec<OverlayEntry>,
    arm7_overlays: Vec<OverlayEntry>,
}

impl<'a> Repacker<'a> {
    /// Parse `image` as the template.
    pub fn new(image: &'a [u8]) -> Result<Self, FsError> {
        let fs = FileSystem::parse(image)?;
        Ok(Self {
            image,
            arm9_overlays: fs.arm9_overlays.clone(),
            arm7_overlays: fs.arm7_overlays.clone(),
            fs,
            files: BTreeMap::new(),
        })
    }

    pub fn filesystem(&self) -> &FileSystem {
        &self.fs
    }

    /// Supply the content of file `id`.
    ///
    /// For an overlay whose record is flagged compressed, the caller owns the record:
    /// update it through [`Repacker::overlay_mut`] (size, flag) to match `data`.
    pub fn replace(&mut self, id: u16, data: Vec<u8>) -> Result<(), FsError> {
        if self.fs.file(id).is_none() {
            return Err(FsError::NoSuchFile(id.into()));
        }
        if u32::try_from(data.len()).is_err() {
            return Err(FsError::Repack(format!("file {id} exceeds 4 GiB")));
        }
        self.files.insert(id, data);
        Ok(())
    }

    /// Supply the content of the file at FNT `path`.
    pub fn replace_path(&mut self, path: &str, data: Vec<u8>) -> Result<(), FsError> {
        let id = self
            .fs
            .lookup(path)
            .ok_or_else(|| FsError::NoSuchPath(path.to_string()))?
            .id;
        self.replace(id, data)
    }

    /// Edit overlay-table record `index` for `processor`.
    pub fn overlay_mut(&mut self, processor: Processor, index: usize) -> Option<&mut OverlayEntry> {
        match processor {
            Processor::Arm9 => self.arm9_overlays.get_mut(index),
            Processor::Arm7 => self.arm7_overlays.get_mut(index),
        }
    }

    /// Build the image under the module's layout policy.
    pub fn build(&self) -> Result<RepackOutput, FsError> {
        let image = self.image;
        let header = &self.fs.header;
        let mut out = image.to_vec();

        // Every allocated block, by original extent.
        let mut blocks: Vec<(u32, u32)> = Vec::new();
        let header_end = header.header_size.clamp(nds_rom::HEADER_LEN as u32, 0x4000);
        blocks.push((0, header_end));
        for t in [
            header.file_name_table,
            header.file_allocation_table,
            header.arm9_overlays,
            header.arm7_overlays,
        ] {
            if t.size > 0 {
                blocks.push((t.offset, t.offset.saturating_add(t.size)));
            }
        }
        for b in [header.arm9, header.arm7] {
            if b.size > 0 {
                blocks.push((b.rom_offset, b.rom_offset.saturating_add(b.size)));
            }
        }
        if header.banner_offset != 0 {
            blocks.push((
                header.banner_offset,
                header.banner_offset.saturating_add(BANNER_V1_LEN),
            ));
        }
        let mut files_sorted: Vec<(u32, u32, u16)> = self
            .fs
            .fat
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.is_empty())
            .map(|(id, e)| (e.start, e.end, id as u16))
            .collect();
        files_sorted.sort_unstable();
        blocks.extend(files_sorted.iter().map(|&(s, e, _)| (s, e)));
        blocks.sort_unstable();

        let used_end = blocks
            .iter()
            .map(|b| b.1)
            .max()
            .unwrap_or(0)
            .max(header.total_used_rom_size) as usize;
        let tail_pad = (image.len() > used_end).then(|| image[image.len() - 1]);
        let gap_pad = files_sorted
            .windows(2)
            .find(|w| w[1].0 > w[0].1)
            .and_then(|w| image.get(w[0].1 as usize).copied());
        let file_pad = gap_pad.or(tail_pad).unwrap_or(0);
        let tail_pad = tail_pad.unwrap_or(file_pad);
        let capacity = header
            .capacity_bytes()
            .unwrap_or(u64::from(u32::MAX))
            .min(u64::from(u32::MAX)) as usize;
        let limit = capacity.max(image.len());

        // Extents shared (overlapping) between two FAT entries.
        let mut shared = vec![false; self.fs.fat.len()];
        let mut reach: Option<(u32, u16)> = None;
        for &(s, e, id) in &files_sorted {
            if let Some((r_end, r_id)) = reach {
                if s < r_end {
                    shared[id as usize] = true;
                    shared[r_id as usize] = true;
                }
            }
            if reach.is_none_or(|(r_end, _)| e > r_end) {
                reach = Some((e, id));
            }
        }

        let mut fat = self.fs.fat.clone();
        let mut in_place = Vec::new();
        let mut relocated = Vec::new();
        for (&id, data) in &self.files {
            let orig: FatEntry = fat.entries[id as usize];
            let (start, end) = (orig.start as usize, orig.end as usize);
            if image.get(start..end) == Some(data.as_slice()) {
                continue;
            }
            if orig.is_empty() || shared[id as usize] {
                relocated.push(id);
                continue;
            }
            // Slot: to the next block start, or the capacity for the last block.
            let next = blocks
                .iter()
                .map(|b| b.0 as usize)
                .find(|&s| s > start)
                .unwrap_or(limit);
            let pad = if next == limit { tail_pad } else { file_pad };
            let in_image = next.min(image.len());
            let run = image
                .get(end..in_image)
                .map(|g| g.iter().take_while(|&&b| b == pad).count())
                .unwrap_or(0);
            let usable = if end + run >= image.len() && next > image.len() {
                next // the padding run reaches the image end; past it is free
            } else {
                end + run
            };
            if start + data.len() <= usable {
                let new_end = start + data.len();
                if new_end > out.len() {
                    out.resize(new_end, tail_pad);
                }
                out[start..new_end].copy_from_slice(data);
                if new_end < end {
                    out[new_end..end].fill(pad);
                }
                fat.entries[id as usize].end = new_end as u32;
                in_place.push(id);
            } else {
                relocated.push(id);
            }
        }

        let mut new_used_end = fat
            .entries
            .iter()
            .map(|e| e.end as usize)
            .max()
            .unwrap_or(0)
            .max(used_end);
        if !relocated.is_empty() && header.unit_code & 0x02 != 0 {
            return Err(FsError::Repack(
                "relocating files in a TWL-enhanced image is not supported".into(),
            ));
        }
        for &id in &relocated {
            let data = &self.files[&id];
            let orig = fat.entries[id as usize];
            let new_start = formatkit_core::checked_align_up(new_used_end, RELOCATION_ALIGN)
                .ok_or_else(|| FsError::Repack("offset overflow".into()))?;
            let new_end = new_start + data.len();
            if new_end > limit {
                return Err(FsError::Repack(format!(
                    "file {id} ({} bytes) does not fit: would end at 0x{new_end:X}, \
                     capacity is 0x{limit:X}",
                    data.len()
                )));
            }
            if new_end > out.len() {
                out.resize(new_end, tail_pad);
            }
            out[new_used_end..new_start].fill(file_pad);
            out[new_start..new_end].copy_from_slice(data);
            if !orig.is_empty() && !shared[id as usize] {
                out[orig.start as usize..orig.end as usize].fill(file_pad);
            }
            fat.entries[id as usize] = FatEntry {
                start: new_start as u32,
                end: new_end as u32,
            };
            new_used_end = new_end;
        }

        write_at(
            &mut out,
            header.file_allocation_table.offset,
            &fat.to_bytes(),
        )?;
        write_at(
            &mut out,
            header.arm9_overlays.offset,
            &overlay::table_to_bytes(&self.arm9_overlays)?,
        )?;
        write_at(
            &mut out,
            header.arm7_overlays.offset,
            &overlay::table_to_bytes(&self.arm7_overlays)?,
        )?;
        if new_used_end > header.total_used_rom_size as usize {
            write_at(
                &mut out,
                nds_rom::TOTAL_USED_ROM_SIZE_OFFSET as u32,
                &(new_used_end as u32).to_le_bytes(),
            )?;
        }
        let crc_at = nds_rom::HEADER_CRC_OFFSET;
        if out[..crc_at] != image[..crc_at] {
            let crc = nds_rom::header_crc16(&out);
            out[crc_at..crc_at + 2].copy_from_slice(&crc.to_le_bytes());
        }
        Ok(RepackOutput {
            image: out,
            in_place,
            relocated,
        })
    }
}

fn write_at(out: &mut [u8], offset: u32, bytes: &[u8]) -> Result<(), FsError> {
    formatkit_core::bytes_at_mut(out, offset as usize, bytes.len())?.copy_from_slice(bytes);
    Ok(())
}
