//! x86-64: SSE4.1, checked for at run time, and AVX2 where a function has code for it and
//! the processor has it ([`wide`]).

mod deblock;
pub(super) use deblock::deblock_eight;

use std::arch::x86_64::{
    __m128d, __m128i, _mm_add_epi32, _mm_add_pd, _mm_avg_epu16, _mm_loadu_pd, _mm_loadu_si128,
    _mm_mul_pd, _mm_or_si128, _mm_set1_pd, _mm_setzero_si128, _mm_storeu_pd, _mm_storeu_si128,
    _mm_subs_epu16, _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

/// Calls a function compiled for SSE4.1.
macro_rules! checked {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of SSE4.1, which only
        // `super::level` and `super::levels` make, after `is_x86_feature_detected!("sse4.1")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

#[cfg(any(test, feature = "twins"))]
thread_local! {
    /// Whether this thread's calls leave AVX2 alone ([`super::narrowly`]).
    pub(super) static NARROW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the processor has AVX2, for the functions with code for it, which a level of
/// SSE4.1 reaches.
#[inline]
pub(super) fn wide() -> bool {
    #[cfg(any(test, feature = "twins"))]
    if NARROW.get() {
        return false;
    }
    std::arch::is_x86_feature_detected!("avx2")
}

/// Calls a function compiled for AVX2.
macro_rules! checked_wide {
    ($call:expr) => {
        // SAFETY: this is reached only after `wide` said so, which is after
        // `is_x86_feature_detected!("avx2")` said the processor has it, and from a
        // function `super` calls for a level of SSE4.1; the function called needs nothing
        // else.
        unsafe { $call }
    };
}

/// [`super::wider`] on a processor with AVX2.
#[inline]
pub(super) fn wider<R>(f: impl FnOnce() -> R) -> R {
    #[target_feature(enable = "avx2")]
    fn run<R>(f: impl FnOnce() -> R) -> R {
        f()
    }
    checked_wide!(run(f))
}

/// [`super::quick_levels`] on a processor with AVX2; none on one without.
#[inline]
pub(super) fn quick_levels(
    quick: &crate::forward::Quick,
    block: &impl crate::forward::Differences,
    tx: usize,
    steps: &crate::forward::Steps,
    levels: &mut [i32],
    room: &mut crate::forward::Room,
) -> Option<crate::forward::Made> {
    wide().then(|| checked_wide!(quick.levels_widely(block, tx, steps, levels, room)))
}

/// [`super::inverse_onto`] on a processor with AVX2; none on one without.
#[inline]
pub(super) fn inverse_onto<T: crate::lean::Sample>(
    levels: crate::transform::lanes::fused::Turned<'_>,
    tx: usize,
    q: crate::transform::lanes::fused::Dequant,
    pred: &[T],
    recon: &mut [T],
) -> Option<bool> {
    use crate::transform::lanes::fused::inverse_widely;
    wide().then(|| checked_wide!(inverse_widely(levels, tx, q, pred, recon)))
}

mod blocks;
mod bytes;
mod cdef;
mod cdef_bytes;
pub(super) use blocks::{sad_block_narrow_sse41, sad_block_sse41};
pub(super) use bytes::sad_bytes;
mod quant;
pub(super) use quant::levels_sse41;
mod taps;
mod three;
pub(super) use taps::{along_bytes_sse41, along_sse41, down_bytes_sse41, down_sse41, part_sse41};
pub(super) use three::three;

/// [`super::matmul`] with SSE4.1.
pub(super) fn matmul_sse41(a: &[f64], b: &[f64], n: usize, out: &mut [f64]) {
    checked!(matmul_sse41_inner(a, b, n, out));
}

/// [`super::matmul`] with SSE4.1 (its SSE2 part): two outputs a register, up to 16 at a time.
#[target_feature(enable = "sse4.1")]
fn matmul_sse41_inner(a: &[f64], b: &[f64], n: usize, out: &mut [f64]) {
    match n {
        32 | 16 => matmul_sse41_lanes::<8>(a, b, n, out),
        8 => matmul_sse41_lanes::<4>(a, b, n, out),
        4 => matmul_sse41_lanes::<2>(a, b, n, out),
        _ => super::matmul_twin(a, b, n, out),
    }
}

/// [`matmul_sse41_inner`] with `R` registers of two outputs each, for `n` a multiple of
/// `2 R`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn matmul_sse41_lanes<const R: usize>(a: &[f64], b: &[f64], n: usize, out: &mut [f64]) {
    for (row, line) in a.chunks(n).zip(out.chunks_mut(n)).take(n) {
        for (j, part) in line.chunks_mut(2 * R).enumerate() {
            let mut acc: [__m128d; R] = [_mm_set1_pd(-0.0); R];
            for (k, &x) in row.iter().enumerate() {
                let at = k * n + j * 2 * R;
                let Some(y) = b.get(at..at + 2 * R) else {
                    continue;
                };
                let x = _mm_set1_pd(x);
                for (l, acc) in acc.iter_mut().enumerate() {
                    // SAFETY: `y` holds 2 R values, of which this reads 2 at 2 l < 2 R.
                    let v = unsafe { _mm_loadu_pd(y.as_ptr().add(2 * l)) };
                    *acc = _mm_add_pd(*acc, _mm_mul_pd(x, v));
                }
            }
            if part.len() == 2 * R {
                for (l, acc) in acc.iter().enumerate() {
                    // SAFETY: `part` holds 2 R values, of which this writes 2 at 2 l < 2 R.
                    unsafe { _mm_storeu_pd(part.as_mut_ptr().add(2 * l), *acc) };
                }
            }
        }
    }
}

/// Eight samples of 16 bits as a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_u16(v: &[u16; 8]) -> __m128i {
    // SAFETY: the array holds the 8 values read.
    unsafe { _mm_loadu_si128(v.as_ptr().cast::<__m128i>()) }
}

/// The absolute differences of the eight 16-bit lanes of `x` and `y`, without a sign, added
/// to the four 32-bit lanes of `acc` two by two.
#[inline]
#[target_feature(enable = "sse4.1")]
fn add_differences(acc: __m128i, x: __m128i, y: __m128i) -> __m128i {
    // One of the two saturating differences is the absolute difference, the other zero.
    let d = _mm_or_si128(_mm_subs_epu16(x, y), _mm_subs_epu16(y, x));
    let zero = _mm_setzero_si128();
    let pairs = _mm_add_epi32(_mm_unpacklo_epi16(d, zero), _mm_unpackhi_epi16(d, zero));
    _mm_add_epi32(acc, pairs)
}

/// The four 32-bit lanes of `v` added, modulo 2^32.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sum_u32x4(v: __m128i) -> u32 {
    let mut lanes = [0u32; 4];
    // SAFETY: the array holds the 4 values written.
    unsafe { _mm_storeu_si128(lanes.as_mut_ptr().cast::<__m128i>(), v) };
    lanes.iter().fold(0u32, |a, &b| a.wrapping_add(b))
}

