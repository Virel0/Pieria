//! x86-64: SSE4.1, checked for at run time. AVX2 versions come back once timed on a processor
//! that has it (`docs/decisions/av1-encoder.md`).

mod deblock;
pub(super) use deblock::deblock_eight;

use std::arch::x86_64::{
    __m128d, __m128i, _mm_abs_epi16, _mm_add_epi16, _mm_add_epi32, _mm_add_pd, _mm_avg_epu16,
    _mm_blendv_epi8, _mm_cmpeq_epi16, _mm_cvtsi32_si128, _mm_loadl_epi64, _mm_loadu_pd,
    _mm_loadu_si128, _mm_max_epi16, _mm_min_epi16, _mm_mul_pd, _mm_mullo_epi16, _mm_or_si128,
    _mm_set1_epi16, _mm_set1_pd, _mm_setzero_si128, _mm_sign_epi16, _mm_srai_epi16, _mm_srl_epi16,
    _mm_storeu_pd, _mm_storeu_si128, _mm_sub_epi16, _mm_subs_epu16, _mm_unpackhi_epi16,
    _mm_unpacklo_epi16,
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

mod blocks;
mod bytes;
pub(super) use blocks::{sad_block_narrow_sse41, sad_block_sse41};
pub(super) use bytes::sad_bytes;
mod quant;
pub(super) use quant::levels_sse41;
mod taps;
pub(super) use taps::{along_sse41, down_sse41};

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

/// The first eight samples of `row` as a register, or its first four with zeros after them
/// where it holds fewer than eight; zeros if it holds fewer than four.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_row(row: &[u16]) -> __m128i {
    if let Some(eight) = row.first_chunk::<8>() {
        load_u16(eight)
    } else if let Some(four) = row.first_chunk::<4>() {
        // SAFETY: the array holds the 4 values of 16 bits, 64 bits, read.
        unsafe { _mm_loadl_epi64(four.as_ptr().cast::<__m128i>()) }
    } else {
        _mm_setzero_si128()
    }
}

/// [`super::cdef::filter_block`] with SSE4.1, for blocks of 4 × 4 and 8 × 8 that the window
/// holds.
pub(super) fn cdef_block_sse41(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    checked!(cdef_block_inner::<false>(block, taps, out));
}

/// [`super::cdef::filter_block_edged`] with SSE4.1, for blocks of 4 × 4 and 8 × 8 that the
/// window holds.
pub(super) fn cdef_block_edged_sse41(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    checked!(cdef_block_inner::<true>(block, taps, out));
}

/// [`super::cdef::filter_block`] with SSE4.1 (`PABSW` and `PSIGNW` are SSSE3's): a row of
/// the block in a register, each tap's neighbours in another.
#[target_feature(enable = "sse4.1")]
fn cdef_block_inner<const EDGED: bool>(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    let zero = _mm_setzero_si128();
    for (i, line) in out.iter_mut().enumerate().take(block.n) {
        let v = load_row(super::cdef::row(block, i, block.own).unwrap_or(&[]));
        let (mut sum, mut min, mut max) = (zero, v, v);
        for &(after, weight, strength, adjust) in taps {
            let s = load_row(super::cdef::row(block, i, after).unwrap_or(&[]));
            // A neighbour outside the frame, all ones, counts as the sample itself.
            let s = match EDGED {
                true => _mm_blendv_epi8(s, v, _mm_cmpeq_epi16(s, _mm_set1_epi16(-1))),
                false => s,
            };
            let diff = _mm_sub_epi16(s, v);
            let size = _mm_abs_epi16(diff);
            let shifted = _mm_srl_epi16(size, _mm_cvtsi32_si128(adjust as i32));
            let left = _mm_sub_epi16(_mm_set1_epi16(strength), shifted);
            let magnitude = _mm_min_epi16(_mm_max_epi16(left, zero), size);
            let signed = _mm_sign_epi16(magnitude, diff);
            sum = _mm_add_epi16(sum, _mm_mullo_epi16(_mm_set1_epi16(weight), signed));
            min = _mm_min_epi16(min, s);
            max = _mm_max_epi16(max, s);
        }
        // 8 + sum - (sum < 0): the shift gives -1 in a lane below zero.
        let rounded = _mm_add_epi16(
            _mm_add_epi16(sum, _mm_set1_epi16(8)),
            _mm_srai_epi16::<15>(sum),
        );
        let filtered = _mm_add_epi16(v, _mm_srai_epi16::<4>(rounded));
        let held = _mm_min_epi16(_mm_max_epi16(filtered, min), max);
        let mut lanes = [0u16; 8];
        // SAFETY: the array holds the 8 values written.
        unsafe { _mm_storeu_si128(lanes.as_mut_ptr().cast::<__m128i>(), held) };
        for (d, &lane) in line.iter_mut().zip(&lanes).take(block.n) {
            *d = lane;
        }
    }
}
