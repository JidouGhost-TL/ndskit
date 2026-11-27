//! `f64` methods that `core` lacks, from `libm`, for builds without `std`.
//!
//! With `std` the inherent `f64` methods are used and this module is empty, so
//! the default build's results are unchanged. The prelude brings the trait into
//! scope, so call sites read the same either way.

#[cfg(not(feature = "std"))]
pub(crate) trait FloatExt {
    fn atan2(self, other: f64) -> f64;
    fn round(self) -> f64;
    fn sqrt(self) -> f64;
}

#[cfg(not(feature = "std"))]
impl FloatExt for f64 {
    fn atan2(self, other: f64) -> f64 {
        libm::atan2(self, other)
    }
    fn round(self) -> f64 {
        libm::round(self)
    }
    fn sqrt(self) -> f64 {
        libm::sqrt(self)
    }
}
