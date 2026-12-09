//! The decoder's two busiest loops compiled a second time for wider instructions, where a
//! benchmark showed a gain (`docs/decisions/simd.md`), each beside its twin, the same Rust
//! code compiled for every x86-64 processor, which every other processor runs and which tests
//! and the `ac3_twins` fuzz target compare it with, bit for bit.
//!
//! The code is the same; only the instructions the compiler may pick differ. The compiler
//! neither reorders floating-point arithmetic nor fuses a multiplication with an addition
//! unless asked, and isn't asked here (no FMA), so both give the same bits:
//!
//! - **The inverse transform** (ETSI TS 102 366, 6.9.4): [`crate::imdct::Imdct::run_scalar`]
//!   with AVX2, which vectorizes its FFT stages and windowing eight lanes at a time instead of
//!   SSE2's four. Its 512-point transform up to the windowing, the one nearly every block
//!   takes, is written out in AVX2 instructions instead (`x86/long.rs`), since the compiler
//!   left most of its time in moving values between arrays: each value takes the twin's
//!   operations (`Imdct::long_one` on `crate::fft::Fft`) in the twin's order, so it gives the
//!   same bits too; only where values sit in registers differs.
//! - **Mantissas** (6.3), where the frame surely holds every bit they can take:
//!   [`crate::mantissa::read_bins`] with AVX2, BMI1 and BMI2, whose shifts by a count in any
//!   register take one instruction each.
//!
//! The only `unsafe` is calling those functions right after checking at run time that the
//! processor has the instructions: the code written in AVX2 instructions loads and stores
//! through arrays, with no pointers.

#[cfg(target_arch = "x86_64")]
mod x86;

use pieria_core::Error;

use crate::allocation::BINS;
use crate::bits::Bits;
use crate::imdct::{BLOCK, Imdct, Long};
use crate::mantissa::{Dither, Groups};
use crate::state::Set;

/// Whether this processor runs the code for wider instructions.
pub(crate) fn wide() -> bool {
    #[cfg(target_arch = "x86_64")]
    return x86::has_avx2_bmi2();
    #[allow(unreachable_code)]
    false
}

/// [`Imdct::run`]: with AVX2 where the processor has it (and BMI1 and BMI2, checked as one),
/// else the twin.
#[inline]
pub(crate) fn imdct(
    t: &mut Imdct,
    x: &[f32; BLOCK],
    short: bool,
    delay: &mut [f32; BLOCK],
    out: &mut [f32],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2_bmi2() {
        // SAFETY: `has_avx2_bmi2` just said this processor has AVX2, BMI1 and BMI2.
        unsafe { x86::imdct(t, x, short, delay, out) };
        return;
    }
    t.run_scalar::<false>(x, short, delay, out);
}

/// The 512-point transform of `x` up to its windowing, leaving `y` in `re` and `im`, written
/// in AVX2 instructions where the processor has them, saying whether it ran; elsewhere the
/// caller runs the twin, `Imdct::long_one`.
#[inline]
pub(crate) fn long(x: &[f32; BLOCK], k: &Long, re: &mut [f32; 128], im: &mut [f32; 128]) -> bool {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2_bmi2() {
        // SAFETY: `has_avx2_bmi2` just said this processor has AVX2, BMI1 and BMI2.
        unsafe { x86::long(x, k, re, im) };
        return true;
    }
    let _ = (x, k, re, im);
    false
}

/// [`crate::mantissa::read`]'s mantissas, unchecked: with AVX2, BMI1 and BMI2 where the
/// processor has them, else the twin.
#[inline]
pub(crate) fn mantissas(
    r: &mut Bits<'_>,
    set: &Set,
    groups: &mut Groups,
    dither: Option<&mut Dither>,
    out: &mut [f32; BINS],
) -> Result<(), Error> {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2_bmi2() {
        // SAFETY: `has_avx2_bmi2` just said this processor has AVX2, BMI1 and BMI2.
        return unsafe { x86::mantissas(r, set, groups, dither, out) };
    }
    crate::mantissa::read_bins::<false>(r, set, groups, dither, out)
}

#[cfg(test)]
mod tests;
