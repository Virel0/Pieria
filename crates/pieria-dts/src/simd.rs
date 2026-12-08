//! The synthesis filter bank compiled a second time for wider instructions, where a benchmark
//! showed a gain (`docs/decisions/simd.md`), beside its twin, the same Rust code compiled for
//! every x86-64 processor, which every other processor runs and which tests and the
//! `dts_twins` fuzz target compare it with, bit for bit.
//!
//! The code is the same; only the instructions the compiler may pick differ. The compiler
//! neither reorders floating-point arithmetic nor fuses a multiplication with an addition
//! unless asked, and isn't asked here (no FMA), so both give the same bits:
//!
//! - **The synthesis filter bank** (ETSI TS 102 114, C.3.6 and D.8):
//!   [`crate::filter::Synthesis::run_scalar`], its cosine modulation and its 512 taps, with
//!   AVX2, which vectorizes them eight lanes at a time instead of SSE2's four.
//!
//! The only `unsafe` is calling it right after checking at run time that the processor has
//! the instructions.

#[cfg(target_arch = "x86_64")]
mod x86;

use crate::filter::{BANDS, Modulation, Synthesis};

/// Whether this processor runs the code for wider instructions.
pub(crate) fn wide() -> bool {
    #[cfg(target_arch = "x86_64")]
    return x86::has_avx2();
    #[allow(unreachable_code)]
    false
}

/// [`Synthesis::run`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn synthesis(
    bank: &mut Synthesis,
    m: &Modulation,
    perfect: bool,
    slots: &[[f32; BANDS]],
    scale: f32,
    out: &mut [f32],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        unsafe { x86::synthesis(bank, m, perfect, slots, scale, out) };
        return;
    }
    bank.run_scalar(m, perfect, slots, scale, out);
}

#[cfg(test)]
mod tests;
