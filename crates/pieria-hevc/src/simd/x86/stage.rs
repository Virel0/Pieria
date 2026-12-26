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
        dct(&lines, used, round, &mut sums);
        for (l, eight) in (0..N).step_by(8).zip(sums.as_chunks::<8>().0) {
            let mut done = [zero; 8];
            for (to, &[low, high]) in done.iter_mut().zip(eight) {
                // Saturating to 16 bits is the clip each stage ends with.
                *to = _mm_packs_epi32(_mm_sra_epi32(low, shift), _mm_sra_epi32(high, shift));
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

/// Two rows' numbers for a sample, in turns: what a register of two lines in turns is multiplied
/// by. Aligned, so that the multiplication reads them itself.
#[derive(Clone, Copy)]
#[repr(align(16))]
struct Pair([i16; 8]);

/// For the DCTs of 4, 8, 16 and 32, and each sample of their first half: the numbers of their
/// odd rows by twos, 1 and 3, 5 and 7, and on.
static ODD: [[[Pair; 8]; 16]; 4] = {
    let mut out = [[[Pair([0; 8]); 8]; 16]; 4];
    let mut s = 0;
    while s < 4 {
        let size = 4 << s;
        let mut k = 0;
        while k < size / 2 {
            let mut i = 0;
            while i < size / 4 {
                #[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
                {
                    let every = 32 / size;
                    let (p, q) = (DCT[(4 * i + 1) * every][k], DCT[(4 * i + 3) * every][k]);
                    let (p, q) = (p as i16, q as i16);
                    out[s][k][i] = Pair([p, q, p, q, p, q, p, q]);
                }
                i += 1;
            }
            k += 1;
        }
        s += 1;
    }
    out
};

/// The inverse DCT of eight columns, whose lines past the first `used` are zero, each sum with
/// `round` added.
#[inline]
#[target_feature(enable = "sse4.1")]
fn dct<const N: usize>(lines: &[__m128i; N], used: usize, round: __m128i, out: &mut [Eight; N]) {
    let (first, middle) = (lines.first().copied(), lines.get(N / 2).copied());
    if let ([a, b, ..], Some(first), Some(middle)) = (&mut out[..], first, middle) {
        let [low, high] = products(first, middle, 64, 64);
        *a = [_mm_add_epi32(low, round), _mm_add_epi32(high, round)];
        let [low, high] = products(first, middle, 64, -64);
        *b = [_mm_add_epi32(low, round), _mm_add_epi32(high, round)];
    }
    odd::<N, 4>(lines, used, 0, out);
    odd::<N, 8>(lines, used, 1, out);
    if N >= 16 {
        odd::<N, 16>(lines, used, 2, out);
    }
    if N >= 32 {
        odd::<N, 32>(lines, used, 3, out);
    }
}

/// Makes the sums of the DCT of `SIZE` from those of half of it, the first of `out`, and from
/// the lines that are its odd ones. `at` is its place in [`ODD`].
#[inline]
#[target_feature(enable = "sse4.1")]
fn odd<const N: usize, const SIZE: usize>(
    lines: &[__m128i; N],
    used: usize,
    at: usize,
    out: &mut [Eight; N],
) {
    let Some(by) = ODD.get(at) else {
        return;
    };
    // How many of the odd lines' fours hold anything: often one. Each count has its own loops,
    // whose lengths are known when compiled.
    let fours = used.div_ceil(N / SIZE).saturating_sub(1).div_ceil(4);
    match fours.min(SIZE / 4) {
        0 => odd_of::<N, SIZE, 0>(lines, by, out),
        1 => odd_of::<N, SIZE, 1>(lines, by, out),
        2 => odd_of::<N, SIZE, 2>(lines, by, out),
        3 | 4 => odd_of::<N, SIZE, 4>(lines, by, out),
        _ => odd_of::<N, SIZE, 8>(lines, by, out),
    }
}

/// [`odd`] where nothing but the first `F` fours of odd lines holds anything.
#[inline]
#[target_feature(enable = "sse4.1")]
fn odd_of<const N: usize, const SIZE: usize, const F: usize>(
    lines: &[__m128i; N],
    by: &[[Pair; 8]; 16],
    out: &mut [Eight; N],
) {
    let zero = _mm_setzero_si128();
    // The odd lines by twos, in turns.
    let mut pairs = [[zero; 2]; F];
    for (i, to) in pairs.iter_mut().enumerate() {
        let line = |j: usize| lines.get(j * (N / SIZE)).copied().unwrap_or(zero);
        let (v, w) = (line(4 * i + 1), line(4 * i + 3));
        *to = [_mm_unpacklo_epi16(v, w), _mm_unpackhi_epi16(v, w)];
    }
    let (low, high) = out.split_at_mut(SIZE / 2);
    let far = high.iter_mut().take(SIZE / 2).rev();
    for ((even, far), by) in low.iter_mut().zip(far).zip(by) {
        let mut sums = [zero; 2];
        for (&[low, high], by) in pairs
            .iter()
            .zip(by.first_chunk::<F>().into_iter().flatten())
        {
            let by = load(&by.0);
            sums = add(sums, [_mm_madd_epi16(low, by), _mm_madd_epi16(high, by)]);
        }
        (*even, *far) = (add(*even, sums), sub(*even, sums));
    }
}
