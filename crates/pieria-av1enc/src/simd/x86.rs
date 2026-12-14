//! x86-64: SSE4.1, checked for at run time. AVX2 versions come back once timed on a processor
//! that has it (`docs/decisions/av1-encoder.md`).

use std::arch::x86_64::{
    __m128d, __m128i, _mm_abs_epi32, _mm_add_epi64, _mm_add_pd, _mm_cvtepu32_epi64, _mm_loadu_pd,
    _mm_loadu_si128, _mm_mul_epi32, _mm_mul_pd, _mm_set1_pd, _mm_setzero_si128, _mm_srli_epi64,
    _mm_storeu_pd, _mm_storeu_si128, _mm_sub_epi32,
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

/// The two 64-bit lanes of `v` added.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sum_u64x2(v: __m128i) -> u64 {
    let mut lanes = [0u64; 2];
    // SAFETY: the array holds the 2 values written.
    unsafe { _mm_storeu_si128(lanes.as_mut_ptr().cast::<__m128i>(), v) };
    lanes.iter().fold(0u64, |a, &b| a.wrapping_add(b))
}

/// [`super::sad`] with SSE4.1.
pub(super) fn sad_sse41(a: &[i32], b: &[i32]) -> u64 {
    checked!(sad_sse41_inner(a, b))
}

/// [`super::sad`] with SSE4.1: four 32-bit lanes widened into two 64-bit lanes every step.
#[target_feature(enable = "sse4.1")]
fn sad_sse41_inner(a: &[i32], b: &[i32]) -> u64 {
    let ((pa, ra), (pb, rb)) = (a.as_chunks::<4>(), b.as_chunks::<4>());
    let mut acc = _mm_setzero_si128();
    for (x, y) in pa.iter().zip(pb) {
        // SAFETY: each array holds the 4 values read.
        let (x, y) = unsafe {
            (
                _mm_loadu_si128(x.as_ptr().cast::<__m128i>()),
                _mm_loadu_si128(y.as_ptr().cast::<__m128i>()),
            )
        };
        let d = _mm_abs_epi32(_mm_sub_epi32(x, y));
        let lo = _mm_cvtepu32_epi64(d);
        let hi = _mm_cvtepu32_epi64(high_half(d));
        acc = _mm_add_epi64(acc, _mm_add_epi64(lo, hi));
    }
    sum_u64x2(acc) + super::sad_twin(ra, rb)
}

/// The upper two 32-bit lanes of `v` moved down.
#[inline]
#[target_feature(enable = "sse4.1")]
fn high_half(v: __m128i) -> __m128i {
    std::arch::x86_64::_mm_srli_si128::<8>(v)
}

/// [`super::sse`] with SSE4.1.
pub(super) fn sse_sse41(a: &[i32], b: &[i32]) -> u64 {
    checked!(sse_sse41_inner(a, b))
}

/// [`super::sse`] with SSE4.1: the even and odd lanes squared into 64 bits apart.
#[target_feature(enable = "sse4.1")]
fn sse_sse41_inner(a: &[i32], b: &[i32]) -> u64 {
    let ((pa, ra), (pb, rb)) = (a.as_chunks::<4>(), b.as_chunks::<4>());
    let mut acc = _mm_setzero_si128();
    for (x, y) in pa.iter().zip(pb) {
        // SAFETY: each array holds the 4 values read.
        let (x, y) = unsafe {
            (
                _mm_loadu_si128(x.as_ptr().cast::<__m128i>()),
                _mm_loadu_si128(y.as_ptr().cast::<__m128i>()),
            )
        };
        let d = _mm_sub_epi32(x, y);
        let odd = _mm_srli_epi64::<32>(d);
        acc = _mm_add_epi64(acc, _mm_mul_epi32(d, d));
        acc = _mm_add_epi64(acc, _mm_mul_epi32(odd, odd));
    }
    sum_u64x2(acc) + super::sse_twin(ra, rb)
}
