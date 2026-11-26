//! `HSEM` triangle meshes of one engine (`"MESH"` stored as a little-endian `u32`),
//! stored as members of the area archives next to the area models. Unrelated to the
//! Onyx engine's `HSEM` mesh object, which shares the four characters.
//!
//! Layout (corpus-derived: every file of the family is exactly this size, and the
//! attribute word is always a single bit; the engine's reader is not located in the
//! decompiles yet, so field meanings beyond the layout are not claimed):
//!
//! | offset | type | field |
//! |--------|------|-------|
//! | 0 | `[u8; 4]` | `"HSEM"` |
//! | 4 | `u32` | triangle count `n` |
//! | 8 | `u32` | attribute (one bit set) |
//! | 12 | `n` × 3 × `[i32; 3]` | the triangles' vertices, fixed point with 12 fraction bits |
//!
//! The parser is strict (the triangles end exactly at the end of the file) and
//! [`CollisionMesh::to_bytes`] reproduces its input.

#[allow(unused_imports)]
use crate::prelude::*;
use crate::error::{field, Error, Result};

pub const MAGIC: &[u8; 4] = b"HSEM";
const HEADER: usize = 12;
const TRIANGLE: usize = 36;

/// One triangle: three `(x, y, z)` vertices in 20.12 fixed point.
pub type Triangle = [[i32; 3]; 3];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollisionMesh {
    pub attribute: u32,
    pub triangles: Vec<Triangle>,
}

fn u32_at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

impl CollisionMesh {
    /// True when `data` has this layout's magic, size and attribute shape.
    pub fn probe(data: &[u8]) -> bool {
        Self::parse(data).is_ok()
    }

    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < HEADER || &data[..4] != MAGIC {
            return Err(Error::BadMagic);
        }
        let n = u32_at(data, 4) as usize;
        let attribute = u32_at(data, 8);
        let want = n
            .checked_mul(TRIANGLE)
            .and_then(|b| b.checked_add(HEADER))
            .ok_or_else(|| field("HSEM triangle count", n as u64))?;
        if want != data.len() {
            return Err(field("HSEM triangle count", n as u64));
        }
        if attribute.count_ones() != 1 {
            return Err(field("HSEM attribute", attribute));
        }
        let triangles = data[HEADER..]
            .chunks_exact(TRIANGLE)
            .map(|t| {
                let v = |k: usize| i32::from_le_bytes(t[k * 4..k * 4 + 4].try_into().unwrap());
                [[v(0), v(1), v(2)], [v(3), v(4), v(5)], [v(6), v(7), v(8)]]
            })
            .collect();
        Ok(Self {
            attribute,
            triangles,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + self.triangles.len() * TRIANGLE);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.triangles.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.attribute.to_le_bytes());
        for t in &self.triangles {
            for v in t {
                for c in v {
                    out.extend_from_slice(&c.to_le_bytes());
                }
            }
        }
        out
    }

    /// Wavefront OBJ text of the triangles (coordinates divided by 4096).
    pub fn to_obj(&self) -> String {
        let mut s = String::new();
        for t in &self.triangles {
            for v in t {
                s.push_str(&format!(
                    "v {} {} {}\n",
                    f64::from(v[0]) / 4096.0,
                    f64::from(v[1]) / 4096.0,
                    f64::from(v[2]) / 4096.0
                ));
            }
        }
        for i in 0..self.triangles.len() {
            s.push_str(&format!("f {} {} {}\n", 3 * i + 1, 3 * i + 2, 3 * i + 3));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_strictness() {
        let m = CollisionMesh {
            attribute: 0x40,
            triangles: vec![[[0, 0, 0], [4096, 0, 0], [0, -4096, 8192]]],
        };
        let b = m.to_bytes();
        assert_eq!(b.len(), 12 + 36);
        assert_eq!(CollisionMesh::parse(&b).unwrap(), m);
        assert!(CollisionMesh::parse(&b[..b.len() - 1]).is_err());
        let mut two = b.clone();
        two[8] = 3;
        assert!(CollisionMesh::parse(&two).is_err());
        assert!(m.to_obj().contains("f 1 2 3"));
    }
}
