//! Nintendo DS cartridge filesystem ("NitroROM" format).
//!
//! Parses the three tables the cartridge header points at and joins them into one
//! file walk:
//!
//! * [`fat`]: the file allocation table, `[start, end)` ROM extents per file id;
//! * [`fnt`]: the file name table, a directory tree assigning names to file ids;
//! * [`overlay`]: the ARM9 and ARM7 overlay header tables, whose records reference
//!   FAT file ids.
//!
//! Every file id in the FAT is reported by [`FileSystem::files`] as named (reached
//! through the FNT), an overlay, or unreferenced. Extents are bounds-checked against
//! the image when parsing; malformed input is an error, never a panic.
//!
//! [`repack::Repacker`] writes (possibly modified) files back into an image; an
//! unmodified repack is byte-identical to its input.
//!
//! Sources (official Nintendo material only; structure-level citations are in each
//! module): NitroSDK technical note "NitroROM File System Specifications"
//! (NTR-06-0037-002-A1, released 2006-02-02); NitroSDK 3.0 headers
//! `include/nitro/card/rom.h`, `include/nitro/fs/archive.h`,
//! `include/nitro/fs/overlay.h`; NitroSDK 3.0 `makerom` tool reference (alignment and
//! padding rules used by repack).
//!
//! Decompression is deliberately out of scope: see [`Decompressor`] for the hook.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

pub mod catalog;
pub mod fat;
pub mod fnt;
pub mod overlay;
pub mod repack;

use alloc::borrow::Cow;
#[cfg(feature = "std")]
use std::collections::HashMap;
#[cfg(not(feature = "std"))]
use alloc::collections::BTreeMap as HashMap;
use core::fmt;
#[cfg(feature = "std")]
use std::path::{Path, PathBuf};

use nds_rom::{Header, HeaderError, Table};

pub use fat::{Fat, FatEntry};
pub use fnt::{Fnt, FntDir, FntEntry, FntEntryKind, NamedDir, ROOT_DIR_ID};
pub use overlay::{OverlayEntry, Processor};
pub use repack::{RepackOutput, Repacker};

/// Filesystem parse, lookup, extraction or repack failure.
#[derive(Debug)]
pub enum FsError {
    /// The cartridge header could not be parsed.
    Header(HeaderError),
    /// A header-declared table does not lie inside the image.
    TableOutOfBounds {
        table: &'static str,
        offset: u32,
        size: u32,
        image_len: usize,
    },
    /// A table's contents are inconsistent.
    Malformed { table: &'static str, reason: String },
    /// A FAT extent is reversed or runs past the image.
    FileOutOfBounds {
        id: u16,
        start: u32,
        end: u32,
        image_len: usize,
    },
    /// No FAT entry with this id.
    NoSuchFile(u32),
    /// No file or directory at this path.
    NoSuchPath(String),
    /// A stored name is not safe to use as a host path component.
    UnsafeName(String),
    /// Data needs decompression and no decompressor handled it.
    Decompress(String),
    /// The requested repack cannot be laid out under the documented policy.
    Repack(String),
    /// A low-level read failed.
    Read(formatkit_core::Error),
    /// Host I/O failed while extracting.
    #[cfg(feature = "std")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl FsError {
    pub(crate) fn malformed(table: &'static str, reason: impl Into<String>) -> Self {
        Self::Malformed {
            table,
            reason: reason.into(),
        }
    }
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Header(e) => write!(f, "{e}"),
            Self::TableOutOfBounds {
                table,
                offset,
                size,
                image_len,
            } => write!(
                f,
                "{table} at 0x{offset:X} (+0x{size:X}) runs past the {image_len}-byte image"
            ),
            Self::Malformed { table, reason } => write!(f, "malformed {table}: {reason}"),
            Self::FileOutOfBounds {
                id,
                start,
                end,
                image_len,
            } => write!(
                f,
                "file {id}: extent 0x{start:X}..0x{end:X} is invalid for a {image_len}-byte image"
            ),
            Self::NoSuchFile(id) => write!(f, "no file with id {id}"),
            Self::NoSuchPath(p) => write!(f, "no such path: {p}"),
            Self::UnsafeName(p) => write!(f, "name is unsafe as a host path: {p:?}"),
            Self::Decompress(m) => write!(f, "decompression: {m}"),
            Self::Repack(m) => write!(f, "repack: {m}"),
            Self::Read(e) => write!(f, "read failed: {e}"),
            #[cfg(feature = "std")]
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl core::error::Error for FsError {}

impl From<HeaderError> for FsError {
    fn from(e: HeaderError) -> Self {
        Self::Header(e)
    }
}

impl From<formatkit_core::Error> for FsError {
    fn from(e: formatkit_core::Error) -> Self {
        Self::Read(e)
    }
}

/// How a FAT file id is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// Named by the FNT.
    Named,
    /// Referenced by record `index` of an overlay table.
    Overlay { processor: Processor, index: usize },
    /// Neither named nor an overlay (includes `{0, 0}` unused ids).
    Unreferenced,
}

/// One FAT file id joined with its name or overlay reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub id: u16,
    /// Full FNT path (`/dir/name`) for named files.
    pub path: Option<String>,
    /// ROM offset of the first byte.
    pub start: u32,
    /// ROM offset one past the last byte.
    pub end: u32,
    pub kind: FileKind,
}

