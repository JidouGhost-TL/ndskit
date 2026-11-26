//! Tagged Huffman (`0x24` 4-bit, `0x28` 8-bit) encoding that reproduces shipped streams
//! byte for byte.
//!
//! The stream format is `MICompressionHeader` + tree table + 32-bit little-endian words
//! read most-significant bit first (NitroSDK 3.0 `include/nitro/mi/uncompress.h`; the
//! table layout itself is formatkit's `tagged_huffman`). Any valid tree decodes, so the
//! reference encoder's choices are not in the format; the rules below are corpus-derived
//! (our own analysis of shipped streams, no official description):
//!
//! - **Tree.** A plain Huffman merge: leaves for the symbols that occur, ordered by
//!   symbol value; repeatedly merge the two lowest-frequency nodes (ties by creation
//!   order, leaves first), the first one taken becoming the `0` branch.
//! - **Layout.** Child pairs are allocated one after another. The nodes still waiting
//!   for their pair are kept in allocation order. Scanning them from the newest, the
//!   first whose whole subtree can be laid out next, breadth first and contiguously,
//!   while every waiting node (itself included) stays within the 6-bit offset reach of
//!   its own pair, gets that subtree laid out. When none can, the oldest waiting node
//!   gets its pair (the larger subtree first between siblings).
//! - **Table length.** The table is padded with zero bytes to a multiple of 4 bytes,
//!   and the size byte counts the padding.
//! - **Bitstream.** Codes are packed most-significant bit first into 32-bit words, the
//!   last word zero-filled.
#[allow(unused_imports)]
use crate::prelude::*;

use core::cmp::Reverse;
use alloc::collections::{BinaryHeap, VecDeque};

use formatkit_codec::write_tagged_header;

/// Symbol width of a tagged Huffman stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Bits4,
    Bits8,
}

impl Width {
    pub fn tag(self) -> u8 {
        match self {
            Width::Bits4 => 0x24,
            Width::Bits8 => 0x28,
        }
    }
}

#[derive(Clone, Copy)]
enum Node {
    Leaf(u8),
    Internal(usize, usize),
}

fn symbols(data: &[u8], width: Width) -> Vec<u8> {
    match width {
        Width::Bits8 => data.to_vec(),
        Width::Bits4 => data.iter().flat_map(|&b| [b & 0x0F, b >> 4]).collect(),
    }
}

/// The merge tree; returns the nodes and the root id.
fn build(syms: &[u8]) -> (Vec<Node>, usize) {
    let mut freq = [0u64; 256];
    for &s in syms {
        freq[usize::from(s)] += 1;
    }
    let mut nodes = Vec::new();
    let mut heap = BinaryHeap::new();
    for (s, &f) in freq.iter().enumerate() {
        if f > 0 {
            heap.push(Reverse((f, nodes.len())));
            nodes.push(Node::Leaf(s as u8));
        }
    }
    if nodes.len() == 1 {
        // One distinct symbol: a two-leaf tree holding it twice (as shipped streams do).
        let Node::Leaf(s) = nodes[0] else {
            unreachable!()
        };
        nodes.push(Node::Leaf(s));
        nodes.push(Node::Internal(0, 1));
        return (nodes, 2);
    }
    while heap.len() > 1 {
        let (Some(Reverse((f1, a))), Some(Reverse((f2, b)))) = (heap.pop(), heap.pop()) else {
            unreachable!()
        };
        nodes.push(Node::Internal(a, b));
        heap.push(Reverse((f1 + f2, nodes.len() - 1)));
    }
    let root = heap.pop().map_or(0, |Reverse((_, id))| id);
    (nodes, root)
}

/// The tree table (size byte first), or `None` if a child offset would not fit.
fn layout(nodes: &[Node], root: usize) -> Option<Vec<u8>> {
    // Internal nodes in each subtree (itself included).
    let mut size = vec![0usize; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        // Children always precede their parent in `nodes`.
        if let Node::Internal(a, b) = *n {
            size[i] = 1 + size[a] + size[b];
        }
    }
    let mut table = vec![0u8; 2];
    let mut at = vec![0usize; nodes.len()]; // table index of each node
    at[root] = 1;
    // (node, pair index the node sits in)
    let mut waiting: Vec<(usize, usize)> = vec![(root, 0)];
    let mut next = 1usize;
    let place = |id: usize, table: &mut Vec<u8>, at: &mut [usize], next: &mut usize| {
        let Node::Internal(a, b) = nodes[id] else {
            unreachable!()
        };
        let k = *next;
        *next += 1;
        let off = k.checked_sub(at[id] / 2 + 1)?;
        if off > 0x3F {
            return None;
        }
        let leaf = |c: usize| matches!(nodes[c], Node::Leaf(_));
        table[at[id]] = off as u8 | if leaf(a) { 0x80 } else { 0 } | if leaf(b) { 0x40 } else { 0 };
        table.extend_from_slice(&[0, 0]);
        let mut children = Vec::new();
        for (bit, c) in [a, b].into_iter().enumerate() {
            at[c] = 2 * k + bit;
            match nodes[c] {
                Node::Leaf(s) => table[2 * k + bit] = s,
                Node::Internal(..) => children.push((c, k)),
            }
        }
        Some(children)
    };
    while !waiting.is_empty() {
        let fits = |j: usize| {
            let n = size[waiting[j].0];
            n <= 64
                && waiting
                    .iter()
                    .enumerate()
                    .all(|(t, &(_, p))| next + n + t <= p + 64)
        };
        if let Some(j) = (0..waiting.len()).rev().find(|&j| fits(j)) {
            let (id, _) = waiting.remove(j);
            let mut queue = VecDeque::from([id]);
            while let Some(x) = queue.pop_front() {
                for (c, _) in place(x, &mut table, &mut at, &mut next)? {
                    queue.push_back(c);
                }
            }
        } else {
            let oldest = waiting.iter().map(|w| w.1).min()?;
            let mut j = waiting.iter().position(|w| w.1 == oldest)?;
            for (t, w) in waiting.iter().enumerate() {
                if w.1 == oldest && size[w.0] > size[waiting[j].0] {
                    j = t;
                }
            }
            let (id, _) = waiting.remove(j);
            let children = place(id, &mut table, &mut at, &mut next)?;
            waiting.extend(children);
        }
    }
    while !table.len().is_multiple_of(4) {
        table.push(0);
    }
    table[0] = u8::try_from(table.len() / 2 - 1).ok()?;
    Some(table)
}

