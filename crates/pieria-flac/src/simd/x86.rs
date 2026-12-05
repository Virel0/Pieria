//! x86-64: SSE2, which every x86-64 processor has, and PCLMULQDQ, which some lack; both are
//! checked for at run time.

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_and_si128, _mm_clmulepi64_si128, _mm_cvtsi128_si32,
    _mm_cvtsi128_si64, _mm_madd_epi16, _mm_packs_epi32, _mm_set_epi32, _mm_set_epi64x,
    _mm_set1_epi32, _mm_setr_epi16, _mm_setzero_si128, _mm_shuffle_epi32, _mm_srai_epi32,
    _mm_unpackhi_epi64,
};

use super::SPLIT;

/// Whether the processor has SSE2: always, on x86-64, which the compiler assumes, but checked
/// like every other feature here.
pub(super) fn has_sse2() -> bool {
    std::arch::is_x86_feature_detected!("sse2")
}

/// [`super::Far::sum`] on x86-64.
#[inline(always)]
pub(super) fn far_sum<const HALVES: bool>(lanes: &[i16; 32], window: &[i32]) -> i64 {
    // SAFETY: `sum_sse2` only needs SSE2, which every x86-64 processor has, and a `Far` is
    // only made once `has_sse2` said so.
    unsafe { sum_sse2::<HALVES>(lanes, window) }
}

/// [`super::Far::sum`] with SSE2: eight samples at a time, cut to 16 bits (saturating, which changes
/// nothing as they fit), or split, times eight coefficients, added in pairs into four 32-bit
/// sums. The coefficients line up with the end of `lanes`' used part, as `window` is as long.
#[inline]
#[target_feature(enable = "sse2")]
fn sum_sse2<const HALVES: bool>(lanes: &[i16; 32], window: &[i32]) -> i64 {
    let (groups, _) = window.as_chunks::<8>();
    let (lanes, _) = lanes.as_chunks::<8>();
    let low_bits = _mm_set1_epi32((1 << SPLIT) - 1);
    let (mut low, mut high) = (_mm_setzero_si128(), _mm_setzero_si128());
    for (&[s0, s1, s2, s3, s4, s5, s6, s7], &[c0, c1, c2, c3, c4, c5, c6, c7]) in
        groups.iter().zip(lanes)
    {
        let c = _mm_setr_epi16(c0, c1, c2, c3, c4, c5, c6, c7);
        let (a, b) = (_mm_set_epi32(s3, s2, s1, s0), _mm_set_epi32(s7, s6, s5, s4));
        if HALVES {
            let (al, bl) = (_mm_and_si128(a, low_bits), _mm_and_si128(b, low_bits));
            let (ah, bh) = (
                _mm_srai_epi32::<{ SPLIT as i32 }>(a),
                _mm_srai_epi32::<{ SPLIT as i32 }>(b),
            );
            low = _mm_add_epi32(low, _mm_madd_epi16(_mm_packs_epi32(al, bl), c));
            high = _mm_add_epi32(high, _mm_madd_epi16(_mm_packs_epi32(ah, bh), c));
        } else {
            low = _mm_add_epi32(low, _mm_madd_epi16(_mm_packs_epi32(a, b), c));
        }
    }
    let total = |v: __m128i| {
        let v = _mm_add_epi32(v, _mm_shuffle_epi32::<0b11_10_11_10>(v));
        let v = _mm_add_epi32(v, _mm_shuffle_epi32::<0b01_01_01_01>(v));
        i64::from(_mm_cvtsi128_si32(v))
    };
    (total(high) << SPLIT) + total(low)
}

/// [`super::fold_crc16`] on x86-64.
pub(super) fn fold_crc16(data: &[u8]) -> Option<([u8; 16], &[u8])> {
    if !std::arch::is_x86_feature_detected!("pclmulqdq") {
        return None;
    }
    // SAFETY: `fold_clmul` only needs PCLMULQDQ (and SSE2, which every x86-64 processor has),
    // and the processor was just found to have it.
    Some(unsafe { fold_clmul(data) })
}

/// [`super::fold`] with PCLMULQDQ.
#[target_feature(enable = "pclmulqdq")]
fn fold_clmul(data: &[u8]) -> ([u8; 16], &[u8]) {
    super::fold(data, |a, b| {
        let product: __m128i =
            _mm_clmulepi64_si128(_mm_set_epi64x(0, a as i64), _mm_set_epi64x(0, b as i64), 0);
        let low = _mm_cvtsi128_si64(product) as u64;
        let high = _mm_cvtsi128_si64(_mm_unpackhi_epi64(product, product)) as u64;
        u128::from(high) << 64 | u128::from(low)
    })
}