impl FileInfo {
    pub fn len(&self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_overlay(&self) -> bool {
        matches!(self.kind, FileKind::Overlay { .. })
    }

    /// Path for display: the FNT path, or a synthetic `<overlay9 #3>` / `<file 12>`.
    pub fn display_path(&self) -> String {
        match (&self.path, self.kind) {
            (Some(p), _) => p.clone(),
            (None, FileKind::Overlay { processor, index }) => {
                format!("<overlay{} #{index}>", &processor.label()[3..])
            }
            (None, _) => format!("<file {}>", self.id),
        }
    }
}

/// One line of the depth-first name tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    /// Depth below the root (children of the root are 1).
    pub depth: usize,
    pub name: String,
    pub kind: TreeNodeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeNodeKind {
    Dir(u16),
    File(u16),
}

/// The parsed, cross-validated filesystem of one cartridge image.
#[derive(Debug, Clone)]
pub struct FileSystem {
    pub header: Header,
    pub fat: Fat,
    pub fnt: Fnt,
    pub arm9_overlays: Vec<OverlayEntry>,
    pub arm7_overlays: Vec<OverlayEntry>,
    dirs: Vec<NamedDir>,
    files: Vec<FileInfo>,
    by_path: HashMap<String, u16>,
}

fn table_slice<'a>(image: &'a [u8], name: &'static str, t: Table) -> Result<&'a [u8], FsError> {
    formatkit_core::bytes_at(image, t.offset as usize, t.size as usize).map_err(|_| {
        FsError::TableOutOfBounds {
            table: name,
            offset: t.offset,
            size: t.size,
            image_len: image.len(),
        }
    })
}

impl FileSystem {
    /// Parse the header, FAT, FNT and both overlay tables of `image`.
    pub fn parse(image: &[u8]) -> Result<Self, FsError> {
        let header = Header::parse(image)?;
        let fat = Fat::parse(
            table_slice(image, "FAT", header.file_allocation_table)?,
            image.len(),
        )?;
        // A zero-length FNT means the image has no named filesystem (e.g. flash-cart boot
        // images whose FNT/FAT/overlay tables are all zero): parse it as an empty tree.
        let (fnt, tree) = if header.file_name_table.size == 0 {
            (
                Fnt { dirs: Vec::new() },
                fnt::ResolvedTree {
                    files: Vec::new(),
                    dirs: Vec::new(),
                },
            )
        } else {
            let fnt = Fnt::parse(table_slice(image, "FNT", header.file_name_table)?)?;
            let tree = fnt.resolve()?;
            (fnt, tree)
        };
        let arm9_overlays = overlay::parse_table(table_slice(
            image,
            "ARM9 overlay table",
            header.arm9_overlays,
        )?)?;
        let arm7_overlays = overlay::parse_table(table_slice(
            image,
            "ARM7 overlay table",
            header.arm7_overlays,
        )?)?;

        let mut files: Vec<FileInfo> = fat
            .entries
            .iter()
            .enumerate()
            .map(|(id, e)| FileInfo {
                id: id as u16,
                path: None,
                start: e.start,
                end: e.end,
                kind: FileKind::Unreferenced,
            })
            .collect();
        #[cfg(feature = "std")]
        let mut by_path = HashMap::with_capacity(tree.files.len());
        #[cfg(not(feature = "std"))]
        let mut by_path = HashMap::new();
        for named in tree.files {
            let Some(info) = files.get_mut(named.file_id as usize) else {
                return Err(FsError::malformed(
                    "FNT",
                    format!(
                        "{} names file id {} but the FAT has {} entries",
                        named.path,
                        named.file_id,
                        fat.len()
                    ),
                ));
            };
            info.kind = FileKind::Named;
            by_path.insert(named.path.clone(), named.file_id);
            info.path = Some(named.path);
        }
        for (processor, table) in [
            (Processor::Arm9, &arm9_overlays),
            (Processor::Arm7, &arm7_overlays),
        ] {
            for (index, ov) in table.iter().enumerate() {
                let Some(info) = files.get_mut(ov.file_id as usize) else {
                    return Err(FsError::malformed(
                        "overlay table",
                        format!(
                            "{} overlay {index} references file id {} but the FAT has {} entries",
                            processor.label(),
                            ov.file_id,
                            fat.len()
                        ),
                    ));
                };
                if info.kind != FileKind::Unreferenced {
                    return Err(FsError::malformed(
                        "overlay table",
                        format!(
                            "{} overlay {index} file id {} is already {}",
                            processor.label(),
                            ov.file_id,
                            info.display_path()
                        ),
                    ));
                }
                info.kind = FileKind::Overlay { processor, index };
            }
        }
        Ok(Self {
            header,
            fat,
            fnt,
            arm9_overlays,
            arm7_overlays,
            dirs: tree.dirs,
            files,
            by_path,
        })
    }

