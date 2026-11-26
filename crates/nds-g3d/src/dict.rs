//! The G3D resource dictionary (`NNSG3dResDict`): a patricia tree over 16-byte names
//! plus one fixed-size data entry per name.
//!
//! Source: G3D_BinaryFormat §3.1.3 "ディクショナリ" and `res_struct.h`
//! (`NNSG3dResDict`, `NNSG3dResDictTreeNode`, `NNSG3dResDictEntryHeader`, `NNSG3dResName`).
//!
//! Layout, offsets relative to the start of the dictionary:
//!
//! ```text
//! +0  u8  revision (0)       +1 u8 numEntry      +2 u16 sizeDictBlk
//! +4  u16 dummy_ (8 in g3dcvtr output)            +6 u16 ofsEntry
//! +8  NNSG3dResDictTreeNode node[numEntry + 1]    (refBit, idxLeft, idxRight, idxEntry)
//! +ofsEntry   u16 sizeUnit, u16 ofsName, u8 data[numEntry][sizeUnit]
//! +ofsEntry+ofsName   NNSG3dResName names[numEntry]   (16 bytes, zero filled)
//! ```
//!
//! The tree is searched from node 0 (the head): go to `node[0].idxLeft`, then at each node
//! test bit `refBit` of the name (bit `n` is bit `n % 8` of byte `n / 8`), going right on 1,
//! until the next node's `refBit` is not lower than the current one; that node's
//! `idxEntry` names the candidate entry, which is confirmed by a full name compare.
//! [`ResDict::build_tree`] rebuilds the tree by inserting the names in entry order and
//! numbering the nodes in pre-order, which reproduces the converter's node arrays.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::{Error, Reader, Result};

/// A 16-byte resource name (`NNSG3dResName`). Unused bytes are zero; a name may use all 16
/// bytes, in which case it has no terminator.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ResName(pub [u8; 16]);

impl ResName {
    /// Build from a string; fails when longer than 16 bytes.
    pub fn new(s: &str) -> Option<Self> {
        Self::from_bytes(s.as_bytes())
    }

    /// Build from raw name bytes (any encoding); fails when longer than 16 bytes.
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() > 16 {
            return None;
        }
        let mut n = [0u8; 16];
        n[..b.len()].copy_from_slice(b);
        Some(Self(n))
    }

    /// The bytes before the first zero.
    pub fn bytes(&self) -> &[u8] {
        let end = self.0.iter().position(|&c| c == 0).unwrap_or(16);
        &self.0[..end]
    }

    /// The name as text (lossy).
    pub fn as_str_lossy(&self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }

    /// Bit `n` (0..128) as tested by the patricia tree.
    pub fn bit(&self, n: u8) -> bool {
        let n = n as usize;
        n < 128 && (self.0[n / 8] >> (n % 8)) & 1 != 0
    }
}

impl core::fmt::Debug for ResName {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:?}", self.as_str_lossy())
    }
}

/// One patricia tree node (`NNSG3dResDictTreeNode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TreeNode {
    pub ref_bit: u8,
    pub idx_left: u8,
    pub idx_right: u8,
    pub idx_entry: u8,
}

/// One dictionary entry: its name and its `sizeUnit` bytes of data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictEntry {
    pub name: ResName,
    pub data: Vec<u8>,
}

impl DictEntry {
    /// The first data word (most dictionaries hold one `u32` offset).
    pub fn u32(&self) -> u32 {
        self.u32_at(0)
    }

    /// The little-endian data word at byte `at` (0 when out of range).
    pub fn u32_at(&self, at: usize) -> u32 {
        self.data
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .unwrap_or(0)
    }

    /// The little-endian halfword at byte `at` (0 when out of range).
    pub fn u16_at(&self, at: usize) -> u16 {
        self.data
            .get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or(0)
    }
}

/// A parsed resource dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResDict {
    /// `revision` (always 0).
    pub revision: u8,
    /// The `dummy_` halfword at +4, kept for exact writes (g3dcvtr stores 8, the offset of
    /// the node array).
    pub dummy: u16,
    /// `sizeUnit`: bytes of data per entry (a multiple of 4).
    pub size_unit: u16,
    /// `numEntry + 1` tree nodes, node 0 being the head.
    pub nodes: Vec<TreeNode>,
    pub entries: Vec<DictEntry>,
}

