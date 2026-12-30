//! Both chroma components' prediction at eighth samples together, with SSSE3
//! ([`crate::simd::chroma_pair`]).
//!
//! A row's samples are laid out in pairs of bytes, each beside the one to its right, and a pair
//! is multiplied by its two weights of (8-266) and added in one instruction: a sample is a pair
//! of its row and one of the row below, whose pairs are kept for the next row. The four weights
//! add up to 64, so a sum is at most 64 times 255. At a vector with no vertical fraction the
//! lower pair's weights are 0 and it is left out. Blocks 4 and 2 wide have both components in
//! one register.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_maddubs_epi16, _mm_packus_epi16, _mm_set1_epi16, _mm_setr_epi8,
    _mm_setzero_si128, _mm_shuffle_epi8, _mm_srli_epi16, _mm_srli_si128, _mm_unpacklo_epi64,
};

use super::deblock::reg;
use super::mc::{height, store};
use super::rows::{Checked, Cut, Rows};
use crate::mc::interp::{Src, weights};

/// [`crate::simd::chroma_pair`] on x86-64.
pub(in crate::simd) fn chroma_pair(
    [cb, cr]: [Src<'_>; 2],
    eighths: (u16, u16),
    (w, h): (usize, usize),
    [to_cb, to_cr]: [&mut [u8; 64]; 2],
) {
    // SAFETY: the functions need SSSE3, which `has_ssse3` said the processor has before the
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

/// Row `i` of each of `rows` as pairs of bytes, each sample beside the one to the right of it:
/// 8 pairs of the one where the block is 8 wide, else 4 of each of two.
#[inline]
#[target_feature(enable = "ssse3")]
fn row<const N: usize>(rows: &mut [impl Rows; N], i: usize) -> __m128i {
    match &mut rows[..] {
        [a, b] => {
            let v = _mm_unpacklo_epi64(reg(&a.low(i)), reg(&b.low(i)));
            let pairs = _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 8, 9, 9, 10, 10, 11, 11, 12);
            _mm_shuffle_epi8(v, pairs)
        }
        [a, ..] => {
            let pairs = _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8);
            _mm_shuffle_epi8(reg(&a.low(i)), pairs)
        }
        [] => _mm_setzero_si128(),
    }
}

/// The weights `a` and `b`, at most 64 each, of the two samples of every pair of bytes.
#[inline]
#[target_feature(enable = "sse2")]
fn taps(a: u16, b: u16) -> __m128i {
    _mm_set1_epi16((a | b << 8) as i16)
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
#[target_feature(enable = "ssse3")]
fn predict<const W: usize, const H: usize, const N: usize>(
    mut rows: [impl Rows; N],
    (fx, fy): (u16, u16),
    h: usize,
    mut out: [&mut [u8; 64]; N],
) {
    let h = height::<H>(h).min(8);
    let [wa, wb, wc, wd] = weights((fx, fy));
    let (top, bottom) = (taps(wa, wb), taps(wc, wd));
    let half = _mm_set1_epi16(32);
    let mut above = row(&mut rows, 0);
    for i in 0..h {
        let mut sum = _mm_maddubs_epi16(above, top);
        if fy != 0 {
            above = row(&mut rows, i + 1);
            sum = _mm_add_epi16(sum, _mm_maddubs_epi16(above, bottom));
        } else if i + 1 < h {
            above = row(&mut rows, i + 1);
        }
        put::<W, N>(_mm_srli_epi16::<6>(_mm_add_epi16(sum, half)), &mut out, i);
    }
}