    /// A file system with no files and no overlays over `header`: for images whose
    /// header points at tables that do not parse (erased flash, stale tool templates),
    /// so tools that walk the image can still treat its static modules and banner.
    pub fn without_tables(header: Header) -> Self {
        Self {
            header,
            fat: Fat {
                entries: Vec::new(),
            },
            fnt: Fnt { dirs: Vec::new() },
            arm9_overlays: Vec::new(),
            arm7_overlays: Vec::new(),
            dirs: Vec::new(),
            files: Vec::new(),
            by_path: HashMap::new(),
        }
    }

    /// Every FAT file id, in id order.
    pub fn files(&self) -> &[FileInfo] {
        &self.files
    }

    pub fn file(&self, id: u16) -> Option<&FileInfo> {
        self.files.get(id as usize)
    }

    /// Every directory, indexed by `dir_id - 0xF000`.
    pub fn dirs(&self) -> &[NamedDir] {
        &self.dirs
    }

    /// Look a file up by its FNT path (case-sensitive; leading `/` optional).
    pub fn lookup(&self, path: &str) -> Option<&FileInfo> {
        let key = normalize(path);
        self.by_path.get(key.as_ref()).and_then(|&id| self.file(id))
    }

    /// The overlay table for `processor`.
    pub fn overlays(&self, processor: Processor) -> &[OverlayEntry] {
        match processor {
            Processor::Arm9 => &self.arm9_overlays,
            Processor::Arm7 => &self.arm7_overlays,
        }
    }

    /// The overlay record that references `file`, if it is an overlay.
    pub fn overlay_of(&self, file: &FileInfo) -> Option<&OverlayEntry> {
        match file.kind {
            FileKind::Overlay { processor, index } => self.overlays(processor).get(index),
            _ => None,
        }
    }