/// Header bytes before the tree nodes.
pub const DICT_HEADER_SIZE: usize = 8;

impl ResDict {
    /// An empty dictionary with the given data size per entry and a canonical tree.
    pub fn new(size_unit: u16) -> Self {
        let mut d = Self {
            revision: 0,
            dummy: DICT_HEADER_SIZE as u16,
            size_unit,
            nodes: Vec::new(),
            entries: Vec::new(),
        };
        d.nodes = d.build_tree();
        d
    }

    /// Build from entries, with the canonical tree.
    pub fn from_entries(size_unit: u16, entries: Vec<DictEntry>) -> Self {
        let mut d = Self::new(size_unit);
        d.entries = entries;
        d.nodes = d.build_tree();
        d
    }

    /// Parse a dictionary starting at `data[0]`. Returns the dictionary; its encoded size
    /// is [`ResDict::size`] (equal to `sizeDictBlk`).
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_at(data, 0)
    }

    /// Parse a dictionary at `base` within `data` (errors report absolute offsets).
    pub fn parse_at(data: &[u8], base: usize) -> Result<Self> {
        let r = Reader::new(data);
        let revision = r.u8(base)?;
        let num = r.u8(base + 1)? as usize;
        let size_blk = r.u16(base + 2)? as usize;
        let dummy = r.u16(base + 4)?;
        let ofs_entry = r.u16(base + 6)? as usize;
        if revision != 0 {
            return Err(Error::invalid("dictionary revision", base, revision as u64));
        }
        let want_ofs_entry = DICT_HEADER_SIZE + 4 * (num + 1);
        if ofs_entry != want_ofs_entry {
            return Err(Error::invalid(
                "dictionary ofsEntry",
                base + 6,
                ofs_entry as u64,
            ));
        }
        let mut nodes = Vec::with_capacity(num + 1);
        for i in 0..=num {
            let o = base + DICT_HEADER_SIZE + 4 * i;
            let b = r.bytes(o, 4)?;
            nodes.push(TreeNode {
                ref_bit: b[0],
                idx_left: b[1],
                idx_right: b[2],
                idx_entry: b[3],
            });
        }
        let eh = base + ofs_entry;
        let size_unit = r.u16(eh)?;
        let ofs_name = r.u16(eh + 2)? as usize;
        if size_unit < 4 || size_unit % 4 != 0 {
            return Err(Error::invalid("dictionary sizeUnit", eh, size_unit as u64));
        }
        if ofs_name != 4 + num * size_unit as usize {
            return Err(Error::invalid(
                "dictionary ofsName",
                eh + 2,
                ofs_name as u64,
            ));
        }
        let want_size = ofs_entry + ofs_name + 16 * num;
        if size_blk != want_size {
            return Err(Error::invalid(
                "dictionary sizeDictBlk",
                base + 2,
                size_blk as u64,
            ));
        }
        let mut entries = Vec::with_capacity(num);
        for i in 0..num {
            let d = r.bytes(eh + 4 + i * size_unit as usize, size_unit as usize)?;
            let n = r.bytes(eh + ofs_name + 16 * i, 16)?;
            let mut name = [0u8; 16];
            name.copy_from_slice(n);
            entries.push(DictEntry {
                name: ResName(name),
                data: d.to_vec(),
            });
        }
        for (i, node) in nodes.iter().enumerate() {
            let max = num.max(1);
            if (node.idx_left as usize) > num
                || (node.idx_right as usize) > num
                || (node.idx_entry as usize) >= max
            {
                return Err(Error::invalid("dictionary tree node", base + 8 + 4 * i, 0));
            }
            if node.ref_bit > 127 {
                return Err(Error::invalid(
                    "dictionary refBit",
                    base + 8 + 4 * i,
                    node.ref_bit as u64,
                ));
            }
        }
        Ok(Self {
            revision,
            dummy,
            size_unit,
            nodes,
            entries,
        })
    }

    /// Encoded size in bytes (`sizeDictBlk`).
    pub fn size(&self) -> usize {
        let n = self.entries.len();
        DICT_HEADER_SIZE + 4 * (n + 1) + 4 + n * self.size_unit as usize + 16 * n
    }

    /// Append the encoded dictionary.
    pub fn write(&self, out: &mut Vec<u8>) {
        let n = self.entries.len();
        let ofs_entry = DICT_HEADER_SIZE + 4 * (n + 1);
        out.push(self.revision);
        out.push(n as u8);
        out.extend_from_slice(&(self.size() as u16).to_le_bytes());
        out.extend_from_slice(&self.dummy.to_le_bytes());
        out.extend_from_slice(&(ofs_entry as u16).to_le_bytes());
        for i in 0..=n {
            let t = self.nodes.get(i).copied().unwrap_or_default();
            out.extend_from_slice(&[t.ref_bit, t.idx_left, t.idx_right, t.idx_entry]);
        }
        out.extend_from_slice(&self.size_unit.to_le_bytes());
        out.extend_from_slice(&((4 + n * self.size_unit as usize) as u16).to_le_bytes());
        for e in &self.entries {
            let mut d = e.data.clone();
            d.resize(self.size_unit as usize, 0);
            out.extend_from_slice(&d);
        }
        for e in &self.entries {
            out.extend_from_slice(&e.name.0);
        }
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when there are no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entry names in index order.
    pub fn names(&self) -> impl Iterator<Item = &ResName> {
        self.entries.iter().map(|e| &e.name)
    }

    /// Linear lookup by name.
    pub fn index_of(&self, name: &ResName) -> Option<usize> {
        self.entries.iter().position(|e| &e.name == name)
    }

    /// Patricia-tree lookup by name, as the runtime does it.
    pub fn find(&self, name: &ResName) -> Option<usize> {
        if self.entries.is_empty() || self.nodes.is_empty() {
            return None;
        }
        let mut p = 0usize;
        let mut x = self.nodes[0].idx_left as usize;
        let mut steps = 0;
        while self.nodes.get(x)?.ref_bit < self.nodes[p].ref_bit {
            p = x;
            let n = self.nodes[x];
            x = if name.bit(n.ref_bit) {
                n.idx_right as usize
            } else {
                n.idx_left as usize
            };
            steps += 1;
            if steps > 256 {
                return None;
            }
        }
        let i = self.nodes.get(x)?.idx_entry as usize;
        (self.entries.get(i)?.name == *name).then_some(i)
    }

    /// Rebuild the patricia tree by inserting the names in entry order into a tree whose
    /// head (node 0) has `refBit` 127 and an all-zero key (the new node takes the highest
    /// bit at which its name differs from the name found by the search), then numbering
    /// the nodes in pre-order.
    pub fn build_tree(&self) -> Vec<TreeNode> {
        build_tree(&self.entries.iter().map(|e| e.name).collect::<Vec<_>>())
    }

    /// True when the stored tree equals [`ResDict::build_tree`].
    pub fn tree_is_canonical(&self) -> bool {
        self.nodes == self.build_tree()
    }
}

