//! Both chroma components' prediction at eighth samples together, with SSE2
//! ([`crate::simd::chroma_pair`]).
//!
//! The four weights of (8-266) are products of an eighth across and one down, so a sample is
//! worked in two steps that come to the same sum: `8 a + (b - a) fx` along a row, then
//! `8 h + (i - h) fy` between a row's `h` and the next one's `i`, at most 64 times 255, and
//! `(sum + 32) >> 6`. A row's `i` is the next row's `h` and is kept. With one of the eighths 0
//! a step is left out: its sum is 8 times the other's, and `(8 s + 32) >> 6` is `(s + 4) >> 3`.
//! Blocks 4 and 2 wide have both components in one register.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_mullo_epi16, _mm_packus_epi16, _mm_set1_epi16, _mm_setzero_si128,
    _mm_slli_epi16, _mm_srli_epi16, _mm_srli_si128, _mm_sub_epi16, _mm_unpacklo_epi8,
    _mm_unpacklo_epi32,
};

use super::deblock::reg;
use super::mc::{height, store};
use super::rows::{Checked, Cut, Rows};
use crate::mc::interp::Src;

/// [`crate::simd::chroma_pair`] on x86-64.
pub(in crate::simd) fn chroma_pair(
    [cb, cr]: [Src<'_>; 2],
    eighths: (u16, u16),
    (w, h): (usize, usize),
    [to_cb, to_cr]: [&mut [u8; 64]; 2],
) {
    // SAFETY: the functions need SSE2, which `has_sse2` said the processor has before the
    // caller came here.
    unsafe {
        match w {
            8 => {
                for (src, to) in [(cb, to_cb), (cr, to_cr)] {
                    match Checked::<9, false>::of(src).filter(|_| h == 8) {
                        Some(rows) => predict::<8, 8, 1>([rows], eighths, 0, [to]),
                        None => predict::<8, 0, 1>([cut(src)], eighths, h, [to]),
                    }
                }
            }
            4 => {
                let rows = (h == 4).then(|| [cb, cr].map(Checked::<5, false>::of));
                if let Some([Some(a), Some(b)]) = rows {
                    predict::<4, 4, 2>([a, b], eighths, 0, [to_cb, to_cr]);
                } else {
                    predict::<4, 0, 2>([cut(cb), cut(cr)], eighths, h, [to_cb, to_cr]);
                }
            }
            _ => predict::<2, 0, 2>([cut(cb), cut(cr)], eighths, h, [to_cb, to_cr]),
        }
    }
}

/// The rows of `src`, each cut from what is left of the plane.
#[inline(always)]
fn cut(src: Src<'_>) -> Cut<'_> {
    Cut::of(src.lines(0, 0))
}

/// Row `i` of each of `rows` as 8 lanes of 16 bits, and the samples one to the right of
/// them: 8 of the one where the block is 8 wide, else 4 of each of two.
#[inline]
#[target_feature(enable = "sse2")]
fn row<const N: usize>(rows: &mut [impl Rows; N], i: usize) -> [__m128i; 2] {
    let z = _mm_setzero_si128();
    let [v, next] = match &mut rows[..] {
        [a, b] => {
            let (v, u) = (reg(&a.low(i)), reg(&b.low(i)));
            [
                _mm_unpacklo_epi32(v, u),
                _mm_unpacklo_epi32(_mm_srli_si128::<1>(v), _mm_srli_si128::<1>(u)),
            ]
        }
        [a, ..] => {
            let v = reg(&a.low(i));
            [v, _mm_srli_si128::<1>(v)]
        }
        [] => [z; 2],
    };
    [_mm_unpacklo_epi8(v, z), _mm_unpacklo_epi8(next, z)]
}

/// `8 a + (b - a) f` in each lane.
#[inline]
#[target_feature(enable = "sse2")]
fn between(a: __m128i, b: __m128i, f: __m128i) -> __m128i {
    _mm_add_epi16(
        _mm_slli_epi16::<3>(a),
        _mm_mullo_epi16(_mm_sub_epi16(b, a), f),
    )
}

/// Stores the lanes of `v`, 0 to 255 each, as row `i` of the block `W` wide in each output.
#[inline]
#[target_feature(enable = "sse2")]
fn put<const W: usize, const N: usize>(v: __m128i, out: &mut [&mut [u8; 64]; N], i: usize) {
    let mut v = _mm_packus_epi16(v, v);
    for block in out {
        if let Some(row) = block.as_chunks_mut::<8>().0.get_mut(i) {
            store::<W>(row, v);
        }
        v = _mm_srli_si128::<4>(v);
    }
}

/// [`chroma_pair`] of a block `W` wide and `H` high, or `h` where `H` is 0, of `N` components:
/// one where `W` is 8 and both elsewhere.
#[inline]
#[target_feature(enable = "sse2")]
fn predict<const W: usize, const H: usize, const N: usize>(
    mut rows: [impl Rows; N],
    (fx, fy): (u16, u16),
    h: usize,
    mut out: [&mut [u8; 64]; N],
) {
    let h = height::<H>(h).min(8);
    let (across, down) = (_mm_set1_epi16(fx as i16), _mm_set1_epi16(fy as i16));
    let four = _mm_set1_epi16(4);
    if fy == 0 {
        for i in 0..h {
            let [p, q] = row(&mut rows, i);
            let sum = _mm_add_epi16(between(p, q, across), four);
            put::<W, N>(_mm_srli_epi16::<3>(sum), &mut out, i);
        }
    } else if fx == 0 {
        let [mut above, _] = row(&mut rows, 0);
        for i in 0..h {
            let [below, _] = row(&mut rows, i + 1);
            let sum = _mm_add_epi16(between(above, below, down), four);
            put::<W, N>(_mm_srli_epi16::<3>(sum), &mut out, i);
            above = below;
        }
    } else {
        let half = _mm_set1_epi16(32);
        let [p, q] = row(&mut rows, 0);
        let mut above = between(p, q, across);
        for i in 0..h {
            let [p, q] = row(&mut rows, i + 1);
            let below = between(p, q, across);
            let sum = _mm_add_epi16(between(above, below, down), half);
            put::<W, N>(_mm_srli_epi16::<6>(sum), &mut out, i);
            above = below;
        }
    }
}
