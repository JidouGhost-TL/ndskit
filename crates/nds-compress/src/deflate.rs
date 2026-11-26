//! zlib streams (RFC 1950) at rebuild level 2, behind a pluggable deflate engine.
//!
//! Shipped zlib streams come from a particular zlib release at particular parameters,
//! and only an engine that reproduces that release's deflate gives the stored bytes.
//! No such engine is chosen for this crate yet, so the engine is a hook: a caller
//! registers one with [`set_engine`] and [`reproduce`] then asks it for every
//! parameter set the stream's header allows. Without an engine, [`reproduce`] tries
//! formatkit's own encoder (which matches some streams) and otherwise reports
//! [`Reason::EngineNotSelected`] with the header's parameters, so the stream is carried
//! as stored and counted as such.
//!
//! The header gives the window (`CINFO + 8` bits) and a compression-level class
//! (`FLEVEL`, RFC 1950 section 2.2: zlib writes 0 for levels 0–1, 1 for 2–5, 2 for 6,
//! 3 for 7–9); the memory level is not recorded.
#[allow(unused_imports)]
use crate::prelude::*;

#[cfg(feature = "std")]
use std::sync::OnceLock;

use crate::reproduce::{Outcome, Reason};

/// One zlib parameter set (`deflateInit2`'s level, windowBits, memLevel; the default
/// strategy).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZlibParams {
    pub level: u8,
    pub window_bits: u8,
    pub mem_level: u8,
}

impl ZlibParams {
    /// Short name for logs (`zlib-l9-w15-m8`).
    pub fn name(self) -> String {
        format!(
            "zlib-l{}-w{}-m{}",
            self.level, self.window_bits, self.mem_level
        )
    }
}

/// A deflate engine that writes one release's zlib streams.
pub trait DeflateEngine: Send + Sync {
    /// The engine and release, for logs.
    fn name(&self) -> &str;
    /// The complete zlib stream (header, deflate data, Adler-32) for `data` at
    /// `params`, or `None` when the engine does not cover those parameters.
    fn zlib(&self, data: &[u8], params: ZlibParams) -> Option<Vec<u8>>;
}

#[cfg(feature = "std")]
static ENGINE: OnceLock<Box<dyn DeflateEngine>> = OnceLock::new();

/// Register the process-wide deflate engine; fails (returning it) when one is set.
///
/// Needs the `std` feature (the registry is a `std::sync::OnceLock`); without it no
/// engine is registered and [`engine`] is always `None`.
#[cfg(feature = "std")]
pub fn set_engine(engine: Box<dyn DeflateEngine>) -> Result<(), Box<dyn DeflateEngine>> {
    ENGINE.set(engine)
}

/// The registered engine, if any.
pub fn engine() -> Option<&'static dyn DeflateEngine> {
    #[cfg(feature = "std")]
    return ENGINE.get().map(|b| b.as_ref());
    #[cfg(not(feature = "std"))]
    None
}

/// The window bits and the levels a zlib header allows, most likely level first, or
/// `None` for a header that is not a valid deflate zlib header.
pub fn header_params(stored: &[u8]) -> Option<(u8, &'static [u8])> {
    let (cmf, flg) = (*stored.first()?, *stored.get(1)?);
    if cmf & 0x0F != 8 || cmf >> 4 > 7 || (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0 {
        return None;
    }
    let levels: &'static [u8] = match flg >> 6 {
        0 => &[1, 0],
        1 => &[5, 4, 3, 2],
        2 => &[6],
        _ => &[9, 8, 7],
    };
    Some(((cmf >> 4) + 8, levels))
}

/// Every parameter set the header allows, most likely first (memLevel 8, zlib's
/// default, before 9).
pub fn candidate_params(stored: &[u8]) -> Vec<ZlibParams> {
    let Some((window_bits, levels)) = header_params(stored) else {
        return Vec::new();
    };
    let mut v = Vec::new();
    for mem_level in [8, 9] {
        for &level in levels {
            v.push(ZlibParams {
                level,
                window_bits,
                mem_level,
            });
        }
    }
    v
}

/// Reproduce the stored zlib stream `stored` from its decoded bytes.
pub fn reproduce(stored: &[u8], data: &[u8]) -> Outcome {
    let fk = formatkit_codec::zlib_compress(data);
    if fk == stored {
        return Outcome::Exact {
            bytes: fk,
            variant: "formatkit".into(),
        };
    }
    let Some((window_bits, levels)) = header_params(stored) else {
        return Outcome::pass(Reason::Unparsed, "not a zlib header");
    };
    let Some(e) = engine() else {
        return Outcome::pass(
            Reason::EngineNotSelected,
            format!("no deflate engine registered; header window {window_bits}, levels {levels:?}"),
        );
    };
    let candidates = candidate_params(stored)
        .into_iter()
        .map(|p| (format!("{} {}", e.name(), p.name()), e.zlib(data, p)));
    Outcome::first_exact(stored, candidates)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn header_classes() {
        assert_eq!(header_params(&[0x78, 0xDA]), Some((15, &[9u8, 8, 7][..])));
        assert_eq!(header_params(&[0x78, 0x9C]), Some((15, &[6u8][..])));
        assert_eq!(header_params(&[0x78, 0x01]), Some((15, &[1u8, 0][..])));
        assert_eq!(header_params(&[0x58, 0x85]), Some((13, &[6u8][..])));
        assert_eq!(header_params(&[0x78, 0x00]), None);
        assert_eq!(candidate_params(&[0x78, 0x5E]).len(), 8);
    }

    #[test]
    fn without_an_engine_the_stream_is_carried() {
        let data = b"hello hello hello hello".repeat(10);
        let fk = formatkit_codec::zlib_compress(&data);
        assert!(matches!(reproduce(&fk, &data), Outcome::Exact { .. }));
        let mut other = fk.clone();
        other[1] = if fk[1] == 0xDA { 0x9C } else { 0xDA };
        if engine().is_none() {
            let Outcome::PassThrough(p) = reproduce(&other, &data) else {
                panic!("expected a pass-through");
            };
            assert_eq!(p.reason, Reason::EngineNotSelected);
        }
    }
}