/// Build a patricia tree for `names` (see [`ResDict::build_tree`]).
pub fn build_tree(names: &[ResName]) -> Vec<TreeNode> {
    let mut nodes = vec![TreeNode {
        ref_bit: 127,
        idx_left: 0,
        idx_right: 0,
        idx_entry: 0,
    }];
    let zero = ResName::default();
    // key of the node at index i: head has the zero key, node k (k >= 1) holds entry k-1.
    let key = |nodes: &Vec<TreeNode>, i: usize| -> ResName {
        if i == 0 {
            zero
        } else {
            names[nodes[i].idx_entry as usize]
        }
    };
    for (entry, name) in names.iter().enumerate() {
        // search
        let mut p = 0usize;
        let mut x = nodes[0].idx_left as usize;
        while nodes[x].ref_bit < nodes[p].ref_bit {
            p = x;
            x = if name.bit(nodes[x].ref_bit) {
                nodes[x].idx_right as usize
            } else {
                nodes[x].idx_left as usize
            };
        }
        let found = key(&nodes, x);
        let Some(b) = (0..128u8).rev().find(|&b| name.bit(b) != found.bit(b)) else {
            // duplicate name: the runtime could never find it; add a dead node
            nodes.push(TreeNode {
                ref_bit: 0,
                idx_left: 0,
                idx_right: 0,
                idx_entry: entry as u8,
            });
            continue;
        };
        // insert
        let mut p = 0usize;
        let mut x = nodes[0].idx_left as usize;
        while nodes[x].ref_bit < nodes[p].ref_bit && nodes[x].ref_bit > b {
            p = x;
            x = if name.bit(nodes[x].ref_bit) {
                nodes[x].idx_right as usize
            } else {
                nodes[x].idx_left as usize
            };
        }
        let t = nodes.len();
        let (l, r) = if name.bit(b) { (x, t) } else { (t, x) };
        nodes.push(TreeNode {
            ref_bit: b,
            idx_left: l as u8,
            idx_right: r as u8,
            idx_entry: entry as u8,
        });
        // the search always leaves the head through idxLeft
        if p == 0 || !name.bit(nodes[p].ref_bit) {
            nodes[p].idx_left = t as u8;
        } else {
            nodes[p].idx_right = t as u8;
        }
    }
    preorder(nodes)
}

