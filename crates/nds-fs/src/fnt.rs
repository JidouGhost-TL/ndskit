//! File name table (FNT): the directory tree that maps names to file ids.
//!
//! Source: NitroSDK technical note "NitroROM File System Specifications"
//! (NTR-06-0037-002-A1, released 2006-02-02), section 1(c): the directory table
//! (`ROM_FNTDir { u32 entry_start; u16 entry_file_id; u16 parent_id; }`) followed by
//! the entry name table (`ROM_FNTStrFile` / `ROM_FNTStrDir`). Cross-referenced with
//! NitroSDK 3.0 `include/nitro/fs/archive.h` `FSArchiveFNT { u32 start; u16 index;
//! u16 parent; }`.
//!
//! * The directory table is an array indexed by `dir_id - 0xF000`; element 0 is the
//!   root, whose `parent_id` holds the number of directories instead of a parent.
//! * `entry_start` is an offset from the start of the FNT to that directory's run of
//!   entries. Each entry is a control byte (bit 7 = directory, bits 0-6 = name length)
//!   followed by the name; directory entries add a little-endian `u16` directory id. A
//!   zero control byte terminates the run.
//! * File entries in one directory take consecutive file ids starting at
//!   `entry_file_id`; subdirectory entries do not consume ids.
//!
//! The spec limits the tree to 4,096 directories and 61,440 files.
#[allow(unused_imports)]
use crate::prelude::*;

use alloc::collections::VecDeque;

use crate::fat::MAX_FILES;
use crate::FsError;
use formatkit_core::{u16_at, u32_at, u8_at};

/// Directory id of the root; directory ids are `ROOT_DIR_ID + index`.
pub const ROOT_DIR_ID: u16 = 0xF000;
/// Spec maximum number of directories (0xF000..=0xFFFF).
pub const MAX_DIRS: usize = 0x1000;
/// Bytes per directory-table record.
pub const DIR_RECORD_LEN: usize = 8;
/// Control-byte bit marking a directory entry.
const DIR_FLAG: u8 = 0x80;
/// Longest name the 7-bit length field can express.
pub const MAX_NAME_LEN: usize = 0x7F;

/// What an entry in a directory's run names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FntEntryKind {
    /// A file; its id is implied by position (see [`FntDir::first_file_id`]).
    File,
    /// A subdirectory with this directory id (0xF001..).
    Directory(u16),
}

/// One name in a directory's run, in stored order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FntEntry {
    /// Raw name bytes (the spec allows ASCII 0x20-0x7E minus `\ / : ; * ? " < > |`).
    pub name: Vec<u8>,
    pub kind: FntEntryKind,
}

impl FntEntry {
    /// The name as text (non-ASCII bytes become U+FFFD).
    pub fn name_str(&self) -> String {
        String::from_utf8_lossy(&self.name).into_owned()
    }
}

/// One directory-table record plus its decoded run of entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FntDir {
    /// Stored `entry_start` (offset of the run from the FNT start).
    pub entry_start: u32,
    /// `entry_file_id`: file id of the first file entry in the run.
    pub first_file_id: u16,
    /// `parent_id`; for the root this is the directory count.
    pub parent: u16,
    pub entries: Vec<FntEntry>,
}

/// The parsed FNT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fnt {
    pub dirs: Vec<FntDir>,
}

/// A file resolved through the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedFile {
    pub file_id: u16,
    /// Directory id of the containing directory.
    pub dir_id: u16,
    /// Full path from the root, `/`-separated, starting with `/`.
    pub path: String,
}

/// A directory resolved through the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedDir {
    pub dir_id: u16,
    /// Parent directory id (`None` for the root).
    pub parent: Option<u16>,
    /// Full path from the root; `/` for the root, else `/a/b` (no trailing slash).
    pub path: String,
    /// Depth below the root (root = 0).
    pub depth: usize,
}

/// The tree resolved into paths, in depth-first stored order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTree {
    /// Every file named by the tree, sorted by file id.
    pub files: Vec<NamedFile>,
    /// Every directory, indexed by `dir_id - 0xF000`.
    pub dirs: Vec<NamedDir>,
}

fn dir_index(dir_id: u16, count: usize) -> Option<usize> {
    let index = dir_id.checked_sub(ROOT_DIR_ID)? as usize;
    (index < count).then_some(index)
}

