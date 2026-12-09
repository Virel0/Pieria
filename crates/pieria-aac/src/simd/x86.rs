//! x86-64: AVX2, which many x86-64 processors lack, checked for at run time.
//!
//! Each function here is a safe one compiled for AVX2 (`*_avx2`), which only code compiled for
//! AVX2 may call without `unsafe`, behind an `unsafe` one for the rest, whose caller checks
//! first.

use crate::Decoder;
use crate::ps::decorrelate::Decorrelator;
use crate::ps::hybrid::MAX_HYBRID;
use crate::sbr::Element;
use crate::sbr::adjust::slot::{self, Levels};
use crate::sbr::qmf::{self, Complex, Kernel, LOW, PERIOD, SUBBANDS, Synthesis};
use crate::sbr::whiten::{self, COLUMN, Lanes};

mod banks;
mod stereo;

/// Whether the processor has AVX2, the instruction set the functions here are compiled for.
pub(super) fn has_avx2() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}

/// [`Element::frame_inlined`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn sbr_frame(
    element: &mut Element,
    fill: Option<&[u8]>,
    core: &[f32],
    out: &mut [f32],
) {
    // SAFETY: the caller made sure the processor has AVX2, all `sbr_frame_avx2` is compiled for.
    unsafe { sbr_frame_avx2(element, fill, core, out) }
}

#[target_feature(enable = "avx2")]
fn sbr_frame_avx2(element: &mut Element, fill: Option<&[u8]>, core: &[f32], out: &mut [f32]) {
    element.frame_inlined::<true>(fill, core, out);
}

/// [`qmf::fold_inlined`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn fold(backwards: &[f32], span: &[f32]) -> [f32; 64] {
    // SAFETY: the caller made sure the processor has AVX2, all `fold_avx2` is compiled for.
    unsafe { fold_avx2(backwards, span) }
}

#[target_feature(enable = "avx2")]
fn fold_avx2(backwards: &[f32], span: &[f32]) -> [f32; 64] {
    qmf::fold_inlined(backwards, span)
}

/// [`Synthesis::windowed_inlined`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn windowed(bank: &Synthesis) -> [f32; SUBBANDS] {
    // SAFETY: the caller made sure the processor has AVX2, all `windowed_avx2` is compiled for.
    unsafe { windowed_avx2(bank) }
}

#[target_feature(enable = "avx2")]
fn windowed_avx2(bank: &Synthesis) -> [f32; SUBBANDS] {
    bank.windowed_inlined()
}

/// [`whiten::whiten_inlined`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn whiten(
    out: &mut [Complex],
    x: (&[Complex], &[Complex], &[Complex]),
    c: [&[f32]; 4],
) {
    // SAFETY: the caller made sure the processor has AVX2, all `whiten_avx2` is compiled for.
    unsafe { whiten_avx2(out, x, c) }
}

#[target_feature(enable = "avx2")]
fn whiten_avx2(out: &mut [Complex], x: (&[Complex], &[Complex], &[Complex]), c: [&[f32]; 4]) {
    whiten::whiten_inlined(out, x, c);
}

/// [`whiten::sums_inlined`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn sums(re: &[Lanes; COLUMN], im: &[Lanes; COLUMN]) -> [[Lanes; 2]; 5] {
    // SAFETY: the caller made sure the processor has AVX2, all `sums_avx2` is compiled for.
    unsafe { sums_avx2(re, im) }
}

#[target_feature(enable = "avx2")]
fn sums_avx2(re: &[Lanes; COLUMN], im: &[Lanes; COLUMN]) -> [[Lanes; 2]; 5] {
    whiten::sums_inlined(re, im)
}

/// [`slot::adjust_run_inlined`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn adjust_run(
    x: &mut [Complex],
    levels: Levels<'_>,
    table: &[[f32; 2]],
    turns: &[[f32; 2]],
) {
    // SAFETY: the caller made sure the processor has AVX2, all `adjust_run_avx2` is compiled for.
    unsafe { adjust_run_avx2(x, levels, table, turns) }
}

#[target_feature(enable = "avx2")]
fn adjust_run_avx2(x: &mut [Complex], levels: Levels<'_>, table: &[[f32; 2]], turns: &[[f32; 2]]) {
    slot::adjust_run_inlined(x, levels, table, turns);
}

/// The analysis bank's modulation of one slot, written in AVX2 instructions.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn analysis(folded: &[f32; 64], kernel: &Kernel) -> [Complex; LOW] {
    // SAFETY: the caller made sure the processor has AVX2, all `banks::analysis` is compiled for.
    unsafe { banks::analysis(folded, kernel) }
}

/// The synthesis bank's modulation of one slot, written in AVX2 instructions.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn synthesis(slot: &[Complex; SUBBANDS], kernel: &Kernel, v: &mut [f32; PERIOD]) {
    // SAFETY: the caller made sure the processor has AVX2, all `banks::synthesis` is compiled for.
    unsafe { banks::synthesis(slot, kernel, v) }
}

/// Parametric stereo's mixing of one slot's lanes, written in AVX2 instructions.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn ps_mix<const N: usize>(
    from: &[[f32; N]; 8],
    span: &[[f32; N]; 8],
    t: f32,
    signals: (&[Complex; N], &[Complex; N]),
    out: [&mut [Complex; N]; 2],
) {
    // SAFETY: the caller made sure the processor has AVX2, all `stereo::mix` is compiled for.
    unsafe { stereo::mix(from, span, t, signals, out) }
}

/// [`Decorrelator::slots_inlined`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn decorrelate(
    d: &mut Decorrelator,
    hybrid: &[[Complex; MAX_HYBRID]],
    subbands: &[[Complex; SUBBANDS]],
    out_hybrid: &mut [[Complex; MAX_HYBRID]],
    out_subbands: &mut [[Complex; SUBBANDS]],
) {
    // SAFETY: the caller made sure the processor has AVX2, all `decorrelate_avx2` is compiled
    // for.
    unsafe { decorrelate_avx2(d, hybrid, subbands, out_hybrid, out_subbands) }
}

#[target_feature(enable = "avx2")]
fn decorrelate_avx2(
    d: &mut Decorrelator,
    hybrid: &[[Complex; MAX_HYBRID]],
    subbands: &[[Complex; SUBBANDS]],
    out_hybrid: &mut [[Complex; MAX_HYBRID]],
    out_subbands: &mut [[Complex; SUBBANDS]],
) {
    d.slots_inlined(hybrid, subbands, out_hybrid, out_subbands);
}

/// [`Decoder::spectra_on`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn spectra(decoder: &mut Decoder) {
    // SAFETY: the caller made sure the processor has AVX2, all `spectra_avx2` is compiled for.
    unsafe { spectra_avx2(decoder) }
}

#[target_feature(enable = "avx2")]
fn spectra_avx2(decoder: &mut Decoder) {
    decoder.spectra_on::<true>();
}

/// [`Decoder::synthesize_on`] with AVX2.
///
/// # Safety
///
/// The processor must have AVX2, as [`has_avx2`] checks.
#[inline]
pub(super) unsafe fn synthesize(decoder: &mut Decoder) {
    // SAFETY: the caller made sure the processor has AVX2, all `synthesize_avx2` is compiled
    // for.
    unsafe { synthesize_avx2(decoder) }
}

#[target_feature(enable = "avx2")]
fn synthesize_avx2(decoder: &mut Decoder) {
    decoder.synthesize_on::<true>();
}
