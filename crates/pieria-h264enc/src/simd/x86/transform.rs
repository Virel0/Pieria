//! The transforms and quantisation, with SSE4.1 (and the SSE2 and SSSE3 it implies).

use std::arch::x86_64::{
    __m128i, _mm_abs_epi16, _mm_add_epi16, _mm_add_epi32, _mm_cvtsi32_si128, _mm_cvtsi128_si64,
    _mm_loadu_si128, _mm_mulhi_epu16, _mm_mullo_epi16, _mm_packs_epi32, _mm_packus_epi16,
    _mm_set1_epi16, _mm_set1_epi32, _mm_setzero_si128, _mm_shuffle_epi32, _mm_sign_epi16,
    _mm_slli_epi16, _mm_srai_epi16, _mm_srl_epi32, _mm_storeu_si128, _mm_sub_epi16,
    _mm_unpackhi_epi16, _mm_unpacklo_epi8, _mm_unpacklo_epi16,
};

use super::load_8;
use super::measures::{mix_1, mix_2, mix_4};

/// [`crate::transform::forward_4x4`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn forward_4x4(r: &[[i16; 4]; 4]) -> [i16; 16] {
    checked!(forward_4x4_sse41(r))
}

/// [`crate::transform::forward_8x8`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn forward_8x8(r: &[[i16; 8]; 8]) -> [i16; 64] {
    checked!(forward_8x8_sse41(r))
}

/// [`crate::transform::add_8x8`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn add_8x8(d: &[i32; 64], prediction: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    checked!(add_8x8_sse41(d, prediction))
}

/// [`crate::quant::levels_twin`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn levels<const N: usize>(
    w: &[i16; N],
    by: &[i16; N],
    rounding: (i32, u32),
) -> [i16; N] {
    checked!(levels_sse41(w, by, rounding))
}

/// Eight values as a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load(v: &[i16; 8]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { _mm_loadu_si128(v.as_ptr().cast::<__m128i>()) }
}

/// A register as eight values.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store(into: &mut [i16; 8], v: __m128i) {
    // SAFETY: the array holds the 16 bytes written.
    unsafe { _mm_storeu_si128(into.as_mut_ptr().cast::<__m128i>(), v) };
}

/// The 4x4 transform of the columns: lines 0 and 1 of the block in `top`, 3 and 2 in
/// `bottom`; the coefficients' lines 0 and 1, then 2 and 3.
#[inline]
#[target_feature(enable = "sse4.1")]
fn forward_4(top: __m128i, bottom: __m128i) -> (__m128i, __m128i) {
    // s0 and s1, d0 and d1.
    let (s, d) = (_mm_add_epi16(top, bottom), _mm_sub_epi16(top, bottom));
    let ((s0, s1), (d0, d1)) = (mix_4(s, s), mix_4(d, d));
    let even = (_mm_add_epi16(s0, s1), _mm_sub_epi16(s0, s1));
    let odd = (
        _mm_add_epi16(_mm_slli_epi16::<1>(d0), d1),
        _mm_sub_epi16(d0, _mm_slli_epi16::<1>(d1)),
    );
    (mix_4(even.0, odd.0).0, mix_4(even.1, odd.1).0)
}

/// Lines 0 and 1 of the 4x4 block `(a, b)`, whose registers hold two lines each, with lines
/// and columns changed over, then lines 3 and 2.
#[inline]
#[target_feature(enable = "sse4.1")]
fn turned_4((a, b): (__m128i, __m128i)) -> (__m128i, __m128i) {
    let (l, r) = mix_1(a, b);
    let (l, r) = mix_1(l, r);
    (l, _mm_shuffle_epi32::<0b01_00_11_10>(r))
}

#[target_feature(enable = "sse4.1")]
fn forward_4x4_sse41(r: &[[i16; 4]; 4]) -> [i16; 16] {
    let mut out = [0; 16];
    let [top, bottom] = r.as_flattened().as_chunks().0 else {
        return out;
    };
    let (top, bottom) = turned_4((load(top), load(bottom)));
    let (top, bottom) = turned_4(forward_4(top, bottom));
    let (top, bottom) = forward_4(top, bottom);
    if let [first, second] = out.as_chunks_mut::<8>().0 {
        store(first, top);
        store(second, bottom);
    }
    out
}

/// One pass of the 8x8 forward transform, eight columns at once, as the twin's `forward_8`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn forward_8([a, b, c, d, e, f, g, h]: [__m128i; 8]) -> [__m128i; 8] {
    let add = |a, b| _mm_add_epi16(a, b);
    let sub = |a, b| _mm_sub_epi16(a, b);
    let one = |v| _mm_srai_epi16::<1>(v);
    let two = |v| _mm_srai_epi16::<2>(v);
    let (s0, s1, s2, s3) = (add(a, h), add(b, g), add(c, f), add(d, e));
    let (d0, d1, d2, d3) = (sub(a, h), sub(b, g), sub(c, f), sub(d, e));
    let (e0, e1, e2, e3) = (add(s0, s3), add(s1, s2), sub(s0, s3), sub(s1, s2));
    let o0 = add(add(d1, d2), add(d0, one(d0)));
    let o1 = sub(sub(d0, d3), add(d2, one(d2)));
    let o2 = sub(add(d0, d3), add(d1, one(d1)));
    let o3 = add(sub(d1, d2), add(d3, one(d3)));
    [
        add(e0, e1),
        add(o0, two(o3)),
        add(e2, one(e3)),
        add(o1, two(o2)),
        sub(e0, e1),
        sub(o2, two(o1)),
        sub(one(e2), e3),
        sub(two(o0), o3),
    ]
}