impl Fnt {
    /// Parse an FNT from its table bytes (exactly the header-declared extent).
    pub fn parse(table: &[u8]) -> Result<Self, FsError> {
        if table.len() < DIR_RECORD_LEN {
            return Err(FsError::malformed(
                "FNT",
                format!("{} bytes is too small for the root record", table.len()),
            ));
        }
        let count = u16_at(table, 6)? as usize;
        if count == 0 || count > MAX_DIRS {
            return Err(FsError::malformed(
                "FNT",
                format!("root declares {count} directories (must be 1..=4096)"),
            ));
        }
        if count * DIR_RECORD_LEN > table.len() {
            return Err(FsError::malformed(
                "FNT",
                format!(
                    "{count} directory records do not fit in {} bytes",
                    table.len()
                ),
            ));
        }
        let mut dirs = Vec::with_capacity(count);
        for index in 0..count {
            let rec = index * DIR_RECORD_LEN;
            let entry_start = u32_at(table, rec)?;
            let first_file_id = u16_at(table, rec + 4)?;
            let parent = u16_at(table, rec + 6)?;
            let entries = parse_run(table, entry_start as usize, count, index)?;
            dirs.push(FntDir {
                entry_start,
                first_file_id,
                parent,
                entries,
            });
        }
        Ok(Self { dirs })
    }

    /// Serialize in the canonical layout: the directory table, then each directory's
    /// run in directory-id order, packed. `entry_start` values are recomputed.
    ///
    /// This equals the original bytes whenever [`Fnt::is_canonical`] holds (true for
    /// every image in our corpus, which is how makerom lays the table out).
    pub fn to_bytes(&self) -> Result<Vec<u8>, FsError> {
        if self.dirs.is_empty() || self.dirs.len() > MAX_DIRS {
            return Err(FsError::malformed(
                "FNT",
                format!("{} directories (must be 1..=4096)", self.dirs.len()),
            ));
        }
        let mut runs: Vec<u8> = Vec::new();
        let mut starts = Vec::with_capacity(self.dirs.len());
        let table_len = self.dirs.len() * DIR_RECORD_LEN;
        for dir in &self.dirs {
            let start = u32::try_from(table_len + runs.len())
                .map_err(|_| FsError::malformed("FNT", "table exceeds 4 GiB"))?;
            starts.push(start);
            for e in &dir.entries {
                let len = e.name.len();
                if len == 0 || len > MAX_NAME_LEN {
                    return Err(FsError::malformed(
                        "FNT",
                        format!("name length {len} is outside 1..=127"),
                    ));
                }
                match e.kind {
                    FntEntryKind::File => {
                        runs.push(len as u8);
                        runs.extend_from_slice(&e.name);
                    }
                    FntEntryKind::Directory(id) => {
                        runs.push(DIR_FLAG | len as u8);
                        runs.extend_from_slice(&e.name);
                        runs.extend_from_slice(&id.to_le_bytes());
                    }
                }
            }
            runs.push(0);
        }
        let mut out = Vec::with_capacity(table_len + runs.len());
        for (dir, start) in self.dirs.iter().zip(&starts) {
            out.extend_from_slice(&start.to_le_bytes());
            out.extend_from_slice(&dir.first_file_id.to_le_bytes());
            out.extend_from_slice(&dir.parent.to_le_bytes());
        }
        out.extend_from_slice(&runs);
        Ok(out)
    }

    /// True when the stored `entry_start` offsets match the canonical packed layout
    /// that [`Fnt::to_bytes`] produces.
    pub fn is_canonical(&self) -> bool {
        let mut pos = self.dirs.len() * DIR_RECORD_LEN;
        for dir in &self.dirs {
            if dir.entry_start as usize != pos {
                return false;
            }
            for e in &dir.entries {
                pos += 1 + e.name.len();
                if matches!(e.kind, FntEntryKind::Directory(_)) {
                    pos += 2;
                }
            }
            pos += 1;
        }
        true
    }

