//! `f64` methods that `core` lacks, from `libm`, for builds without `std`.
//!
//! With `std` the inherent `f64` methods are used and this module is empty, so
//! the default build's results are unchanged. The prelude brings the trait into
//! scope, so call sites read the same either way.

#[cfg(not(feature = "std"))]
pub(crate) trait FloatExt {
    fn floor(self) -> f64;
    fn ceil(self) -> f64;
    fn round(self) -> f64;
    fn log10(self) -> f64;
    fn powf(self, n: f64) -> f64;
}

#[cfg(not(feature = "std"))]
impl FloatExt for f64 {
    fn floor(self) -> f64 {
        libm::floor(self)
    }
    fn ceil(self) -> f64 {
        libm::ceil(self)
    }
    fn round(self) -> f64 {
        libm::round(self)
    }
    fn log10(self) -> f64 {
        libm::log10(self)
    }
    fn powf(self, n: f64) -> f64 {
        libm::pow(self, n)
    }
}
