//! Typed view of the G3D resource dictionary.
//!
//! The dictionary itself (`NNSG3dResDict`: patricia tree, names, fixed-size entry data,
//! `G3D_BinaryFormat.pdf` §3.1.3) is implemented once, in [`nds_g3d::dict`]. This module
//! decodes each entry's `sizeUnit` bytes into a typed value ([`DictData`]) and adds the
//! checks the animation formats rely on: `sizeUnit` matches the entry type, names are
//! zero-filled after their terminator, and the tree resolves every entry to itself.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use nds_g3d::dict::{self as g3d, DictEntry};

pub use nds_g3d::dict::{build_tree, ResName, TreeNode};

use crate::layout::{Bytes, Canvas, Claims};

/// A 16-byte name read from data, rejecting bytes after the terminator.
pub(crate) fn parse_name(b: &[u8]) -> Result<ResName> {
    let mut n = [0u8; 16];
    n.copy_from_slice(&b[..16]);
    let len = n.iter().position(|&c| c == 0).unwrap_or(16);
    if n[len..].iter().any(|&c| c != 0) {
        return Err(Error::Malformed(format!(
            "resource name {:?} has bytes after its terminator",
            String::from_utf8_lossy(&n[..len])
        )));
    }
    Ok(ResName(n))
}

/// The fixed-size data a dictionary stores per entry.
pub trait DictData: Sized {
    /// `sizeUnit` in bytes.
    const SIZE: usize;
    fn decode(b: &[u8]) -> Result<Self>;
    fn encode(&self, out: &mut [u8]);
}

/// A plain `u32` entry: the offset form used by animation sets.
impl DictData for u32 {
    const SIZE: usize = 4;
    fn decode(b: &[u8]) -> Result<Self> {
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn encode(&self, out: &mut [u8]) {
        out.copy_from_slice(&self.to_le_bytes());
    }
}

/// A dictionary with typed entry data, in stored order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResDict<T> {
    pub revision: u8,
    /// `dummy_` as stored (8 in converter output).
    pub dummy: u16,
    /// `node[numEntry + 1]`; node 0 is the head.
    pub nodes: Vec<TreeNode>,
    pub entries: Vec<(ResName, T)>,
}

impl<T: DictData> ResDict<T> {
    /// A dictionary over `entries` with the canonical tree.
    pub fn new(entries: Vec<(ResName, T)>) -> Result<Self> {
        if entries.len() > 255 {
            return Err(Error::ResourceLimit {
                resource: "dictionary entries",
                requested: entries.len() as u64,
                limit: 255,
            });
        }
        for (i, (n, _)) in entries.iter().enumerate() {
            if entries[..i].iter().any(|(m, _)| m == n) {
                return Err(Error::Malformed(format!("duplicate dictionary name {n:?}")));
            }
        }
        let names: Vec<ResName> = entries.iter().map(|(n, _)| *n).collect();
        Ok(Self {
            revision: 0,
            dummy: g3d::DICT_HEADER_SIZE as u16,
            nodes: build_tree(&names),
            entries,
        })
    }

    /// `sizeDictBlk`.
    pub fn size(&self) -> usize {
        let n = self.entries.len();
        g3d::DICT_HEADER_SIZE + 4 * (n + 1) + 4 + n * T::SIZE + 16 * n
    }

    fn raw(&self) -> g3d::ResDict {
        let mut buf = vec![0u8; T::SIZE];
        g3d::ResDict {
            revision: self.revision,
            dummy: self.dummy,
            size_unit: T::SIZE as u16,
            nodes: self.nodes.clone(),
            entries: self
                .entries
                .iter()
                .map(|(name, d)| {
                    d.encode(&mut buf);
                    DictEntry {
                        name: *name,
                        data: buf.clone(),
                    }
                })
                .collect(),
        }
    }

    pub(crate) fn parse(b: &Bytes, at: usize, claims: &mut Claims) -> Result<Self> {
        let raw =
            g3d::ResDict::parse_at(b.data, at).map_err(|e| Error::Malformed(e.to_string()))?;
        if raw.size_unit as usize != T::SIZE {
            return Err(Error::InvalidField {
                what: "dictionary sizeUnit",
                value: raw.size_unit as u64,
            });
        }
        let mut entries = Vec::with_capacity(raw.entries.len());
        for (i, e) in raw.entries.iter().enumerate() {
            let name = parse_name(&e.name.0)?;
            if raw.find(&name) != Some(i) {
                return Err(Error::Malformed(format!(
                    "dictionary tree does not resolve entry {i} ({name:?})"
                )));
            }
            entries.push((name, T::decode(&e.data)?));
        }
        claims.claim(at, raw.size());
        Ok(Self {
            revision: raw.revision,
            dummy: raw.dummy,
            nodes: raw.nodes,
            entries,
        })
    }

    pub(crate) fn write(&self, c: &mut Canvas, at: usize) -> Result<()> {
        let n = self.entries.len();
        if n > 255 || self.nodes.len() != n + 1 {
            return Err(Error::Malformed(format!(
                "dictionary with {n} entries and {} nodes",
                self.nodes.len()
            )));
        }
        let mut out = Vec::with_capacity(self.size());
        self.raw().write(&mut out);
        c.put(at, &out)
    }

    /// Patricia-tree lookup by name.
    pub fn lookup(&self, name: &ResName) -> Option<usize> {
        self.raw().find(name)
    }

    /// Find an entry's data by text name.
    pub fn find(&self, name: &str) -> Option<&T> {
        let n = ResName::new(name)?;
        self.lookup(&n).map(|i| &self.entries[i].1)
    }

    /// True when the stored tree is the canonical one ([`build_tree`]).
    pub fn tree_is_canonical(&self) -> bool {
        let names: Vec<ResName> = self.entries.iter().map(|(n, _)| *n).collect();
        build_tree(&names) == self.nodes
    }
}