    /// Stored bytes of file `id` (as on the cartridge, never decompressed).
    pub fn data<'a>(&self, image: &'a [u8], id: u16) -> Result<&'a [u8], FsError> {
        let info = self.file(id).ok_or(FsError::NoSuchFile(id.into()))?;
        image
            .get(info.start as usize..info.end as usize)
            .ok_or(FsError::FileOutOfBounds {
                id,
                start: info.start,
                end: info.end,
                image_len: image.len(),
            })
    }

    /// Stored bytes of the file at `path`.
    pub fn data_by_path<'a>(&self, image: &'a [u8], path: &str) -> Result<&'a [u8], FsError> {
        let info = self
            .lookup(path)
            .ok_or_else(|| FsError::NoSuchPath(path.to_string()))?;
        self.data(image, info.id)
    }

    /// File bytes with transparent decompression: the plug-in point for codecs.
    ///
    /// Overlays whose record sets [`overlay::OVERLAY_FLAG_COMPRESSED`] are passed to
    /// [`Decompressor::decompress_overlay`]; every other file is offered to
    /// [`Decompressor::decompress_file`], which may leave it as stored.
    pub fn decoded<'a>(
        &self,
        image: &'a [u8],
        id: u16,
        codec: &dyn Decompressor,
    ) -> Result<Cow<'a, [u8]>, FsError> {
        let stored = self.data(image, id)?;
        let info = &self.files[id as usize];
        if let Some(ov) = self.overlay_of(info) {
            if ov.is_compressed() {
                return codec.decompress_overlay(ov, stored).map(Cow::Owned);
            }
        }
        match codec.decompress_file(info, stored) {
            Some(result) => result.map(Cow::Owned),
            None => Ok(Cow::Borrowed(stored)),
        }
    }

    /// The name tree, depth-first in stored order (directories before their contents).
    pub fn tree(&self) -> Vec<TreeNode> {
        let mut out = Vec::new();
        // Explicit stack of (dir index, next entry index, depth); depth ≤ 4096.
        let mut stack = vec![(0usize, 0usize, 1usize)];
        let mut next_ids: Vec<usize> = self
            .fnt
            .dirs
            .iter()
            .map(|d| d.first_file_id as usize)
            .collect();
        while let Some((di, ei, depth)) = stack.pop() {
            let Some(entry) = self.fnt.dirs.get(di).and_then(|d| d.entries.get(ei)) else {
                continue;
            };
            stack.push((di, ei + 1, depth));
            match entry.kind {
                FntEntryKind::File => {
                    out.push(TreeNode {
                        depth,
                        name: entry.name_str(),
                        kind: TreeNodeKind::File(next_ids[di] as u16),
                    });
                    next_ids[di] += 1;
                }
                FntEntryKind::Directory(child) => {
                    out.push(TreeNode {
                        depth,
                        name: entry.name_str(),
                        kind: TreeNodeKind::Dir(child),
                    });
                    // Validated by `Fnt::resolve`: in range and referenced once.
                    stack.push(((child - ROOT_DIR_ID) as usize, 0, depth + 1));
                }
            }
        }
        out
    }

    /// Where [`FileSystem::extract`] writes file `info`, relative to the output root.
    ///
    /// Named files go under `files/<fnt path>`, overlays under
    /// `overlay9/overlay9_NNNN.bin` / `overlay7/overlay7_NNNN.bin` (by table index),
    /// and unreferenced ids under `unreferenced/file_NNNNN.bin`. Every FNT path
    /// component is checked with [`safe_component`].
    #[cfg(feature = "std")]
    pub fn extract_path(&self, info: &FileInfo) -> Result<PathBuf, FsError> {
        Ok(match (&info.path, info.kind) {
            (Some(p), _) => {
                let mut out = PathBuf::from("files");
                for part in p.split('/').filter(|s| !s.is_empty()) {
                    out.push(safe_component(part, p)?);
                }
                out
            }
            (None, FileKind::Overlay { processor, index }) => {
                let tag = format!("overlay{}", &processor.label()[3..]);
                PathBuf::from(&tag).join(format!("{tag}_{index:04}.bin"))
            }
            (None, _) => PathBuf::from("unreferenced").join(format!("file_{:05}.bin", info.id)),
        })
    }

    /// Extract every file (skipping `{0, 0}` unused ids) under `out_dir`, using the
    /// layout of [`FileSystem::extract_path`]. Returns the number of files written.
    #[cfg(feature = "std")]
    pub fn extract(&self, image: &[u8], out_dir: &Path) -> Result<usize, FsError> {
        let mut written = 0;
        for info in &self.files {
            if info.kind == FileKind::Unreferenced && info.start == 0 && info.end == 0 {
                continue;
            }
            let rel = self.extract_path(info)?;
            write_file(&out_dir.join(rel), self.data(image, info.id)?)?;
            written += 1;
        }
        Ok(written)
    }

    /// Extract one file, or one directory subtree, at FNT `path` into `out_dir`.
    ///
    /// The selected file or directory lands directly in `out_dir` under its own name
    /// (a directory keeps its inner structure). Returns the number of files written.
    #[cfg(feature = "std")]
    pub fn extract_subtree(
        &self,
        image: &[u8],
        path: &str,
        out_dir: &Path,
    ) -> Result<usize, FsError> {
        let key = normalize(path);
        // "" selects the root; "/a/b" a file or directory.
        let key = key.trim_end_matches('/');
        let base = key.rsplit_once('/').map(|(b, _)| b).unwrap_or("");
        let prefix = format!("{key}/");
        let mut written = 0;
        for info in &self.files {
            let Some(p) = &info.path else { continue };
            if p != key && !p.starts_with(&prefix) {
                continue;
            }
            let rel = &p[base.len()..];
            let mut dest = out_dir.to_path_buf();
            for part in rel.split('/').filter(|s| !s.is_empty()) {
                dest.push(safe_component(part, p)?);
            }
            write_file(&dest, self.data(image, info.id)?)?;
            written += 1;
        }
        let is_dir = key.is_empty() || self.dirs.iter().any(|d| d.path == key);
        if written == 0 && !is_dir {
            return Err(FsError::NoSuchPath(path.to_string()));
        }
        Ok(written)
    }
}

