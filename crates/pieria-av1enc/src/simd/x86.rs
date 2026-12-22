//! x86-64: SSE4.1, checked for at run time. AVX2 versions come back once timed on a processor
//! that has it (`docs/decisions/av1-encoder.md`).
//!
//! The eight-tap filters multiply 16 bits by 16 (`PMADDWD`), two taps a multiplication, where
//! their values fit; SSE4.1's 32-bit multiplication measured no faster than plain code.

mod deblock;
pub(super) use deblock::deblock_eight;

use std::arch::x86_64::{
    __m128d, __m128i, _mm_abs_epi16, _mm_abs_epi32, _mm_add_epi16, _mm_add_epi32, _mm_add_epi64,
    _mm_add_pd, _mm_avg_epu16, _mm_cvtepu32_epi64, _mm_cvtsi32_si128, _mm_loadl_epi64,
    _mm_loadu_pd, _mm_loadu_si128, _mm_madd_epi16, _mm_max_epi16, _mm_max_epi32, _mm_min_epi16,
    _mm_min_epi32, _mm_mul_epi32, _mm_mul_pd, _mm_mullo_epi16, _mm_or_si128, _mm_set1_epi16,
    _mm_set1_epi32, _mm_set1_pd, _mm_setzero_si128, _mm_sign_epi16, _mm_sra_epi32, _mm_srai_epi16,
    _mm_srl_epi16, _mm_srli_epi64, _mm_storeu_pd, _mm_storeu_si128, _mm_sub_epi16, _mm_sub_epi32,
    _mm_subs_epu16, _mm_unpackhi_epi16, _mm_unpackhi_epi32, _mm_unpacklo_epi16, _mm_unpacklo_epi32,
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
pub(super) use blocks::{sad_block_narrow_sse41, sad_block_sse41};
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

/// Whether the eight-tap filters below give the twins' sums for `values` and `taps`: every
/// value a signed 16 bits, and the taps' magnitudes at most 2^15 together. A sum is then at
/// most 2^15 · 2^15 = 2^30 either way, and stays in 32 bits with its rounding added; the
/// twins take what is past that. Inter prediction's samples (10 bits), first pass (under
/// 16 bits for its filters, whose magnitudes add up to 184 at most) and taps always pass.
fn fits_16_bits(values: &[i32], taps: &[i32; 8]) -> bool {
    let wide = values
        .iter()
        .fold(0u32, |acc, &v| acc | (v as u32).wrapping_add(1 << 15));
    let magnitudes: i64 = taps.iter().map(|&t| i64::from(t).abs()).sum();
    // Each tap a signed 16 bits too: magnitudes adding up to 2^15 still let a single +2^15
    // through, which `PMADDWD` would read as -2^15.
    let taps_fit = taps.iter().all(|&t| i16::try_from(t).is_ok());
    wide >> 16 == 0 && taps_fit && magnitudes <= 1 << 15
}

/// The widest block the filters below take: inter prediction's is 64.
const WIDEST: usize = 64;

/// The most values of a second pass that count as a small block: 16 × 16 outputs' input.
const SMALL: usize = 16 * 23;

/// Eight values of 16 bits from `s` at `i`; zeros if it doesn't hold them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_16(s: &[i16], i: usize) -> __m128i {
    match s.get(i..i + 8) {
        // SAFETY: the slice holds the 8 values read.
        Some(v) => unsafe { _mm_loadu_si128(v.as_ptr().cast::<__m128i>()) },
        None => _mm_setzero_si128(),
    }
}

/// The lanes of `lo` then of `hi` as eight values.
#[inline]
#[target_feature(enable = "sse4.1")]
fn eight(lo: __m128i, hi: __m128i) -> [i32; 8] {
    let mut out = [0; 8];
    // SAFETY: the array holds the 8 values written, 4 at 0 and 4 at 4.
    unsafe {
        _mm_storeu_si128(out.as_mut_ptr().cast::<__m128i>(), lo);
        _mm_storeu_si128(out.as_mut_ptr().add(4).cast::<__m128i>(), hi);
    }
    out
}

/// The taps two by two, each pair in the halves of a 32-bit lane: what `PMADDWD` multiplies
/// two neighbouring values of 16 bits by, adding the products.
#[inline]
#[target_feature(enable = "sse4.1")]
fn tap_pairs(taps: &[i32; 8]) -> [__m128i; 4] {
    let [a, b, c, d, e, f, g, h] = *taps;
    [(a, b), (c, d), (e, f), (g, h)]
        .map(|(even, odd)| _mm_set1_epi32((even & 0xffff) | (odd << 16)))
}

/// [`super::filter_rows`] with SSE4.1, or the twin where a sum might not fit.
pub(super) fn filter_rows_sse41(
    window: &[i32],
    (w, rows): (usize, usize),
    taps: &[i32; 8],
    shift: u32,
    out: &mut [i32],
) {
    let read = window.get(..(w + 7) * rows).unwrap_or(window);
    if w > WIDEST || !fits_16_bits(read, taps) {
        return super::filter_rows_twin(window, (w, rows), taps, shift, out);
    }
    checked!(filter_rows_inner(window, (w, rows), taps, shift, out));
}

