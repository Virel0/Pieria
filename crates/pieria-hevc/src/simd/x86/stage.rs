//! A stage of the inverse transforms with SSE4.1 ([`crate::simd`] says how it is exact): what
//! [`crate::transform::stage`] works out four columns at a time, eight at a time.

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_cvtsi32_si128, _mm_madd_epi16, _mm_packs_epi32, _mm_set1_epi32,
    _mm_setzero_si128, _mm_sra_epi32, _mm_sub_epi32, _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

use super::{first, load, pair, turned, unload};
use crate::transform::matrix::DCT;
use crate::transform::stage::DST;

/// The sums of eight columns: of the first four, and of the others.
type Eight = [__m128i; 2];

/// [`crate::simd::stage`] with SSE4.1, for a block of `N`.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn stage<const N: usize>(
    input: &[i16],
    [used, columns]: [usize; 2],
    shift: u32,
    out: &mut [i16],
) {
    let round = _mm_set1_epi32(1 << (shift - 1));
    let shift = _mm_cvtsi32_si128(shift as i32);
    let zero = _mm_setzero_si128();
    for (x, out) in (0..columns).step_by(8).zip(out.chunks_exact_mut(8 * N)) {
        let mut lines = [zero; N];
        for (y, line) in lines.iter_mut().enumerate().take(used) {
            *line = load(&first(input, y * N + x));
        }
        let mut sums = [[zero; 2]; N];
        dct(&lines, used, &mut sums);
        for (l, eight) in (0..N).step_by(8).zip(sums.as_chunks::<8>().0) {
            let mut done = [zero; 8];
            for (to, &[low, high]) in done.iter_mut().zip(eight) {
                // Saturating to 16 bits is the clip each stage ends with.
                *to = _mm_packs_epi32(
                    _mm_sra_epi32(_mm_add_epi32(low, round), shift),
                    _mm_sra_epi32(_mm_add_epi32(high, round), shift),
                );
            }
            for (line, v) in out.as_chunks_mut::<N>().0.iter_mut().zip(turned(done)) {
                if let Some(to) = line.get_mut(l..).and_then(|l| l.first_chunk_mut()) {
                    *to = unload(v);
                }
            }
        }
    }
}

/// [`crate::simd::stage`] with SSE4.1 for a block of 4, by the inverse DST if `sine`, every
/// column of it.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn stage_4(input: &[i16], sine: bool, shift: u32, out: &mut [i16]) {
    let round = _mm_set1_epi32(1 << (shift - 1));
    let shift = _mm_cvtsi32_si128(shift as i32);
    let (top, bottom) = (load(&first(input, 0)), load(&first(input, 8)));
    // The first line beside the third, and the second beside the fourth.
    let even = _mm_unpacklo_epi16(top, bottom);
    let odd = _mm_unpackhi_epi16(top, bottom);
    let sums = if sine {
        let [r0, r1, r2, r3] = DST.map(|row| row.map(|v| v as i16));
        let sum = |k: usize| {
            let [a, b, c, d] = [r0, r1, r2, r3].map(|row| row.get(k).copied().unwrap_or(0));
            _mm_add_epi32(
                _mm_madd_epi16(even, pair(a, c)),
                _mm_madd_epi16(odd, pair(b, d)),
            )
        };
        [sum(0), sum(1), sum(2), sum(3)]
    } else {
        let (e0, e1) = (
            _mm_madd_epi16(even, pair(64, 64)),
            _mm_madd_epi16(even, pair(64, -64)),
        );
        let (o0, o1) = (
            _mm_madd_epi16(odd, pair(83, 36)),
            _mm_madd_epi16(odd, pair(36, -83)),
        );
        [
            _mm_add_epi32(e0, o0),
            _mm_add_epi32(e1, o1),
            _mm_sub_epi32(e1, o1),
            _mm_sub_epi32(e0, o0),
        ]
    };
    let [a, b, c, d] = sums.map(|sum| _mm_sra_epi32(_mm_add_epi32(sum, round), shift));
    // Saturating to 16 bits is the clip each stage ends with.
    let (ab, cd) = (_mm_packs_epi32(a, b), _mm_packs_epi32(c, d));
    let (ac, bd) = (_mm_unpacklo_epi16(ab, cd), _mm_unpackhi_epi16(ab, cd));
    let lines = [_mm_unpacklo_epi16(ac, bd), _mm_unpackhi_epi16(ac, bd)];
    for (to, v) in out.as_chunks_mut::<8>().0.iter_mut().zip(lines) {
        *to = unload(v);
    }
}

/// `a` times `p` plus `b` times `q`, in 32 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
fn products(a: __m128i, b: __m128i, p: i16, q: i16) -> Eight {
    let by = pair(p, q);
    [
        _mm_madd_epi16(_mm_unpacklo_epi16(a, b), by),
        _mm_madd_epi16(_mm_unpackhi_epi16(a, b), by),
    ]
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn add([a, b]: Eight, [c, d]: Eight) -> Eight {
    [_mm_add_epi32(a, c), _mm_add_epi32(b, d)]
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn sub([a, b]: Eight, [c, d]: Eight) -> Eight {
    [_mm_sub_epi32(a, c), _mm_sub_epi32(b, d)]
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn dct<const N: usize>(lines: &[__m128i; N], used: usize, out: &mut [Eight; N]) {
    let zero = _mm_setzero_si128();
    let line = |at: usize| lines.get(at).copied().unwrap_or(zero);
    if let [a, b, ..] = &mut out[..] {
        *a = products(line(0), line(N / 2), 64, 64);
        *b = products(line(0), line(N / 2), 64, -64);
    }
    let mut size = 4;
    while size <= N {
        let (step, every) = (N / size, 32 / size);
        let mut odd = [[zero; 2]; N];
        // The odd lines by twos: 1 and 3, 5 and 7, and on.
        for j in (1..size).step_by(4).take_while(|j| j * step < used) {
            let (Some(p), Some(q)) = (DCT.get(j * every), DCT.get((j + 2) * every)) else {
                break;
            };
            let (v, w) = (line(j * step), line((j + 2) * step));
            for ((sum, &p), &q) in odd.iter_mut().zip(p).zip(q).take(size / 2) {
                *sum = add(*sum, products(v, w, p.into(), q.into()));
            }
        }
        let (low, high) = out.split_at_mut(size / 2);
        let far = high.iter_mut().take(size / 2).rev();
        for ((even, &odd), far) in low.iter_mut().zip(&odd).zip(far) {
            (*even, *far) = (add(*even, odd), sub(*even, odd));
        }
        size *= 2;
    }
}
