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
use super::mc::lay;
use super::rows::{Rows, copied, held, of_copy};
use crate::mc::interp::{Src, weights};
use crate::simd::window::Window;

/// [`crate::simd::chroma_pair`] on x86-64.
pub(in crate::simd) fn chroma_pair(
    srcs: [Src<'_>; 2],
    eighths: (u16, u16),
    wh: (usize, usize),
    [to_cb, to_cr]: [&mut [u8; 64]; 2],
) {
    chroma_put(srcs, eighths, wh, [to_cb, to_cr], (0, 8));
}

/// [`crate::simd::chroma_put`] on x86-64.
pub(in crate::simd) fn chroma_put(
    [cb, cr]: [Src<'_>; 2],
    eighths: (u16, u16),
    (w, h): (usize, usize),
    [to_cb, to_cr]: [&mut [u8]; 2],
    (first, stride): (usize, usize),
) -> bool {
    let [Some(from_cb), Some(from_cr)] = [cb, cr].map(held) else {
        let [cb, cr] = [cb, cr].map(copied);
        let copies = [of_copy(&cb), of_copy(&cr)];
        let there = copies.map(held::<9, 16>).iter().all(Option::is_some);
        let to = [to_cb, to_cr];
        return there && chroma_put(copies, eighths, (w, h), to, (first, stride));
    };
    // SAFETY: the functions need SSSE3, which `has_ssse3` said the processor has before the
    // caller came here.
    unsafe {
        match w {
            8 => {
                let to = [to_cb, to_cr].map(|to| Window::new(to, first, stride));
                let [Some(to_cb), Some(to_cr)] = to else {
                    return false;
                };
                predict::<8, 1>([from_cb], eighths, h, [to_cb]);
                predict::<8, 1>([from_cr], eighths, h, [to_cr]);
                true
            }
            4 => both::<4>(
                [from_cb, from_cr],
                eighths,
                h,
                [to_cb, to_cr],
                (first, stride),
            ),
            _ => both::<2>(
                [from_cb, from_cr],
                eighths,
                h,
                [to_cb, to_cr],
                (first, stride),
            ),
        }
    }
}

/// [`chroma_put`] of blocks `W` wide, 4 or 2: both components' rows side by side.
#[inline]
#[target_feature(enable = "ssse3")]
fn both<const W: usize>(
    rows: [Rows<'_, 9, 16>; 2],
    eighths: (u16, u16),
    h: usize,
    to: [&mut [u8]; 2],
    (first, stride): (usize, usize),
) -> bool {
    let [Some(to_cb), Some(to_cr)] = to.map(|to| Window::new(to, first, stride)) else {
        return false;
    };
    predict::<W, 2>(rows, eighths, h, [to_cb, to_cr]);
    true
}

/// Row `i` of each of `rows` as pairs of bytes, each sample beside the one to the right of it:
/// 8 pairs of the one where the block is 8 wide, else 4 of each of two.
#[inline]
#[target_feature(enable = "ssse3")]
fn row<const N: usize>(rows: &[Rows<'_, 9, 16>; N], i: usize) -> __m128i {
    match &rows[..] {
        [a, b] => {
            let v = _mm_unpacklo_epi64(reg(&a.row(i)), reg(&b.row(i)));
            let pairs = _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 8, 9, 9, 10, 10, 11, 11, 12);
            _mm_shuffle_epi8(v, pairs)
        }
        [a, ..] => {
            let pairs = _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8);
            _mm_shuffle_epi8(reg(&a.row(i)), pairs)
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
fn put<const W: usize, const N: usize>(v: __m128i, to: &mut [Window<'_, W, 8>; N], i: usize) {
    let mut v = _mm_packus_epi16(v, v);
    for block in to {
        lay(block, i, v);
        v = _mm_srli_si128::<4>(v);
    }
}

/// [`chroma_put`] of a block `W` wide and `h` high, 8 at most, of `N` components: one where `W`
/// is 8 and both elsewhere.
#[target_feature(enable = "ssse3")]
fn predict<const W: usize, const N: usize>(
    rows: [Rows<'_, 9, 16>; N],
    (fx, fy): (u16, u16),
    h: usize,
    mut to: [Window<'_, W, 8>; N],
) {
    let h = h.min(8);
    let [wa, wb, wc, wd] = weights((fx, fy));
    let (top, bottom) = (taps(wa, wb), taps(wc, wd));
    let half = _mm_set1_epi16(32);
    let mut above = row(&rows, 0);
    for i in 0..h {
        let mut sum = _mm_maddubs_epi16(above, top);
        if fy != 0 {
            above = row(&rows, i + 1);
            sum = _mm_add_epi16(sum, _mm_maddubs_epi16(above, bottom));
        } else if i + 1 < h {
            above = row(&rows, i + 1);
        }
        put::<W, N>(_mm_srli_epi16::<6>(_mm_add_epi16(sum, half)), &mut to, i);
    }
}
