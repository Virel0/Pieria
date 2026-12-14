//! x86-64: AVX2 where the processor has it, else SSE4.1; each checked for at run time.

use std::arch::x86_64::{
    __m128d, __m128i, __m256d, __m256i, _mm_abs_epi32, _mm_add_epi64, _mm_add_pd,
    _mm_cvtepu32_epi64, _mm_cvtsi32_si128, _mm_loadu_pd, _mm_loadu_si128, _mm_mul_epi32,
    _mm_mul_pd, _mm_set1_pd, _mm_setzero_si128, _mm_srli_epi64, _mm_storeu_pd, _mm_storeu_si128,
    _mm_sub_epi32, _mm256_abs_epi32, _mm256_add_epi32, _mm256_add_epi64, _mm256_add_pd,
    _mm256_castsi256_si128, _mm256_cvtepu32_epi64, _mm256_extracti128_si256, _mm256_loadu_pd,
    _mm256_loadu_si256, _mm256_max_epi32, _mm256_min_epi32, _mm256_mul_epi32, _mm256_mul_pd,
    _mm256_mullo_epi32, _mm256_set1_epi32, _mm256_set1_pd, _mm256_setzero_si256, _mm256_sra_epi32,
    _mm256_srli_epi64, _mm256_storeu_pd, _mm256_storeu_si256, _mm256_sub_epi32,
};

/// Calls a function compiled for the instructions `super::level` found.
macro_rules! checked {
    ($call:expr) => {
        // SAFETY: the caller dispatches here only with a level `super::levels` found on this
        // processor, whose instructions the function called needs and nothing else.
        unsafe { $call }
    };
}

/// [`super::matmul`] with AVX2.
pub(super) fn matmul_avx2(a: &[f64], b: &[f64], n: usize, out: &mut [f64]) {
    checked!(matmul_avx2_inner(a, b, n, out));
}

/// [`super::matmul`] with SSE4.1.
pub(super) fn matmul_sse41(a: &[f64], b: &[f64], n: usize, out: &mut [f64]) {
    checked!(matmul_sse41_inner(a, b, n, out));
}

/// [`super::matmul`] with AVX2: four outputs a register, up to 32 at a time held while the
/// products are added in order of `k`; a multiplication and an addition each, as the twin
/// rounds them.
#[target_feature(enable = "avx2")]
fn matmul_avx2_inner(a: &[f64], b: &[f64], n: usize, out: &mut [f64]) {
    match n {
        32 => matmul_avx2_lanes::<8>(a, b, n, out),
        16 => matmul_avx2_lanes::<4>(a, b, n, out),
        8 => matmul_avx2_lanes::<2>(a, b, n, out),
        4 => matmul_avx2_lanes::<1>(a, b, n, out),
        _ => super::matmul_twin(a, b, n, out),
    }
}

/// [`matmul_avx2_inner`] with `R` registers of four outputs each, for `n` a multiple of
/// `4 R`.
#[inline]
#[target_feature(enable = "avx2")]
fn matmul_avx2_lanes<const R: usize>(a: &[f64], b: &[f64], n: usize, out: &mut [f64]) {
    for (row, line) in a.chunks(n).zip(out.chunks_mut(n)).take(n) {
        for (j, part) in line.chunks_mut(4 * R).enumerate() {
            let mut acc: [__m256d; R] = [_mm256_set1_pd(-0.0); R];
            for (k, &x) in row.iter().enumerate() {
                let at = k * n + j * 4 * R;
                let Some(y) = b.get(at..at + 4 * R) else {
                    continue;
                };
                let x = _mm256_set1_pd(x);
                for (l, acc) in acc.iter_mut().enumerate() {
                    // SAFETY: `y` holds 4 R values, of which this reads 4 at 4 l < 4 R.
                    let v = unsafe { _mm256_loadu_pd(y.as_ptr().add(4 * l)) };
                    *acc = _mm256_add_pd(*acc, _mm256_mul_pd(x, v));
                }
            }
            if part.len() == 4 * R {
                for (l, acc) in acc.iter().enumerate() {
                    // SAFETY: `part` holds 4 R values, of which this writes 4 at 4 l < 4 R.
                    unsafe { _mm256_storeu_pd(part.as_mut_ptr().add(4 * l), *acc) };
                }
            }
        }
    }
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

/// Eight lanes from `s` at `i`; zeros past its end.
#[inline]
#[target_feature(enable = "avx2")]
fn load8(s: &[i32], i: usize) -> __m256i {
    let mut v = [0; 8];
    let src = match s.get(i..i + 8) {
        Some(src) => src,
        None => {
            for (d, &x) in v.iter_mut().zip(s.iter().skip(i)) {
                *d = x;
            }
            &v[..]
        }
    };
    // SAFETY: `src` holds the 8 values read.
    unsafe { _mm256_loadu_si256(src.as_ptr().cast::<__m256i>()) }
}

/// Stores the first `count` lanes of `v` into `s` at `i`, as far as `s` goes.
#[inline]
#[target_feature(enable = "avx2")]
fn store8(s: &mut [i32], i: usize, v: __m256i, count: usize) {
    let mut lanes = [0; 8];
    // SAFETY: the array holds the 8 values written.
    unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().cast::<__m256i>(), v) };
    for (d, &x) in s.iter_mut().skip(i).zip(&lanes).take(count) {
        *d = x;
    }
}

/// [`super::filter_rows`] with AVX2.
pub(super) fn filter_rows_avx2(
    window: &[i32],
    size: (usize, usize),
    taps: &[i32; 8],
    shift: u32,
    out: &mut [i32],
) {
    checked!(filter_rows_avx2_inner(window, size, taps, shift, out));
}

