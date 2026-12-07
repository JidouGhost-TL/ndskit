//! Reproducing each engine wrapper's stored stream from its decoded bytes (rebuild
//! level 2), with the shipped encoder's policy where it is known.
//!
//! The wrapper header and any padding after the stream are layout, kept from the
//! stored file; the compressed stream is re-encoded and kept only when it is
//! byte-identical. Measured over every corpus stream of each wrapper:
//!
//! | layer  | stream                 | shipped policy                                  |
//! |--------|------------------------|-------------------------------------------------|
//! | `asba` | tagged `0x11` LZ       | greedy, distance >= 2, farthest on ties          |
//! | `pack` | tagged `0x10` LZ       | greedy, distance >= 2, farthest on ties          |
//! | `rle!` | run-length blocks      | [`crate::rle::encode_block`]                     |
//! | `lmpk` | zlib                   | a zlib deflate (`nds_compress::deflate` hook)    |
//! | `lmp2` | LZMA-alone, no end mark| the LZMA SDK reference encoder, `fb=128`, `bt4` ([`nds_lzma`]) |
//! | `1ozl` | LZO1X grammar          | a lazy-matching LZO1X encoder ([`nds_compress::lzo1x`]); LZO1X-1 and the [`Lzo1xEngine`] hook after it |
//!
//! The decoders in each wrapper's module stay the independent oracle: a stream counts
//! as reproduced only when the re-encoded bytes equal the stored ones, which the
//! decoder has already accepted.
#[allow(unused_imports)]
use crate::prelude::*;

#[cfg(feature = "std")]
use std::sync::OnceLock;

use nds_compress::reproduce::{Outcome, Reason};

use crate::{asba, lmp, lzo1, pack, rle};

/// The layer names [`reproduce`] handles (as the rebuild's unpacker names them).
pub const LAYERS: [&str; 6] = ["1ozl", "asba", "pack", "lmpk", "lmp2", "rle!"];

/// An extra encoder for the `1OZL` stream family (LZO1X grammar), tried after the
/// built-in ones.
pub trait Lzo1xEngine: Send + Sync {
    fn name(&self) -> &str;
    /// The stream (no `1OZL` header) for `data`, or `None`.
    fn lzo1x(&self, data: &[u8]) -> Option<Vec<u8>>;
}

/// The variant name of the built-in `1OZL` encoder (the shipped lazy-matching parse).
pub const LZO1X_SHIPPED_VARIANT: &str = "shipped";
/// The variant name of the LZO1X-1 fallback tried after it.
pub const LZO1X_1_VARIANT: &str = "greedy";

/// The variant name of the built-in `LMP2` encoder (LZMA SDK reference encoder, its
/// tools' defaults: 128 fast bytes, `bt4`, the header's properties and dictionary).
pub const LZMA_SDK_VARIANT: &str = "lzma-sdk-fb128-bt4";

/// An extra encoder for the `LMP2` stream family (LZMA without an end marker), tried
/// after the built-in one.
pub trait LzmaEngine: Send + Sync {
    fn name(&self) -> &str;
    /// The range-coded stream (after the 13-byte LZMA-alone header) for `data` with
    /// the given properties byte and dictionary size, or `None`.
    fn lzma(&self, data: &[u8], props: u8, dictionary: u32) -> Option<Vec<u8>>;
}

#[cfg(feature = "std")]
static LZO1X: OnceLock<Box<dyn Lzo1xEngine>> = OnceLock::new();
#[cfg(feature = "std")]
static LZMA: OnceLock<Box<dyn LzmaEngine>> = OnceLock::new();

/// The registered `1OZL` encoder (never one without the `std` feature).
fn lzo1x_engine() -> Option<&'static dyn Lzo1xEngine> {
    #[cfg(feature = "std")]
    return LZO1X.get().map(|b| b.as_ref());
    #[cfg(not(feature = "std"))]
    None
}

/// The registered `LMP2` encoder (never one without the `std` feature).
fn lzma_engine() -> Option<&'static dyn LzmaEngine> {
    #[cfg(feature = "std")]
    return LZMA.get().map(|b| b.as_ref());
    #[cfg(not(feature = "std"))]
    None
}

