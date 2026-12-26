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

use super::mc::{load16, store};
use crate::mc::interp::{Lines, Src};

/// [`crate::simd::chroma_pair`] on x86-64.
pub(in crate::simd) fn chroma_pair(
    [cb, cr]: [Src<'_>; 2],
    eighths: (u16, u16),
    (w, h): (usize, usize),
    [to_cb, to_cr]: [&mut [u8; 64]; 2],
) {
    let (cb, cr) = (cb.lines(0, 0), cr.lines(0, 0));
    let mut unused = [0u8; 64];
    // SAFETY: the functions need SSE2, which `has_sse2` said the processor has before the
    // caller came here.
    unsafe {
        match w {
            8 => {
                predict::<8>([cb; 2], eighths, h, [to_cb, &mut unused]);
                predict::<8>([cr; 2], eighths, h, [to_cr, &mut unused]);
            }
            4 => predict::<4>([cb, cr], eighths, h, [to_cb, to_cr]),
            _ => predict::<2>([cb, cr], eighths, h, [to_cb, to_cr]),
        }
    }
}

/// The next row of each of `lines` as 8 lanes of 16 bits, and the samples one to the right of
/// them: 8 of the first where the block is `W` = 8 wide, else 4 of each.
#[inline]
#[target_feature(enable = "sse2")]
fn row<const W: usize>([a, b]: &mut [Lines<'_>; 2]) -> [__m128i; 2] {
    let z = _mm_setzero_si128();
    let v = load16(a.row());
    let next = _mm_srli_si128::<1>(v);
    let [v, next] = if W == 8 {
        [v, next]
    } else {
        let u = load16(b.row());
        [
            _mm_unpacklo_epi32(v, u),
            _mm_unpacklo_epi32(next, _mm_srli_si128::<1>(u)),
        ]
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

/// Stores the lanes of `v`, 0 to 255 each, as a row of the block `W` wide in each output.
#[inline]
#[target_feature(enable = "sse2")]
fn put<const W: usize>(v: __m128i, a: &mut [u8; 8], b: &mut [u8; 8]) {
    let v = _mm_packus_epi16(v, v);
    store::<W>(a, v);
    if W != 8 {
        store::<W>(b, _mm_srli_si128::<4>(v));
    }
}

/// [`chroma_pair`] of a block `W` wide, of one component where `W` is 8 and of both elsewhere.
#[inline]
#[target_feature(enable = "sse2")]
fn predict<const W: usize>(
    mut lines: [Lines<'_>; 2],
    (fx, fy): (u16, u16),
    h: usize,
    [a, b]: [&mut [u8; 64]; 2],
) {
    let rows = a.as_chunks_mut::<8>().0.iter_mut();
    let rows = rows.zip(b.as_chunks_mut::<8>().0).take(h);
    let (across, down) = (_mm_set1_epi16(fx as i16), _mm_set1_epi16(fy as i16));
    let four = _mm_set1_epi16(4);
    if fy == 0 {
        for (a, b) in rows {
            let [p, q] = row::<W>(&mut lines);
            let sum = _mm_add_epi16(between(p, q, across), four);
            put::<W>(_mm_srli_epi16::<3>(sum), a, b);
        }
    } else if fx == 0 {
        let [mut above, _] = row::<W>(&mut lines);
        for (a, b) in rows {
            let [below, _] = row::<W>(&mut lines);
            let sum = _mm_add_epi16(between(above, below, down), four);
            put::<W>(_mm_srli_epi16::<3>(sum), a, b);
            above = below;
        }
    } else {
        let half = _mm_set1_epi16(32);
        let [p, q] = row::<W>(&mut lines);
        let mut above = between(p, q, across);
        for (a, b) in rows {
            let [p, q] = row::<W>(&mut lines);
            let below = between(p, q, across);
            let sum = _mm_add_epi16(between(above, below, down), half);
            put::<W>(_mm_srli_epi16::<6>(sum), a, b);
            above = below;
        }
    }
}
