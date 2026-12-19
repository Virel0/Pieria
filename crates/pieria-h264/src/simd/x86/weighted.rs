//! Weighted prediction with SSE2 ([`crate::simd::put_mixed`]): the two predictions' samples
//! side by side as 16-bit pairs, each pair multiplied by the pair of weights and added in one
//! instruction, into 32-bit lanes. There is no `unsafe` here but the call of the function
//! compiled for SSE2.

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_cvtsi32_si128, _mm_cvtsi64_si128, _mm_cvtsi128_si64,
    _mm_madd_epi16, _mm_packs_epi32, _mm_packus_epi16, _mm_set1_epi32, _mm_setzero_si128,
    _mm_sra_epi32, _mm_unpackhi_epi8, _mm_unpacklo_epi8,
};

use super::deblock::{bytes, reg};
use crate::simd::weighted::Mix;
use crate::simd::window::Window;

/// [`crate::simd::put_mixed`] on x86-64, for rows that lie in the plane.
#[inline(always)]
pub(in crate::simd) fn put_mixed<const W: usize, const P: usize>(
    to: &mut Window<'_, W, W>,
    rows: (&[[u8; P]; W], &[[u8; P]; W]),
    m: &Mix,
) {
    // SAFETY: `put_mixed_sse2` needs SSE2, which `has_sse2` said the processor has before the
    // caller came here.
    unsafe { put_mixed_sse2(to, rows, m) }
}

/// A [`Mix`] in registers: the pair of weights in every 32-bit lane, and the rounding, shift
/// and offset.
#[derive(Clone, Copy)]
struct Consts {
    w: __m128i,
    round: __m128i,
    shift: __m128i,
    offset: __m128i,
}

/// Eight samples weighted: `pairs` holds them as bytes, each of the first prediction's
/// followed by the second's. The eight results are 16-bit lanes, saturated, which clipping
/// to 8 bits after gives the same as clipping the 32-bit sums.
#[inline]
#[target_feature(enable = "sse2")]
fn mix8(pairs: __m128i, k: Consts) -> __m128i {
    let z = _mm_setzero_si128();
    let half = |words: __m128i| {
        let sums = _mm_add_epi32(_mm_madd_epi16(words, k.w), k.round);
        _mm_add_epi32(_mm_sra_epi32(sums, k.shift), k.offset)
    };
    _mm_packs_epi32(
        half(_mm_unpacklo_epi8(pairs, z)),
        half(_mm_unpackhi_epi8(pairs, z)),
    )
}

/// The first `W` samples of a row, 8 at most, as the low half of a register, zeros after them: no more
/// is read than the block's own samples, which were stored `W` at a time.
#[inline]
#[target_feature(enable = "sse2")]
fn low<const W: usize, const P: usize>(row: &[u8; P]) -> __m128i {
    let mut bytes = [0u8; 8];
    for (d, &s) in bytes.iter_mut().zip(row).take(W) {
        *d = s;
    }
    _mm_cvtsi64_si128(i64::from_le_bytes(bytes))
}

/// [`crate::simd::put_mixed`] with SSE2: a row of 16 as two halves of 8, a narrower one as
/// its samples and zeros.
#[inline]
#[target_feature(enable = "sse2")]
fn put_mixed_sse2<const W: usize, const P: usize>(
    to: &mut Window<'_, W, W>,
    (rows0, rows1): (&[[u8; P]; W], &[[u8; P]; W]),
    m: &Mix,
) {
    let [w0, w1] = m.w;
    let k = Consts {
        w: _mm_set1_epi32(i32::from(w1) << 16 | i32::from(w0 as u16)),
        round: _mm_set1_epi32(m.round),
        shift: _mm_cvtsi32_si128(m.shift as i32),
        offset: _mm_set1_epi32(m.offset),
    };
    for (i, (r0, r1)) in rows0.iter().zip(rows1).enumerate() {
        if let (Some(a), Some(b)) = (r0.first_chunk::<16>(), r1.first_chunk::<16>())
            && W == 16
        {
            let (a, b) = (reg(a), reg(b));
            let low = mix8(_mm_unpacklo_epi8(a, b), k);
            let high = mix8(_mm_unpackhi_epi8(a, b), k);
            to.put(i, 0, bytes(_mm_packus_epi16(low, high)));
        } else {
            let sums = mix8(_mm_unpacklo_epi8(low::<W, P>(r0), low::<W, P>(r1)), k);
            let out = _mm_cvtsi128_si64(_mm_packus_epi16(sums, sums)).to_le_bytes();
            if let Some(samples) = out.first_chunk::<W>() {
                to.put(i, 0, *samples);
            }
        }
    }
}