/// Register an extra process-wide `1OZL` encoder; fails (returning it) when one is set.
/// Needs the `std` feature.
#[cfg(feature = "std")]
pub fn set_lzo1x_engine(e: Box<dyn Lzo1xEngine>) -> Result<(), Box<dyn Lzo1xEngine>> {
    LZO1X.set(e)
}

/// Register the process-wide `LMP2` encoder; fails (returning it) when one is set.
/// Needs the `std` feature.
#[cfg(feature = "std")]
pub fn set_lzma_engine(e: Box<dyn LzmaEngine>) -> Result<(), Box<dyn LzmaEngine>> {
    LZMA.set(e)
}

/// Reproduce the stored file `stored` of layer `layer` from its decoded bytes, or
/// `None` when `layer` is not one of [`LAYERS`].
pub fn reproduce(layer: &str, stored: &[u8], decoded: &[u8]) -> Option<Outcome> {
    Some(match layer {
        "asba" => asba_layer(stored, decoded),
        "pack" => pack_layer(stored, decoded),
        "rle!" => rle_layer(stored, decoded),
        "lmpk" | "lmp2" => lmp_layer(stored, decoded),
        "1ozl" => lzo1_layer(stored, decoded),
        _ => return None,
    })
}

/// Decode the stored file `stored` of layer `layer` (each wrapper's own decoder; a
/// `PACK` part to its own bytes, `RLE!` blocks back to back), or `None` when `layer` is
/// not one of [`LAYERS`].
pub fn decode(layer: &str, stored: &[u8]) -> Option<crate::Result<Vec<u8>>> {
    Some(match layer {
        "asba" => asba::decode(stored),
        "pack" => pack::PackFile::parse(stored).and_then(|f| f.decode()),
        "rle!" => rle::RleFile::parse(stored).and_then(|f| {
            let mut d = Vec::new();
            for b in &f.blocks {
                d.extend_from_slice(&b.decode()?);
            }
            Ok(d)
        }),
        "lmpk" | "lmp2" => lmp::decode(stored),
        "1ozl" => lzo1::decode(stored),
        _ => return None,
    })
}

fn unparsed(e: impl core::fmt::Display) -> Outcome {
    Outcome::pass(Reason::Unparsed, e.to_string())
}

fn asba_layer(stored: &[u8], decoded: &[u8]) -> Outcome {
    let rules = asba::SHIPPED_RULES;
    Outcome::first_exact(stored, [(rules.name(), asba::encode(decoded).ok())])
}

fn pack_layer(stored: &[u8], decoded: &[u8]) -> Outcome {
    let f = match pack::PackFile::parse(stored) {
        Ok(f) => f,
        Err(e) => return unparsed(e),
    };
    let rules = pack::SHIPPED_RULES;
    let again = nds_compress::lz::encode(decoded, rules).ok().map(|stream| {
        pack::PackFile {
            stream,
            ..f.clone()
        }
        .to_bytes()
    });
    Outcome::first_exact(stored, [(rules.name(), again)])
}

fn rle_layer(stored: &[u8], decoded: &[u8]) -> Outcome {
    let f = match rle::RleFile::parse(stored) {
        Ok(f) => f,
        Err(e) => return unparsed(e),
    };
    let again = f.reencode_from(decoded).ok().map(|g| g.to_bytes());
    Outcome::first_exact(stored, [("shipped".to_string(), again)])
}

fn lmp_layer(stored: &[u8], decoded: &[u8]) -> Outcome {
    let f = match lmp::LmpFile::parse(stored) {
        Ok(f) => f,
        Err(e) => return unparsed(e),
    };
    let header = &stored[..stored.len() - f.stream.len()];
    let wrap = |bytes: Vec<u8>, variant: String| {
        let mut v = header.to_vec();
        v.extend_from_slice(&bytes);
        Outcome::Exact { bytes: v, variant }
    };
    match f.kind {
        lmp::Kind::Zlib => match nds_compress::deflate::reproduce(&f.stream, decoded) {
            Outcome::Exact { bytes, variant } => wrap(bytes, variant),
            p => p,
        },
        lmp::Kind::Lzma => {
            // The shipped streams come from the LZMA SDK reference encoder at the
            // properties the header carries and its tools' other defaults; a
            // registered engine is tried after it.
            let mut candidates = vec![(
                LZMA_SDK_VARIANT.to_string(),
                nds_lzma::Params::from_props(f.props, f.dictionary)
                    .and_then(|p| nds_lzma::encode(decoded, &p)),
            )];
            if let Some(e) = lzma_engine() {
                candidates.push((e.name().to_string(), e.lzma(decoded, f.props, f.dictionary)));
            }
            match Outcome::first_exact(&f.stream, candidates) {
                Outcome::Exact { bytes, variant } => wrap(bytes, variant),
                p => p,
            }
        }
    }
}

