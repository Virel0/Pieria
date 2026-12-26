//! Vector instructions for the two filters (`docs/decisions/simd.md`), each beside its twin in
//! [`crate::plain`]: the twin is what every other processor runs, and what the tests and the
//! `scale` fuzz target compare these with, bit for bit.
//!
//! The only `unsafe` here is calling a function compiled for some instructions right after
//! checking at run time that the processor has them, and loads and stores of whole arrays. The
//! functions take slices and integers, never pointers.
//!
//! - **Down** ([`down`]): eight columns at once in 16-bit lanes, multiplied and added into 32
//!   bits, two rows at a time on x86-64.
//! - **Across** ([`across`]): eight taps of a sample at a time, multiplied and added in pairs
//!   into 32 bits, and four samples' sums added up together. [`across_deep`] keeps 14 bits.
//! - **Mix** ([`mix`]): eight samples of three rows at once, multiplied and added in pairs into
//!   32 bits.
//! - **Places** ([`places`]) and **SDR** ([`sdr`]), tone mapping's: the same sums as places in the
//!   table of light, and then light as BT.709's in 32-bit floats, four or eight samples at once.
//!
//! No sum leaves its 32 bits: samples have at most 14 bits, and a filter's weights add up to at
//! most 2^14, those above zero to less than a fifth more, which leaves rows filtered down within
//! 16 bits too.

use crate::plain::{self, Mix};
use crate::taps::Taps;
use crate::tone::{Lanes, Light};

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "aarch64")]
use aarch64 as vector;
#[cfg(target_arch = "x86_64")]
mod x86;
#[cfg(target_arch = "x86_64")]
use x86 as vector;

/// Instructions the processor was found to have: the proof the functions of the architecture
/// files need before they run. Its field is private to this module and only [`level`] and
/// [`sets`] make one, each after checking the processor at run time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Level(Kind);

/// The instruction sets the module has code for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The twins, which every processor runs.
    Scalar,
    /// aarch64's NEON or x86-64's SSE4.1.
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    Vector,
}

/// The best instructions the processor has. The standard library looks once and remembers.
pub(crate) fn level() -> Level {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return Level(Kind::Vector);
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sse4.1") {
        return Level(Kind::Vector);
    }
    Level(Kind::Scalar)
}

/// Every level the processor can run, the twins first: for the tests and the fuzz target,
/// which compare each with the twins.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn sets() -> Vec<Level> {
    let mut out = vec![Level(Kind::Scalar)];
    if level() != Level(Kind::Scalar) {
        out.push(level());
    }
    out
}

/// [`plain::down`] with the instructions of `at`.
pub(crate) fn down(at: Level, rows: &[&[u8]], weights: &[i16], depth: u8, out: &mut [i16]) {
    match at.0 {
        Kind::Scalar => plain::down(0, rows, weights, depth, out),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::down(rows, weights, depth, out),
    }
}

/// [`plain::across`] with the instructions of `at`.
pub(crate) fn across(at: Level, row: &[i16], taps: &Taps, bias: i32, out: &mut [u8]) {
    match at.0 {
        Kind::Scalar => plain::across(0, row, taps, bias, out),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::across(row, taps, bias, out),
    }
}

/// [`plain::across_deep`] with the instructions of `at`.
pub(crate) fn across_deep(at: Level, row: &[i16], taps: &Taps, out: &mut [i16]) {
    match at.0 {
        Kind::Scalar => plain::across_deep(0, row, taps, out),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::across_deep(row, taps, out),
    }
}

/// [`plain::mix`] with the instructions of `at`.
pub(crate) fn mix(at: Level, rows: [&[i16]; 3], by: &Mix, out: &mut [u8]) {
    match at.0 {
        Kind::Scalar => plain::mix(0, rows, by, out),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::mix(rows, by, out),
    }
}

/// [`plain::places`] with the instructions of `at`.
pub(crate) fn places(at: Level, samples: &[Lanes<i16>; 3], by: &Mix, out: &mut Lanes<u16>) {
    match at.0 {
        Kind::Scalar => plain::places(samples, by, out),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::places(samples, by, out),
    }
}

/// [`plain::sdr`] with the instructions of `at`.
pub(crate) fn sdr(
    at: Level,
    rgb: &[Lanes<f32>; 3],
    grey: (&Lanes<f32>, &[Lanes<f32>; 2]),
    light: &Light,
    out: &mut [Lanes<u16>; 3],
) {
    match at.0 {
        Kind::Scalar => plain::sdr(rgb, grey, light, out),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::sdr(rgb, grey, light, out),
    }
}
