//! x86-64: AVX2, BMI1 and BMI2, which many x86-64 processors lack, checked for at run time.

use pieria_core::Error;

use crate::allocation::BINS;
use crate::bits::Bits;
use crate::imdct::{BLOCK, Imdct, Long};
use crate::mantissa::{Dither, Groups};
use crate::state::Set;

mod long;

/// Whether the processor has AVX2, BMI1 and BMI2, every instruction set the functions here are
/// compiled for.
pub(super) fn has_avx2_bmi2() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
        && std::arch::is_x86_feature_detected!("bmi1")
        && std::arch::is_x86_feature_detected!("bmi2")
}

/// [`Imdct::run_scalar`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, BMI1 and BMI2, as [`has_avx2_bmi2`] checks.
#[inline]
pub(super) unsafe fn imdct(
    t: &mut Imdct,
    x: &[f32; BLOCK],
    short: bool,
    delay: &mut [f32; BLOCK],
    out: &mut [f32],
) {
    // SAFETY: the caller made sure the processor has AVX2, all `imdct_avx2` is compiled for.
    unsafe { imdct_avx2(t, x, short, delay, out) }
}

#[target_feature(enable = "avx2")]
fn imdct_avx2(
    t: &mut Imdct,
    x: &[f32; BLOCK],
    short: bool,
    delay: &mut [f32; BLOCK],
    out: &mut [f32],
) {
    t.run_scalar::<true>(x, short, delay, out);
}

/// `crate::mantissa::read_bins` with AVX2, BMI1 and BMI2.
///
/// # Safety
///
/// The processor must have AVX2, BMI1 and BMI2, as [`has_avx2_bmi2`] checks.
#[inline]
pub(super) unsafe fn mantissas(
    r: &mut Bits<'_>,
    set: &Set,
    groups: &mut Groups,
    dither: Option<&mut Dither>,
    out: &mut [f32; BINS],
) -> Result<(), Error> {
    // SAFETY: the caller made sure the processor has AVX2, BMI1 and BMI2, all
    // `mantissas_avx2` is compiled for.
    unsafe { mantissas_avx2(r, set, groups, dither, out) }
}

#[target_feature(enable = "avx2,bmi1,bmi2")]
fn mantissas_avx2(
    r: &mut Bits<'_>,
    set: &Set,
    groups: &mut Groups,
    dither: Option<&mut Dither>,
    out: &mut [f32; BINS],
) -> Result<(), Error> {
    crate::mantissa::read_bins::<false>(r, set, groups, dither, out)
}

/// The 512-point transform up to its windowing, written in AVX2 instructions.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2_bmi2`] checks.
#[inline]
pub(super) unsafe fn long(x: &[f32; BLOCK], k: &Long, re: &mut [f32; 128], im: &mut [f32; 128]) {
    // SAFETY: the caller made sure the processor has AVX2, all `long::long` is compiled for.
    unsafe { long::long(x, k, re, im) }
}
