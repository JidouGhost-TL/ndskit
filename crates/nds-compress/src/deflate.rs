//! zlib streams (RFC 1950) at rebuild level 2, re-encoded by the historical zlib
//! release that made them.
//!
//! Shipped zlib streams come from a particular zlib release at particular parameters,
//! and only an engine that reproduces that release's deflate gives the stored bytes.
//! With the `std` feature, [`reproduce`] asks [zlib-historic](zlib_historic) to
//! identify the stream (`identify()`: profile, i.e. release class, plus level,
//! windowBits, memLevel and strategy, hinted by the header) and then re-encodes the
//! decoded bytes with `deflate()` at exactly those parameters. The variant name records
//! the profile and parameters (`zlib-historic stock (zlib 1.2.13..1.4) l9 w15 m8
//! default`), so the rebuild log is per-stream encoder metadata.
//!
//! The deflate engine stays pluggable at two levels: zlib-historic picks its built-in
//! engine per release class (its own deflate core for the Stock class, 1.2.13–1.4, and
//! the zlib 1.0.x class; the interim oxiarc engine as a fallback), and a caller may still register
//! its own [`DeflateEngine`] with [`set_engine`], tried after zlib-historic. A stream no
//! engine reproduces is carried as stored with [`Reason::EngineUnsupported`]; without `std`
//! there is no zlib-historic and it is [`Reason::EngineNotSelected`].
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

/// The zlib-historic parameters that reproduce `stored`, if its built-in engine
/// covers the stream's release class.
#[cfg(feature = "std")]
pub fn identify(stored: &[u8]) -> Option<zlib_historic::Params> {
    zlib_historic::identify(stored)
}

/// Log name of a zlib-historic parameter set:
/// `zlib-historic stock (zlib 1.2.13..1.4) l9 w15 m8 default`.
#[cfg(feature = "std")]
pub fn historic_name(p: &zlib_historic::Params) -> String {
    use zlib_historic::Strategy;
    let st = match p.strategy_value() {
        Strategy::Default => "default",
        Strategy::Filtered => "filtered",
        Strategy::HuffmanOnly => "huffman-only",
        Strategy::Rle => "rle",
        Strategy::Fixed => "fixed",
    };
    format!(
        "zlib-historic {} l{} w{} m{} {st}",
        p.profile_value(),
        p.level_value().get(),
        p.window_value(),
        p.mem_level_value()
    )
}

/// Reproduce the stored zlib stream `stored` from its decoded bytes.
pub fn reproduce(stored: &[u8], data: &[u8]) -> Outcome {
    let Some((window_bits, levels)) = header_params(stored) else {
        return Outcome::pass(Reason::Unparsed, "not a zlib header");
    };
    #[cfg(feature = "std")]
    if let Some(p) = identify(stored) {
        if let Ok(bytes) = zlib_historic::deflate(data, &p) {
            if bytes == stored {
                return Outcome::Exact {
                    bytes,
                    variant: historic_name(&p),
                };
            }
        }
    }
    let mut candidates = Vec::new();
    if let Some(e) = engine() {
        candidates.extend(
            candidate_params(stored)
                .into_iter()
                .map(|p| (format!("{} {}", e.name(), p.name()), e.zlib(data, p))),
        );
    }
    candidates.push(("formatkit".into(), Some(formatkit_codec::zlib_compress(data))));
    if let Outcome::Exact { bytes, variant } = Outcome::first_exact(stored, candidates) {
        return Outcome::Exact { bytes, variant };
    }
    #[cfg(feature = "std")]
    return Outcome::pass(
        Reason::EngineUnsupported,
        format!(
            "zlib-historic: no release class its built-in engine covers reproduces it \
             (header window {window_bits}, levels {levels:?})"
        ),
    );
    #[cfg(not(feature = "std"))]
    Outcome::pass(
        Reason::EngineNotSelected,
        format!("no deflate engine registered; header window {window_bits}, levels {levels:?}"),
    )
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

    #[cfg(feature = "std")]
    #[test]
    fn zlib_historic_reproduces_stock_streams() {
        let data = b"hello hello hello hello, zlib".repeat(40);
        for level in [1u8, 6, 9] {
            let p = zlib_historic::Params::zlib(zlib_historic::Level::new(level).unwrap());
            let z = zlib_historic::deflate(&data, &p).unwrap();
            let Outcome::Exact { bytes, variant } = reproduce(&z, &data) else {
                panic!("level {level} not reproduced");
            };
            assert_eq!(bytes, z);
            assert!(variant.starts_with("zlib-historic stock"), "{variant}");
            assert!(variant.ends_with(&format!("l{level} w15 m8 default")), "{variant}");
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn an_unreproducible_stream_is_carried_as_engine_unsupported() {
        // a valid zlib stream no zlib release writes: compressible data in two stored
        // blocks split at an arbitrary byte
        let data = b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_vec();
        let mut z = vec![0x78, 0xDA];
        for (i, part) in [&data[..7], &data[7..]].into_iter().enumerate() {
            z.push(u8::from(i == 1));
            z.extend_from_slice(&(part.len() as u16).to_le_bytes());
            z.extend_from_slice(&(!(part.len() as u16)).to_le_bytes());
            z.extend_from_slice(part);
        }
        z.extend_from_slice(&zlib_historic::checksum::adler32(&data).to_be_bytes());
        let Outcome::PassThrough(p) = reproduce(&z, &data) else {
            panic!("expected a pass-through");
        };
        assert_eq!(p.reason, Reason::EngineUnsupported);
    }
}