/// [`super::rows::sad`] with SSE4.1.
pub(super) fn sad_rows_sse41(a: &[u16], b: &[u16]) -> u32 {
    checked!(sad_rows_inner(a, b))
}

/// [`super::rows::sad`] with SSE4.1 (its SSE2 part): eight samples a step, then the
/// samples after the shorter row's last eight.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sad_rows_inner(a: &[u16], b: &[u16]) -> u32 {
    let n = a.len().min(b.len());
    let (a, b) = (a.get(..n).unwrap_or(a), b.get(..n).unwrap_or(b));
    let ((pa, ra), (pb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let mut acc = _mm_setzero_si128();
    for (x, y) in pa.iter().zip(pb) {
        acc = add_differences(acc, load_u16(x), load_u16(y));
    }
    sum_u32x4(acc).wrapping_add(super::rows::sad_twin(ra, rb))
}

/// [`super::rows::sad_mean`] with SSE4.1.
pub(super) fn sad_mean_sse41(s: &[u16], a: &[u16], b: &[u16]) -> u32 {
    checked!(sad_mean_inner(s, a, b))
}

/// [`super::rows::sad_mean`] with SSE4.1 (its SSE2 part): eight samples a step, the mean
/// rounded up as `PAVGW` rounds it.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sad_mean_inner(s: &[u16], a: &[u16], b: &[u16]) -> u32 {
    let n = s.len().min(a.len()).min(b.len());
    let (s, a, b) = (
        s.get(..n).unwrap_or(s),
        a.get(..n).unwrap_or(a),
        b.get(..n).unwrap_or(b),
    );
    let (ps, rs) = s.as_chunks::<8>();
    let ((pa, ra), (pb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let mut acc = _mm_setzero_si128();
    for (s, (x, y)) in ps.iter().zip(pa.iter().zip(pb)) {
        let mean = _mm_avg_epu16(load_u16(x), load_u16(y));
        acc = add_differences(acc, load_u16(s), mean);
    }
    sum_u32x4(acc).wrapping_add(super::rows::sad_mean_twin(rs, ra, rb))
}

/// [`super::rows::sad_block`] with SSE4.1 for a block of any size: the rows' sums, each as
/// its own function makes it, without a call for each.
#[target_feature(enable = "sse4.1")]
fn sad_block_inner(pair: &super::rows::Pair<'_>, stop: u64) -> u64 {
    let mut total = 0u64;
    for i in 0..pair.n {
        let Some((s, a, with)) = super::rows::rows(pair, i) else {
            break;
        };
        total += u64::from(match with {
            Some(b) => sad_mean_inner(s, a, b),
            None => sad_rows_inner(s, a),
        });
        if i % super::rows::LOOK == super::rows::LOOK - 1 && total >= stop {
            break;
        }
    }
    total
}

/// [`super::cdef::filter_block`] with SSE4.1, for blocks of 4 × 4 and 8 × 8 that the window
/// holds.
pub(super) fn cdef_block_sse41(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    checked!(cdef::block::<false>(block, taps, out));
}

/// [`super::cdef::filter_block_edged`] with SSE4.1, for blocks of 4 × 4 and 8 × 8 that the
/// window holds.
pub(super) fn cdef_block_edged_sse41(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    checked!(cdef::block::<true>(block, taps, out));
}

/// [`super::cdef::bytes::filter_block`] with SSE4.1, or with AVX2 where the processor has
/// it, for taps its vector code takes.
#[inline]
pub(super) fn cdef_bytes_sse41(
    block: &super::cdef::bytes::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u8; 8]; 8],
) {
    if wide() {
        return checked_wide!(cdef_bytes::wide::block(block, taps, out));
    }
    checked!(cdef_bytes::block(block, taps, out));
}
