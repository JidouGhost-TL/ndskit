//! The `1OZL` engine tag's LZO1X token encoder.
//!
//! The parse itself is console- and engine-neutral (a clean-room reproduction of
//! liblzo2's LZO1X-999 level-9 encoder), so it lives in its own workspace crate,
//! [`lzo1x_999`]: nothing here is DS-specific. This module is only the map from the
//! `1OZL` engine tag's name onto that crate, kept so `nds_compress::lzo1x::encode` stays
//! the name every caller already uses.
pub use lzo1x_999::{encode_lzo1x_999 as encode, encode_lzo1x_999_traced as encode_traced, Trace};