/// [`super::filter_rows`] with AVX2: eight outputs at a time, each tap's product added in
/// turn, then `Round2`.
#[target_feature(enable = "avx2")]
fn filter_rows_avx2_inner(
    window: &[i32],
    (w, rows): (usize, usize),
    taps: &[i32; 8],
    shift: u32,
    out: &mut [i32],
) {
    let ww = w + 7;
    let half = _mm256_set1_epi32(1 << (shift - 1));
    let count = _mm_cvtsi32_si128(shift as i32);
    for r in 0..rows {
        for c in (0..w).step_by(8) {
            let mut acc = _mm256_setzero_si256();
            for (t, &tap) in taps.iter().enumerate() {
                let v = load8(window, r * ww + c + t);
                acc = _mm256_add_epi32(acc, _mm256_mullo_epi32(v, _mm256_set1_epi32(tap)));
            }
            let v = _mm256_sra_epi32(_mm256_add_epi32(acc, half), count);
            store8(out, r * w + c, v, (w - c).min(8));
        }
    }
}

/// [`super::filter_columns`] with AVX2.
pub(super) fn filter_columns_avx2(
    input: &[i32],
    size: (usize, usize),
    taps: &[i32; 8],
    clip: (u32, i32),
    out: &mut [i32],
) {
    checked!(filter_columns_avx2_inner(input, size, taps, clip, out));
}

/// [`super::filter_columns`] with AVX2: eight outputs of a row at a time.
#[target_feature(enable = "avx2")]
fn filter_columns_avx2_inner(
    input: &[i32],
    (w, h): (usize, usize),
    taps: &[i32; 8],
    (shift, max): (u32, i32),
    out: &mut [i32],
) {
    let half = _mm256_set1_epi32(1 << (shift - 1));
    let count = _mm_cvtsi32_si128(shift as i32);
    let (zero, top) = (_mm256_setzero_si256(), _mm256_set1_epi32(max));
    for r in 0..h {
        for c in (0..w).step_by(8) {
            let mut acc = _mm256_setzero_si256();
            for (t, &tap) in taps.iter().enumerate() {
                let v = load8(input, (r + t) * w + c);
                acc = _mm256_add_epi32(acc, _mm256_mullo_epi32(v, _mm256_set1_epi32(tap)));
            }
            let v = _mm256_sra_epi32(_mm256_add_epi32(acc, half), count);
            let v = _mm256_min_epi32(_mm256_max_epi32(v, zero), top);
            store8(out, r * w + c, v, (w - c).min(8));
        }
    }
}

/// The four 64-bit lanes of `v` added.
#[inline]
#[target_feature(enable = "avx2")]
fn sum_u64x4(v: __m256i) -> u64 {
    let mut lanes = [0u64; 4];
    // SAFETY: the array holds the 4 values written.
    unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().cast::<__m256i>(), v) };
    lanes.iter().fold(0u64, |a, &b| a.wrapping_add(b))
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

/// [`super::sad`] with AVX2.
pub(super) fn sad_avx2(a: &[i32], b: &[i32]) -> u64 {
    checked!(sad_avx2_inner(a, b))
}

/// [`super::sad`] with AVX2: absolute differences of samples of 16 bits in eight 32-bit lanes,
/// widened into four 64-bit lanes every step.
#[target_feature(enable = "avx2")]
fn sad_avx2_inner(a: &[i32], b: &[i32]) -> u64 {
    let ((pa, ra), (pb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let mut acc = _mm256_setzero_si256();
    for (x, y) in pa.iter().zip(pb) {
        // SAFETY: each array holds the 8 values read.
        let (x, y) = unsafe {
            (
                _mm256_loadu_si256(x.as_ptr().cast::<__m256i>()),
                _mm256_loadu_si256(y.as_ptr().cast::<__m256i>()),
            )
        };
        let d = _mm256_abs_epi32(_mm256_sub_epi32(x, y));
        let lo = _mm256_cvtepu32_epi64(_mm256_castsi256_si128(d));
        let hi = _mm256_cvtepu32_epi64(_mm256_extracti128_si256::<1>(d));
        acc = _mm256_add_epi64(acc, _mm256_add_epi64(lo, hi));
    }
    sum_u64x4(acc) + super::sad_twin(ra, rb)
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

/// [`super::sse`] with AVX2.
pub(super) fn sse_avx2(a: &[i32], b: &[i32]) -> u64 {
    checked!(sse_avx2_inner(a, b))
}

/// [`super::sse`] with AVX2: differences in 32 bits, the even and the odd lanes squared into
/// 64 bits apart.
#[target_feature(enable = "avx2")]
fn sse_avx2_inner(a: &[i32], b: &[i32]) -> u64 {
    let ((pa, ra), (pb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let mut acc = _mm256_setzero_si256();
    for (x, y) in pa.iter().zip(pb) {
        // SAFETY: each array holds the 8 values read.
        let (x, y) = unsafe {
            (
                _mm256_loadu_si256(x.as_ptr().cast::<__m256i>()),
                _mm256_loadu_si256(y.as_ptr().cast::<__m256i>()),
            )
        };
        let d = _mm256_sub_epi32(x, y);
        let odd = _mm256_srli_epi64::<32>(d);
        acc = _mm256_add_epi64(acc, _mm256_mul_epi32(d, d));
        acc = _mm256_add_epi64(acc, _mm256_mul_epi32(odd, odd));
    }
    sum_u64x4(acc) + super::sse_twin(ra, rb)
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