fn normalize(path: &str) -> Cow<'_, str> {
    if path.starts_with('/') {
        Cow::Borrowed(path)
    } else {
        Cow::Owned(format!("/{path}"))
    }
}

/// Accept `name` as one host path component, or fail with [`FsError::UnsafeName`].
///
/// Rejects empty, `.`/`..`, separators, NUL, other control bytes, non-ASCII, and the
/// characters the NitroROM spec itself forbids in entry names (`\ / : ; * ? " < > |`).
pub fn safe_component<'n>(name: &'n str, full: &str) -> Result<&'n str, FsError> {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name
            .chars()
            .any(|c| !(' '..='~').contains(&c) || "\\/:;*?\"<>|".contains(c));
    if bad {
        Err(FsError::UnsafeName(full.to_string()))
    } else {
        Ok(name)
    }
}

#[cfg(feature = "std")]
fn write_file(dest: &Path, data: &[u8]) -> Result<(), FsError> {
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| FsError::Io { path, source }
    };
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    std::fs::write(dest, data).map_err(io(dest))
}

/// Plug-in point for transparent decompression (codecs land in a separate crate).
///
/// [`FileSystem::decoded`] routes compressed overlays (OVT flag 0x01, images produced
/// by the SDK's `compstatic` tool) to [`Decompressor::decompress_overlay`] and
/// offers every other file to [`Decompressor::decompress_file`], where a codec may
/// recognise a compressed payload by content.
pub trait Decompressor {
    /// Expand an overlay image whose record is flagged compressed. `entry.ram_size`
    /// is the expected expanded size.
    fn decompress_overlay(&self, entry: &OverlayEntry, stored: &[u8]) -> Result<Vec<u8>, FsError>;

    /// Optionally expand a plain file; `None` leaves it as stored.
    fn decompress_file(
        &self,
        _file: &FileInfo,
        _stored: &[u8],
    ) -> Option<Result<Vec<u8>, FsError>> {
        None
    }
}

/// The default [`Decompressor`]: leaves files as stored and refuses compressed
/// overlays (no codec is linked yet).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoDecompression;

impl Decompressor for NoDecompression {
    fn decompress_overlay(&self, entry: &OverlayEntry, _stored: &[u8]) -> Result<Vec<u8>, FsError> {
        Err(FsError::Decompress(format!(
            "overlay {} (file {}) is compressed and no decompressor is configured",
            entry.id, entry.file_id
        )))
    }
}