/// Eight lines of eight with lines and columns changed over.
#[inline]
#[target_feature(enable = "sse4.1")]
fn turned([a, b, c, d, e, f, g, h]: [__m128i; 8]) -> [__m128i; 8] {
    let ((ab, ab2), (cd, cd2)) = (mix_1(a, b), mix_1(c, d));
    let ((ef, ef2), (gh, gh2)) = (mix_1(e, f), mix_1(g, h));
    let ((l0, l1), (l2, l3)) = (mix_2(ab, cd), mix_2(ab2, cd2));
    let ((r0, r1), (r2, r3)) = (mix_2(ef, gh), mix_2(ef2, gh2));
    let ((a, b), (c, d)) = (mix_4(l0, r0), mix_4(l1, r1));
    let ((e, f), (g, h)) = (mix_4(l2, r2), mix_4(l3, r3));
    [a, b, c, d, e, f, g, h]
}

#[target_feature(enable = "sse4.1")]
fn forward_8x8_sse41(r: &[[i16; 8]; 8]) -> [i16; 64] {
    let mut rows = [_mm_setzero_si128(); 8];
    for (row, r) in rows.iter_mut().zip(r) {
        *row = load(r);
    }
    let once = forward_8(turned(rows));
    let mut out = [0; 64];
    for (into, v) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(forward_8(turned(once)))
    {
        store(into, v);
    }
    out
}

/// One pass of the 8x8 inverse transform, eight columns at once, as [`crate::transform`]'s
/// `inverse_8`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn inverse_8([d0, d1, d2, d3, d4, d5, d6, d7]: [__m128i; 8]) -> [__m128i; 8] {
    let add = |a, b| _mm_add_epi16(a, b);
    let sub = |a, b| _mm_sub_epi16(a, b);
    let one = |v| _mm_srai_epi16::<1>(v);
    let two = |v| _mm_srai_epi16::<2>(v);
    let (a0, a4) = (add(d0, d4), sub(d0, d4));
    let (a2, a6) = (sub(one(d2), d6), add(d2, one(d6)));
    let (b0, b2, b4, b6) = (add(a0, a6), add(a4, a2), sub(a4, a2), sub(a0, a6));
    let a1 = sub(sub(d5, d3), add(d7, one(d7)));
    let a3 = sub(add(d1, d7), add(d3, one(d3)));
    let a5 = add(sub(d7, d1), add(d5, one(d5)));
    let a7 = add(add(d3, d5), add(d1, one(d1)));
    let (b1, b7) = (add(a1, two(a7)), sub(a7, two(a1)));
    let (b3, b5) = (add(a3, two(a5)), sub(two(a3), a5));
    [
        add(b0, b7),
        add(b2, b5),
        add(b4, b3),
        add(b6, b1),
        sub(b6, b1),
        sub(b4, b3),
        sub(b2, b5),
        sub(b0, b7),
    ]
}

#[target_feature(enable = "sse4.1")]
fn add_8x8_sse41(d: &[i32; 64], prediction: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    let mut rows = [_mm_setzero_si128(); 8];
    for (row, d) in rows.iter_mut().zip(d.as_chunks::<8>().0) {
        *row = load(&d.map(|d| d as i16));
    }
    let sums = inverse_8(turned(inverse_8(turned(rows))));
    let (half, zero) = (_mm_set1_epi16(32), _mm_setzero_si128());
    let mut out = [[0; 8]; 8];
    for ((out, sum), line) in out.iter_mut().zip(sums).zip(prediction) {
        let sum = _mm_srai_epi16::<6>(_mm_add_epi16(sum, half));
        let line = _mm_unpacklo_epi8(load_8(line, 0), zero);
        let line = _mm_add_epi16(line, sum);
        *out = _mm_cvtsi128_si64(_mm_packus_epi16(line, line)).to_le_bytes();
    }
    out
}

/// Eight magnitudes multiplied into 32 bits, rounded and shifted, and given back their signs.
#[target_feature(enable = "sse4.1")]
fn levels_sse41<const N: usize>(
    w: &[i16; N],
    by: &[i16; N],
    (round, bits): (i32, u32),
) -> [i16; N] {
    let (round, bits) = (_mm_set1_epi32(round), _mm_cvtsi32_si128(bits as i32));
    let mut out = [0; N];
    let eights = w.as_chunks().0.iter().zip(by.as_chunks().0);
    for (out, (w, by)) in out.as_chunks_mut().0.iter_mut().zip(eights) {
        let (w, by) = (load(w), load(by));
        let v = _mm_abs_epi16(w);
        let (low, high) = (_mm_mullo_epi16(v, by), _mm_mulhi_epu16(v, by));
        let four = |product| _mm_srl_epi32(_mm_add_epi32(product, round), bits);
        let v = _mm_packs_epi32(
            four(_mm_unpacklo_epi16(low, high)),
            four(_mm_unpackhi_epi16(low, high)),
        );
        store(out, _mm_sign_epi16(v, w));
    }
    out
}