/// [`super::filter_rows`] for values and taps that pass [`fits_16_bits`] and `w` of at most
/// [`WIDEST`]: a row's values narrowed to 16 bits, then eight outputs at a time. A
/// multiplication of eight values by a pair of taps gives two taps' products for four
/// outputs two columns apart, so the outputs at even columns and those at odd ones are
/// summed apart and interleaved.
#[target_feature(enable = "sse4.1")]
fn filter_rows_inner(
    window: &[i32],
    (w, rows): (usize, usize),
    taps: &[i32; 8],
    shift: u32,
    out: &mut [i32],
) {
    let pairs = tap_pairs(taps);
    let (half, by) = (
        _mm_set1_epi32(1 << (shift - 1)),
        _mm_cvtsi32_si128(shift as i32),
    );
    // The row, with zeros after it for the last outputs' loads to read.
    let mut narrow = [0i16; WIDEST + 7 + 16];
    for (line, src) in out.chunks_mut(w).zip(window.chunks(w + 7)).take(rows) {
        for (d, &s) in narrow.iter_mut().zip(src) {
            *d = s as i16;
        }
        for (c, part) in line.chunks_mut(8).enumerate() {
            let c = 8 * c;
            let (mut even, mut odd) = (half, half);
            for (m, &pair) in pairs.iter().enumerate() {
                let at = c + 2 * m;
                even = _mm_add_epi32(even, _mm_madd_epi16(load_16(&narrow, at), pair));
                odd = _mm_add_epi32(odd, _mm_madd_epi16(load_16(&narrow, at + 1), pair));
            }
            let (even, odd) = (_mm_sra_epi32(even, by), _mm_sra_epi32(odd, by));
            let all = eight(_mm_unpacklo_epi32(even, odd), _mm_unpackhi_epi32(even, odd));
            for (d, v) in part.iter_mut().zip(all) {
                *d = v;
            }
        }
    }
}

/// [`super::filter_columns`] with SSE4.1, or the twin where a sum might not fit.
pub(super) fn filter_columns_sse41(
    input: &[i32],
    (w, h): (usize, usize),
    taps: &[i32; 8],
    clip: (u32, i32),
    out: &mut [i32],
) {
    let read = input.get(..w * (h + 7)).unwrap_or(input);
    if w > WIDEST || h > WIDEST || !fits_16_bits(read, taps) {
        return super::filter_columns_twin(input, (w, h), taps, clip, out);
    }
    // The input narrowed to 16 bits, with zeros after it for the last outputs' loads to
    // read: on the stack, since blocks are filtered on every thread at once and need not
    // meet in the allocator; a small array for the many small blocks.
    if read.len() <= SMALL {
        let mut narrow = [0i16; SMALL + 8];
        narrow
            .iter_mut()
            .zip(read)
            .for_each(|(d, &v)| *d = v as i16);
        checked!(filter_columns_inner(&narrow, (w, h), taps, clip, out));
    } else {
        let mut narrow = [0i16; WIDEST * (WIDEST + 7) + 8];
        narrow
            .iter_mut()
            .zip(read)
            .for_each(|(d, &v)| *d = v as i16);
        checked!(filter_columns_inner(&narrow, (w, h), taps, clip, out));
    }
}

/// [`super::filter_columns`] for `narrow`, the input narrowed to 16 bits with 8 values after
/// it, and taps that pass [`fits_16_bits`]: eight outputs of a row at a time, two rows'
/// values interleaved so that a multiplication gives two taps' products for four outputs.
#[target_feature(enable = "sse4.1")]
fn filter_columns_inner(
    narrow: &[i16],
    (w, h): (usize, usize),
    taps: &[i32; 8],
    (shift, max): (u32, i32),
    out: &mut [i32],
) {
    let pairs = tap_pairs(taps);
    let (half, by) = (
        _mm_set1_epi32(1 << (shift - 1)),
        _mm_cvtsi32_si128(shift as i32),
    );
    let (zero, top) = (_mm_setzero_si128(), _mm_set1_epi32(max));
    for (r, line) in out.chunks_mut(w).take(h).enumerate() {
        for (c, part) in line.chunks_mut(8).enumerate() {
            let (mut lo, mut hi) = (half, half);
            for (m, &pair) in pairs.iter().enumerate() {
                let at = (r + 2 * m) * w + 8 * c;
                let (a, b) = (load_16(narrow, at), load_16(narrow, at + w));
                lo = _mm_add_epi32(lo, _mm_madd_epi16(_mm_unpacklo_epi16(a, b), pair));
                hi = _mm_add_epi32(hi, _mm_madd_epi16(_mm_unpackhi_epi16(a, b), pair));
            }
            let clip = |v| _mm_min_epi32(_mm_max_epi32(_mm_sra_epi32(v, by), zero), top);
            for (d, v) in part.iter_mut().zip(eight(clip(lo), clip(hi))) {
                *d = v;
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
    checked!(cdef_block_inner(block, taps, out));
}

/// [`super::cdef::filter_block`] with SSE4.1 (`PABSW` and `PSIGNW` are SSSE3's): a row of
/// the block in a register, each tap's neighbours in another.
#[target_feature(enable = "sse4.1")]
fn cdef_block_inner(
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
