//! The 8x8 inverse transform added to a prediction ([`crate::simd::idct8_add`]). Its sums are
//! worked in 16 bits, eight to a register, where the block's levels are small enough for none to
//! pass them, as nearly every block's are, and in 32 bits by [`idct8`] otherwise.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_adds_epi16, _mm_cvtsi64_si128, _mm_cvtsi128_si64, _mm_loadu_si128,
    _mm_madd_epi16, _mm_max_epi16, _mm_packs_epi32, _mm_packus_epi16, _mm_set1_epi16,
    _mm_setzero_si128, _mm_srai_epi16, _mm_srli_si128, _mm_sub_epi16, _mm_subs_epi16,
    _mm_unpackhi_epi16, _mm_unpackhi_epi32, _mm_unpackhi_epi64, _mm_unpacklo_epi8,
    _mm_unpacklo_epi16, _mm_unpacklo_epi32, _mm_unpacklo_epi64,
};

use super::idct8;

/// The most a block's levels may add up to, signs left out, to be worked in 16 bits. A pass takes
/// no input more than one and a half times into any sum on its way, and its shifts take off
/// less than 1 each, 4 in all. So no sum of the second pass is past 2.25 times what the levels
/// add up to, 52 and the 32 it is rounded with: 31,584.
const MOST: i32 = 14_000;

/// [`crate::simd::idct8_add`] on x86-64.
pub(in crate::simd) fn idct8_add(d: &[i32; 64], px: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    // SAFETY: `idct8_add_sse2` needs SSE2, which `has_sse2` said the processor has before the
    // caller came here.
    unsafe { idct8_add_sse2(d, px) }
}