/// Renumber nodes in pre-order (head, then each node before its left and right
/// subtrees), the order g3dcvtr stores them in. Back links (to a node with an equal or
/// higher `refBit`) are not descended.
fn preorder(nodes: Vec<TreeNode>) -> Vec<TreeNode> {
    let mut order = vec![0usize];
    let mut stack = vec![nodes[0].idx_left as usize];
    let mut seen = vec![false; nodes.len()];
    seen[0] = true;
    let parent_bit = |n: usize| nodes[n].ref_bit;
    let mut from = vec![0usize];
    while let Some(n) = stack.pop() {
        let p = from.pop().unwrap_or(0);
        if seen[n] || parent_bit(n) >= parent_bit(p) {
            continue;
        }
        seen[n] = true;
        order.push(n);
        // right pushed first so the left subtree is visited first
        stack.push(nodes[n].idx_right as usize);
        from.push(n);
        stack.push(nodes[n].idx_left as usize);
        from.push(n);
    }
    // unreachable nodes (duplicates) keep their relative order at the end
    for (i, s) in seen.iter().enumerate() {
        if !s {
            order.push(i);
        }
    }
    let mut new_of = vec![0u8; nodes.len()];
    for (new, &old) in order.iter().enumerate() {
        new_of[old] = new as u8;
    }
    order
        .iter()
        .map(|&old| {
            let n = nodes[old];
            TreeNode {
                ref_bit: n.ref_bit,
                idx_left: new_of[n.idx_left as usize],
                idx_right: new_of[n.idx_right as usize],
                idx_entry: n.idx_entry,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    fn dict(names: &[&str]) -> ResDict {
        ResDict::from_entries(
            4,
            names
                .iter()
                .enumerate()
                .map(|(i, n)| DictEntry {
                    name: ResName::new(n).unwrap(),
                    data: (i as u32 * 16).to_le_bytes().to_vec(),
                })
                .collect(),
        )
    }

    #[test]
    fn single_entry_tree() {
        let d = dict(&["Skybox"]);
        assert_eq!(
            d.nodes,
            vec![
                TreeNode {
                    ref_bit: 127,
                    idx_left: 1,
                    idx_right: 0,
                    idx_entry: 0
                },
                TreeNode {
                    ref_bit: 46,
                    idx_left: 0,
                    idx_right: 1,
                    idx_entry: 0
                },
            ]
        );
    }

    #[test]
    fn lookup_and_roundtrip() {
        let names = [
            "body",
            "head",
            "arm_l",
            "arm_r",
            "leg_l",
            "leg_r",
            "a",
            "b",
            "polySurface12",
        ];
        let d = dict(&names);
        for (i, n) in names.iter().enumerate() {
            assert_eq!(d.find(&ResName::new(n).unwrap()), Some(i), "{n}");
        }
        assert_eq!(d.find(&ResName::new("nope").unwrap()), None);
        let mut out = Vec::new();
        d.write(&mut out);
        assert_eq!(out.len(), d.size());
        let back = ResDict::parse(&out).unwrap();
        assert_eq!(back, d);
        assert!(back.tree_is_canonical());
    }

    #[test]
    fn rejects_bad_header() {
        let d = dict(&["x"]);
        let mut out = Vec::new();
        d.write(&mut out);
        let mut bad = out.clone();
        bad[0] = 1;
        assert!(ResDict::parse(&bad).is_err());
        let mut bad = out.clone();
        bad[2] ^= 4;
        assert!(ResDict::parse(&bad).is_err());
        assert!(ResDict::parse(&out[..out.len() - 1]).is_err());
    }
}