    /// Resolve the tree into full paths and file ids, validating its shape: every
    /// non-root directory is referenced exactly once, by the parent its record names,
    /// and is reachable from the root; file ids stay below 0xF000 and are unique.
    pub fn resolve(&self) -> Result<ResolvedTree, FsError> {
        let count = self.dirs.len();
        // Who references each directory (by index).
        let mut referenced_by: Vec<Option<usize>> = vec![None; count];
        for (index, dir) in self.dirs.iter().enumerate() {
            for e in &dir.entries {
                if let FntEntryKind::Directory(child) = e.kind {
                    let ci = dir_index(child, count).ok_or_else(|| {
                        FsError::malformed(
                            "FNT",
                            format!("directory 0x{child:04X} is out of range"),
                        )
                    })?;
                    if ci == 0 {
                        return Err(FsError::malformed("FNT", "the root is listed as a child"));
                    }
                    if referenced_by[ci].replace(index).is_some() {
                        return Err(FsError::malformed(
                            "FNT",
                            format!("directory 0x{child:04X} is listed twice"),
                        ));
                    }
                    let declared = self.dirs[ci].parent;
                    let actual = ROOT_DIR_ID + index as u16;
                    if declared != actual {
                        return Err(FsError::malformed(
                            "FNT",
                            format!(
                                "directory 0x{child:04X} records parent 0x{declared:04X} \
                                 but is listed in 0x{actual:04X}"
                            ),
                        ));
                    }
                }
            }
        }

        let mut dirs: Vec<Option<NamedDir>> = vec![None; count];
        dirs[0] = Some(NamedDir {
            dir_id: ROOT_DIR_ID,
            parent: None,
            path: "/".to_string(),
            depth: 0,
        });
        let mut files = Vec::new();
        let mut seen_file = vec![false; MAX_FILES];
        let mut queue = VecDeque::from([0usize]);
        while let Some(index) = queue.pop_front() {
            let dir = &self.dirs[index];
            let (base, depth) = match &dirs[index] {
                Some(d) => (d.path.clone(), d.depth),
                None => unreachable_dir()?,
            };
            let prefix = if base == "/" { String::new() } else { base };
            let mut next_id = dir.first_file_id as usize;
            for e in &dir.entries {
                let path = format!("{prefix}/{}", e.name_str());
                match e.kind {
                    FntEntryKind::File => {
                        if next_id >= MAX_FILES {
                            return Err(FsError::malformed(
                                "FNT",
                                format!("{path}: file id 0x{next_id:X} is past 0xEFFF"),
                            ));
                        }
                        if core::mem::replace(&mut seen_file[next_id], true) {
                            return Err(FsError::malformed(
                                "FNT",
                                format!("{path}: file id {next_id} is named twice"),
                            ));
                        }
                        files.push(NamedFile {
                            file_id: next_id as u16,
                            dir_id: ROOT_DIR_ID + index as u16,
                            path,
                        });
                        next_id += 1;
                    }
                    FntEntryKind::Directory(child) => {
                        // In range and uniquely referenced: checked above.
                        let ci = (child - ROOT_DIR_ID) as usize;
                        dirs[ci] = Some(NamedDir {
                            dir_id: child,
                            parent: Some(ROOT_DIR_ID + index as u16),
                            path,
                            depth: depth + 1,
                        });
                        queue.push_back(ci);
                    }
                }
            }
        }
        let mut out_dirs = Vec::with_capacity(count);
        for (index, d) in dirs.into_iter().enumerate() {
            match d {
                Some(d) => out_dirs.push(d),
                None => {
                    return Err(FsError::malformed(
                        "FNT",
                        format!(
                            "directory 0x{:04X} is not reachable from the root",
                            ROOT_DIR_ID as usize + index
                        ),
                    ))
                }
            }
        }
        files.sort_by_key(|f| f.file_id);
        Ok(ResolvedTree {
            files,
            dirs: out_dirs,
        })
    }
}

fn unreachable_dir<T>() -> Result<T, FsError> {
    Err(FsError::malformed("FNT", "queued directory has no path"))
}

/// Parse one directory's run of entries starting at `start`.
fn parse_run(
    table: &[u8],
    start: usize,
    dir_count: usize,
    index: usize,
) -> Result<Vec<FntEntry>, FsError> {
    let id = ROOT_DIR_ID as usize + index;
    if start < dir_count * DIR_RECORD_LEN || start >= table.len() {
        return Err(FsError::malformed(
            "FNT",
            format!("directory 0x{id:04X} entry_start 0x{start:X} is outside the name table"),
        ));
    }
    let mut entries = Vec::new();
    let mut pos = start;
    loop {
        let control = u8_at(table, pos).map_err(|_| {
            FsError::malformed(
                "FNT",
                format!("directory 0x{id:04X} runs past the table without a terminator"),
            )
        })?;
        pos += 1;
        if control == 0 {
            return Ok(entries);
        }
        let len = (control & 0x7F) as usize;
        if len == 0 {
            return Err(FsError::malformed(
                "FNT",
                format!("directory 0x{id:04X} has an unnamed subdirectory entry"),
            ));
        }
        let name = formatkit_core::bytes_at(table, pos, len)
            .map_err(|_| {
                FsError::malformed("FNT", format!("directory 0x{id:04X}: name truncated"))
            })?
            .to_vec();
        pos += len;
        let kind = if control & DIR_FLAG != 0 {
            let child = u16_at(table, pos).map_err(|_| {
                FsError::malformed(
                    "FNT",
                    format!("directory 0x{id:04X}: subdirectory id truncated"),
                )
            })?;
            pos += 2;
            FntEntryKind::Directory(child)
        } else {
            FntEntryKind::File
        };
        entries.push(FntEntry { name, kind });
    }
}