/// One pass of the 8x8 inverse transform (8-326 to 8-357, as `transform::idct8`) on eight
/// vectors, lane by lane.
#[inline]
#[target_feature(enable = "sse2")]
fn pass(v: [__m128i; 8]) -> [__m128i; 8] {
    let [d0, d1, d2, d3, d4, d5, d6, d7] = v;
    let (add, sub) = (_mm_add_epi16, _mm_sub_epi16);
    let half = |x| _mm_srai_epi16::<1>(x);
    let quarter = |x| _mm_srai_epi16::<2>(x);
    let a0 = add(d0, d4);
    let a4 = sub(d0, d4);
    let a2 = sub(half(d2), d6);
    let a6 = add(d2, half(d6));
    let (b0, b2, b4, b6) = (add(a0, a6), add(a4, a2), sub(a4, a2), sub(a0, a6));
    let a1 = sub(sub(sub(d5, d3), d7), half(d7));
    let a3 = sub(sub(add(d1, d7), d3), half(d3));
    let a5 = add(add(sub(d7, d1), d5), half(d5));
    let a7 = add(add(add(d3, d5), d1), half(d1));
    let b1 = add(a1, quarter(a7));
    let b7 = sub(a7, quarter(a1));
    let b3 = add(a3, quarter(a5));
    let b5 = sub(quarter(a3), a5);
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

/// Transposes an 8x8 block of 16-bit numbers held a row a vector.
#[inline]
#[target_feature(enable = "sse2")]
fn transpose([r0, r1, r2, r3, r4, r5, r6, r7]: [__m128i; 8]) -> [__m128i; 8] {
    // a: two rows, number by number; b: four rows.
    let (a0, a1) = (_mm_unpacklo_epi16(r0, r1), _mm_unpackhi_epi16(r0, r1));
    let (a2, a3) = (_mm_unpacklo_epi16(r2, r3), _mm_unpackhi_epi16(r2, r3));
    let (a4, a5) = (_mm_unpacklo_epi16(r4, r5), _mm_unpackhi_epi16(r4, r5));
    let (a6, a7) = (_mm_unpacklo_epi16(r6, r7), _mm_unpackhi_epi16(r6, r7));
    let (b0, b1) = (_mm_unpacklo_epi32(a0, a2), _mm_unpackhi_epi32(a0, a2));
    let (b2, b3) = (_mm_unpacklo_epi32(a1, a3), _mm_unpackhi_epi32(a1, a3));
    let (b4, b5) = (_mm_unpacklo_epi32(a4, a6), _mm_unpackhi_epi32(a4, a6));
    let (b6, b7) = (_mm_unpacklo_epi32(a5, a7), _mm_unpackhi_epi32(a5, a7));
    [
        _mm_unpacklo_epi64(b0, b4),
        _mm_unpackhi_epi64(b0, b4),
        _mm_unpacklo_epi64(b1, b5),
        _mm_unpackhi_epi64(b1, b5),
        _mm_unpacklo_epi64(b2, b6),
        _mm_unpackhi_epi64(b2, b6),
        _mm_unpacklo_epi64(b3, b7),
        _mm_unpackhi_epi64(b3, b7),
    ]
}

/// What the numbers of `rows` add up to, signs left out, or more than [`MOST`] where they add up
/// to more: a lane's sum stops at 32,767.
#[inline]
#[target_feature(enable = "sse2")]
fn size(rows: &[__m128i; 8]) -> i32 {
    let mut sum = _mm_setzero_si128();
    for &row in rows {
        let positive = _mm_max_epi16(row, _mm_subs_epi16(_mm_setzero_si128(), row));
        sum = _mm_adds_epi16(sum, positive);
    }
    let pairs = _mm_madd_epi16(sum, _mm_set1_epi16(1));
    // The lanes are at most 65,534 each: 16 bits hold none, but four add up in 32.
    let [a, b] = [pairs, _mm_srli_si128::<8>(pairs)].map(|v| _mm_cvtsi128_si64(v) as u64);
    let both = a + b;
    ((both & 0xFFFF_FFFF) + (both >> 32)) as i32
}

/// [`idct8_add`] with SSE2. The levels are narrowed with saturation, which leaves one past 16
/// bits past [`MOST`] too.
#[inline]
#[target_feature(enable = "sse2")]
fn idct8_add_sse2(d: &[i32; 64], px: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    let mut rows = [_mm_setzero_si128(); 8];
    for (reg, row) in rows.iter_mut().zip(d.as_chunks::<8>().0) {
        let (a, b) = row.split_at(4);
        // SAFETY: each load reads 4 numbers of a half of an array of 8, 4 long.
        *reg = unsafe {
            _mm_packs_epi32(
                _mm_loadu_si128(a.as_ptr().cast::<__m128i>()),
                _mm_loadu_si128(b.as_ptr().cast::<__m128i>()),
            )
        };
    }
    let residual = if size(&rows) <= MOST {
        let rows = pass(transpose(pass(transpose(rows))));
        rows.map(|v| _mm_srai_epi16::<6>(_mm_add_epi16(v, _mm_set1_epi16(32))))
    } else {
        large(d)
    };
    let mut out = [[0u8; 8]; 8];
    for ((o, p), r) in out.iter_mut().zip(px).zip(residual) {
        let bytes = _mm_cvtsi64_si128(i64::from_le_bytes(*p));
        let sum = _mm_adds_epi16(r, _mm_unpacklo_epi8(bytes, _mm_setzero_si128()));
        *o = _mm_cvtsi128_si64(_mm_packus_epi16(sum, sum)).to_le_bytes();
    }
    out
}

/// The residual of a block with larger levels, worked in 32 bits and narrowed with saturation: a
/// number past 16 bits stays past the samples' range whatever sample is added to it.
#[cold]
#[target_feature(enable = "sse2")]
fn large(d: &[i32; 64]) -> [__m128i; 8] {
    let ([l0, l1, l2, l3, l4, l5, l6, l7], [h0, h1, h2, h3, h4, h5, h6, h7]) = idct8::<8>(d);
    [
        _mm_packs_epi32(l0, h0),
        _mm_packs_epi32(l1, h1),
        _mm_packs_epi32(l2, h2),
        _mm_packs_epi32(l3, h3),
        _mm_packs_epi32(l4, h4),
        _mm_packs_epi32(l5, h5),
        _mm_packs_epi32(l6, h6),
        _mm_packs_epi32(l7, h7),
    ]
}
