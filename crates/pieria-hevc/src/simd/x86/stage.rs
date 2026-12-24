//! A stage of the inverse transforms with SSE4.1 ([`crate::simd`] says how it is exact): what
//! [`crate::transform::stage`] works out four columns at a time, eight at a time.

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_cvtsi32_si128, _mm_madd_epi16, _mm_packs_epi32, _mm_set1_epi32,
    _mm_setzero_si128, _mm_sra_epi32, _mm_sub_epi32, _mm_unpackhi_epi16, _mm_unpackhi_epi64,
    _mm_unpacklo_epi16, _mm_unpacklo_epi64,
};

use super::{first, load, pair, unload};
use crate::transform::matrix::DCT;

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

/// An 8 by 8 block with its lines and columns swapped.
#[inline]
#[target_feature(enable = "sse4.1")]
fn turned([a, b, c, d, e, f, g, h]: [__m128i; 8]) -> [__m128i; 8] {
    let (ac, ac1) = (_mm_unpacklo_epi16(a, c), _mm_unpackhi_epi16(a, c));
    let (bd, bd1) = (_mm_unpacklo_epi16(b, d), _mm_unpackhi_epi16(b, d));
    let (eg, eg1) = (_mm_unpacklo_epi16(e, g), _mm_unpackhi_epi16(e, g));
    let (fh, fh1) = (_mm_unpacklo_epi16(f, h), _mm_unpackhi_epi16(f, h));
    let [t0, t1] = [_mm_unpacklo_epi16(ac, bd), _mm_unpackhi_epi16(ac, bd)];
    let [t2, t3] = [_mm_unpacklo_epi16(ac1, bd1), _mm_unpackhi_epi16(ac1, bd1)];
    let [u0, u1] = [_mm_unpacklo_epi16(eg, fh), _mm_unpackhi_epi16(eg, fh)];
    let [u2, u3] = [_mm_unpacklo_epi16(eg1, fh1), _mm_unpackhi_epi16(eg1, fh1)];
    [
        _mm_unpacklo_epi64(t0, u0),
        _mm_unpackhi_epi64(t0, u0),
        _mm_unpacklo_epi64(t1, u1),
        _mm_unpackhi_epi64(t1, u1),
        _mm_unpacklo_epi64(t2, u2),
        _mm_unpackhi_epi64(t2, u2),
        _mm_unpacklo_epi64(t3, u3),
        _mm_unpackhi_epi64(t3, u3),
    ]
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