/// Encode `data` (1..=0xFF_FFFF bytes) as a tagged Huffman stream under the shipped
/// rules. `None` for empty or oversized input, or a tree the 6-bit offsets cannot lay
/// out under these rules.
pub fn encode(data: &[u8], width: Width) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() > 0xFF_FFFF {
        return None;
    }
    let syms = symbols(data, width);
    let (nodes, root) = build(&syms);
    let table = layout(&nodes, root)?;
    let mut codes = vec![Vec::<bool>::new(); 256];
    let mut stack = vec![(root, Vec::new())];
    while let Some((id, code)) = stack.pop() {
        match nodes[id] {
            // A one-symbol stream's tree has the symbol in both leaves; shipped streams
            // code it with the `0` leaf (every bit zero).
            Node::Leaf(s) if codes[usize::from(s)].is_empty() => codes[usize::from(s)] = code,
            Node::Leaf(_) => {}
            Node::Internal(a, b) => {
                let mut c1 = code.clone();
                c1.push(true);
                stack.push((b, c1));
                let mut c0 = code;
                c0.push(false);
                stack.push((a, c0));
            }
        }
    }
    let mut out = Vec::with_capacity(4 + table.len() + data.len());
    write_tagged_header(&mut out, width.tag(), data.len()).ok()?;
    out.extend_from_slice(&table);
    let (mut word, mut fill) = (0u32, 0u32);
    for &s in &syms {
        for &bit in &codes[usize::from(s)] {
            word = word << 1 | u32::from(bit);
            fill += 1;
            if fill == 32 {
                out.extend_from_slice(&word.to_le_bytes());
                (word, fill) = (0, 0);
            }
        }
    }
    if fill > 0 {
        out.extend_from_slice(&(word << (32 - fill)).to_le_bytes());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;
    use formatkit_codec::decode_tagged_huffman;

    fn samples() -> Vec<Vec<u8>> {
        let mut x = 0x1234_5678u32;
        let skewed: Vec<u8> = (0..30000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                // A geometric-ish distribution over all 256 values: deep trees.
                (x.trailing_zeros() * 7 + (x >> 28)) as u8
            })
            .collect();
        let uniform: Vec<u8> = (0..4096u32).map(|i| (i * 31 % 256) as u8).collect();
        vec![
            b"mississippi river delta".repeat(20),
            skewed,
            uniform,
            vec![7u8; 100],
            vec![1, 2],
        ]
    }

    #[test]
    fn round_trips_both_widths() {
        for d in samples() {
            for w in [Width::Bits4, Width::Bits8] {
                let enc = encode(&d, w).unwrap();
                let dec = decode_tagged_huffman(&enc, 1 << 24).unwrap();
                assert_eq!(dec.bytes, d, "{w:?}");
                assert_eq!(dec.consumed, enc.len());
                assert!((4 + usize::from(enc[4]) * 2 + 2).is_multiple_of(4));
            }
        }
    }

    #[test]
    fn one_symbol_stream_codes_the_zero_leaf() {
        // Table: size byte 1, root with both children leaves, the symbol twice; the 32
        // codes are all `0` bits.
        let enc = encode(&[0x99; 32], Width::Bits8).unwrap();
        assert_eq!(enc, [0x28, 0x20, 0, 0, 1, 0xC0, 0x99, 0x99, 0, 0, 0, 0]);
    }

    #[test]
    fn hand_checked_small_tree() {
        // Frequencies a:1 b:1 c:2: merge (a,b), then (c,(a,b)) with c first -> c=0,
        // a=10, b=11. Table: size byte, root (offset 0, child 0 a leaf), pair 1 = c and
        // the (a,b) node (offset 0, both leaves), pair 2 = a b; padded to 8 bytes.
        let enc = encode(b"abcc", Width::Bits8).unwrap();
        assert_eq!(&enc[..4], &[0x28, 4, 0, 0]);
        assert_eq!(&enc[4..12], &[3, 0x80, b'c', 0xC0, b'a', b'b', 0, 0]);
        // Bits: a=10 b=11 c=0 c=0 -> 1011 00.. -> 0xB0000000.
        assert_eq!(&enc[12..], &0xB000_0000u32.to_le_bytes());
    }
}