fn lzo1_layer(stored: &[u8], decoded: &[u8]) -> Outcome {
    if let Err(e) = lzo1::Lzo1File::parse(stored) {
        return unparsed(e);
    }
    let wrap = |stream: Vec<u8>| {
        lzo1::Lzo1File {
            decoded_size: decoded.len() as u32,
            stream,
        }
        .to_bytes()
    };
    // The shipped parse first; the others are only built when it differs.
    let candidates = core::iter::once_with(|| {
        let s = lzo1::encode_stream(decoded);
        (LZO1X_SHIPPED_VARIANT.to_string(), Some(wrap(s)))
    })
    .chain(core::iter::once_with(|| {
        let s = lzo1::encode_stream_lzo1x_1(decoded);
        (LZO1X_1_VARIANT.to_string(), Some(wrap(s)))
    }))
    .chain(
        lzo1x_engine()
            .into_iter()
            .map(|e| (e.name().to_string(), e.lzo1x(decoded).map(wrap))),
    );
    Outcome::first_exact(stored, candidates)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::prelude::*;

    fn exact(o: Option<Outcome>, stored: &[u8]) {
        match o {
            Some(Outcome::Exact { bytes, .. }) => assert_eq!(bytes, stored),
            o => panic!("not reproduced: {o:?}"),
        }
    }

    #[test]
    fn shipped_policies_reproduce_their_own_streams() {
        let d: Vec<u8> = (0..5000u32).map(|i| ((i % 97) ^ (i / 300)) as u8).collect();
        let a = asba::encode(&d).unwrap();
        exact(reproduce("asba", &a, &d), &a);
        let mut p = pack::PackFile::encode(&d).unwrap();
        p.zero_tail = 3;
        let p = p.to_bytes();
        exact(reproduce("pack", &p, &d), &p);
        let r = rle::RleFile {
            blocks: vec![rle::Block::encode(&d, 0).unwrap()],
            final_pad: false,
            align: 2,
        }
        .to_bytes();
        exact(reproduce("rle!", &r, &d), &r);
        assert!(reproduce("lz10", &a, &d).is_none());
    }

    #[test]
    fn unreproduced_streams_say_why() {
        let d = b"abcabcabcabc".repeat(40);
        // A PACK stream from another rule set: not the shipped policy.
        let other = nds_compress::lz::encode(
            &d,
            nds_compress::lz::Rules {
                min_distance: 1,
                tie: nds_compress::lz::Tie::Nearest,
            },
        )
        .unwrap();
        let mut f = pack::PackFile::encode(&d).unwrap();
        f.zero_tail = 0;
        let shipped = f.stream.clone();
        f.stream = other;
        if f.stream != shipped {
            let Some(Outcome::PassThrough(p)) = reproduce("pack", &f.to_bytes(), &d) else {
                panic!("expected a pass-through");
            };
            assert_eq!(p.reason, Reason::NoPolicyMatch);
        }
        let z = lzo1::Lzo1File::encode(&d).to_bytes();
        exact(reproduce("1ozl", &z, &d), &z);
        let g = lzo1::Lzo1File {
            decoded_size: d.len() as u32,
            stream: lzo1::encode_stream_lzo1x_1(&d),
        }
        .to_bytes();
        match reproduce("1ozl", &g, &d) {
            Some(Outcome::Exact { variant, .. }) => {
                let want = if g == z {
                    LZO1X_SHIPPED_VARIANT
                } else {
                    LZO1X_1_VARIANT
                };
                assert_eq!(variant, want);
            }
            o => panic!("LZO1X-1 stream not reproduced: {o:?}"),
        }
        let mut s = lzo1::Lzo1File::encode(&d);
        s.stream = lzo1::encode_stream_lzo1x_1(&d[..d.len() - 1]);
        let bad = s.to_bytes();
        assert!(matches!(
            reproduce("1ozl", &bad, &d),
            Some(Outcome::PassThrough(_))
        ));
    }
}
