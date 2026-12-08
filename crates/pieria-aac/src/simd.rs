//! SBR's frame decode, parametric stereo included, and the loops it keeps out of line so that
//! the compiler vectorizes them, compiled a second time for AVX2, where a benchmark showed a
//! gain (`docs/decisions/simd.md`), beside their twins, the same Rust code compiled for every
//! x86-64 processor, which every other processor runs and which tests and the `aac_twins` fuzz
//! target compare them with, bit for bit.
//!
//! The code is the same; only the instructions the compiler may pick differ: AVX2's wider
//! registers for the filter banks' window sums, the copies' whitening and their predictions'
//! sums in 64-bit floats, and the adjustment's runs. The compiler neither reorders
//! floating-point arithmetic nor fuses a multiplication with an addition unless asked, and
//! isn't asked here (no FMA), so both give the same bits.
//!
//! - **A frame** ([`Element::frame_inlined`]): SBR's decode of one frame, with parametric
//!   stereo where it has it.
//! - **The loops kept out of line**: the analysis bank's window sums ([`qmf::fold_inlined`]),
//!   the synthesis bank's ([`Synthesis::windowed_inlined`]), the copies' whitening
//!   ([`whiten::whiten_inlined`]) and their predictions' sums ([`whiten::sums_inlined`]), and
//!   the adjustment of a run of subbands ([`slot::adjust_run_inlined`]), each compiled alone,
//!   as its twin is. The frame compiled for AVX2 calls their AVX2 copies through the functions
//!   here, which check the processor again; the twin calls the twins directly (`WIDE` false),
//!   so a processor without AVX2 runs the code it ran before.
//!
//! The only `unsafe` is calling those functions right after checking at run time that the
//! processor has the instructions.

#[cfg(target_arch = "x86_64")]
mod x86;

use crate::sbr::Element;
use crate::sbr::adjust::slot::{self, Levels};
use crate::sbr::qmf::{self, Complex, SUBBANDS, Synthesis};
use crate::sbr::whiten::{self, COLUMN, Lanes};

/// Whether this processor runs the code for wider instructions.
pub(crate) fn wide() -> bool {
    #[cfg(target_arch = "x86_64")]
    return x86::has_avx2();
    #[allow(unreachable_code)]
    false
}

/// [`Element::frame`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn sbr_frame(element: &mut Element, fill: Option<&[u8]>, core: &[f32], out: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        unsafe { x86::sbr_frame(element, fill, core, out) };
        return;
    }
    element.frame_inlined::<false>(fill, core, out);
}

/// [`qmf::fold_inlined`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn fold(backwards: &[f32], span: &[f32]) -> [f32; 64] {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        return unsafe { x86::fold(backwards, span) };
    }
    qmf::fold_inlined(backwards, span)
}

/// [`Synthesis::windowed_inlined`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn windowed(bank: &Synthesis) -> [f32; SUBBANDS] {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        return unsafe { x86::windowed(bank) };
    }
    bank.windowed_inlined()
}

/// [`whiten::whiten_inlined`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn whiten(out: &mut [Complex], x: (&[Complex], &[Complex], &[Complex]), c: [&[f32]; 4]) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        unsafe { x86::whiten(out, x, c) };
        return;
    }
    whiten::whiten_inlined(out, x, c);
}

/// [`whiten::sums_inlined`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn sums(re: &[Lanes; COLUMN], im: &[Lanes; COLUMN]) -> [[Lanes; 2]; 5] {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        return unsafe { x86::sums(re, im) };
    }
    whiten::sums_inlined(re, im)
}

/// [`slot::adjust_run_inlined`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn adjust_run(
    x: &mut [Complex],
    levels: Levels<'_>,
    table: &[[f32; 2]],
    turns: &[[f32; 2]],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        unsafe { x86::adjust_run(x, levels, table, turns) };
        return;
    }
    slot::adjust_run_inlined(x, levels, table, turns);
}

#[cfg(test)]
mod tests;
