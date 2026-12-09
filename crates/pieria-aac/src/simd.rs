//! HE-AAC's and AAC's busiest code for AVX2, where a benchmark showed a gain
//! (`docs/decisions/simd.md`), beside their twins, the plain Rust code every other processor
//! runs, which tests and the `aac_twins` fuzz target compare them with, bit for bit (any NaN
//! equal to any NaN). Two kinds:
//!
//! **The same Rust compiled a second time for AVX2.** Only the instructions the compiler may
//! pick differ: AVX2's wider registers for the loops it vectorizes. The compiler neither
//! reorders floating-point arithmetic nor fuses a multiplication with an addition unless
//! asked, and isn't asked here (no FMA), so both give the same bits.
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
//! - **Parametric stereo's decorrelation** ([`Decorrelator::slots_inlined`]), called from the
//!   frame, and **the core's spectra and synthesis** ([`Decoder::spectra_on`],
//!   [`Decoder::synthesize_on`]): dequantizing, joint stereo, temporal noise shaping,
//!   windowing and overlap.
//!
//! **Written out in AVX2 instructions** (`x86/banks.rs`, `x86/stereo.rs`), where the compiler
//! left most of the time in moving values between arrays: the filter banks' modulation of a
//! slot, its turns and 32-point FFTs, whose twin is `crate::sbr::qmf`'s on
//! `pieria_vorbis::Fft`, and parametric stereo's mixing of a slot, whose twin is
//! `crate::ps::mix`'s `Lanes::mix`. Each value takes its twin's operations in the twin's
//! order, so these give the same bits too; only where values sit in registers differs. The
//! frame compiled for AVX2 calls them; the twin never does.
//!
//! The only `unsafe` is calling the functions for AVX2 right after checking at run time that
//! the processor has the instructions: the code written in AVX2 instructions loads and stores
//! through arrays, with no pointers.

#[cfg(target_arch = "x86_64")]
mod x86;

use crate::Decoder;
use crate::ps::decorrelate::Decorrelator;
use crate::ps::hybrid::MAX_HYBRID;
use crate::sbr::Element;
use crate::sbr::adjust::slot::{self, Levels};
use crate::sbr::qmf::{self, Complex, Kernel, LOW, PERIOD, SUBBANDS, Synthesis};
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

/// The analysis bank's modulation of one slot's folded sums, written in AVX2 instructions,
/// where the processor has them; None elsewhere, where the caller runs the twin,
/// `Analysis::modulate` (`crate::sbr::qmf`).
#[inline]
pub(crate) fn analysis(folded: &[f32; 64], kernel: &Kernel) -> Option<[Complex; LOW]> {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        return Some(unsafe { x86::analysis(folded, kernel) });
    }
    let _ = (folded, kernel);
    None
}

/// The synthesis bank's modulation of one slot's subbands into `v`, written in AVX2
/// instructions, where the processor has them, saying whether it ran; elsewhere the caller
/// runs the twin, `modulate` (`crate::sbr::qmf`).
#[inline]
pub(crate) fn synthesis(
    slot: &[Complex; SUBBANDS],
    kernel: &Kernel,
    v: &mut [f32; PERIOD],
) -> bool {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        unsafe { x86::synthesis(slot, kernel, v) };
        return true;
    }
    let _ = (slot, kernel, v);
    false
}

/// Parametric stereo's mixing of one slot's `N` lanes, a multiple of eight, `t` of the way
/// along their mixes' moves from `from` by `span`, into `left` and `right`, written in AVX2
/// instructions where the processor has them, saying whether it ran; elsewhere the caller
/// runs the twin, `Lanes::mix` (`crate::ps::mix`).
#[inline]
pub(crate) fn ps_mix<const N: usize>(
    (from, span): (&[[f32; N]; 8], &[[f32; N]; 8]),
    t: f32,
    signals: (&[Complex; N], &[Complex; N]),
    out: [&mut [Complex; N]; 2],
) -> bool {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        unsafe { x86::ps_mix(from, span, t, signals, out) };
        return true;
    }
    let _ = (from, span, t, signals, out);
    false
}

/// [`Decoder::spectra_on`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn spectra(decoder: &mut Decoder) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        unsafe { x86::spectra(decoder) };
        return;
    }
    decoder.spectra_on::<false>();
}

/// [`Decoder::synthesize_on`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn synthesize(decoder: &mut Decoder) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        unsafe { x86::synthesize(decoder) };
        return;
    }
    decoder.synthesize_on::<false>();
}

/// [`Decorrelator::slots_inlined`]: with AVX2 where the processor has it, else the twin.
#[inline]
pub(crate) fn decorrelate(
    d: &mut Decorrelator,
    hybrid: &[[Complex; MAX_HYBRID]],
    subbands: &[[Complex; SUBBANDS]],
    out_hybrid: &mut [[Complex; MAX_HYBRID]],
    out_subbands: &mut [[Complex; SUBBANDS]],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_avx2() {
        // SAFETY: `has_avx2` just said this processor has AVX2.
        unsafe { x86::decorrelate(d, hybrid, subbands, out_hybrid, out_subbands) };
        return;
    }
    d.slots_inlined(hybrid, subbands, out_hybrid, out_subbands);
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
