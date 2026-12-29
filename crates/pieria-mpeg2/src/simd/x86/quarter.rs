//! MPEG-4 Part 2's quarter-sample predictions (`crate::quarter`) with SSE4.1: the samples of two
//! taps side by side, multiplied by their weights and added in one instruction, eight half samples
//! at a time.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_and_si128, _mm_avg_epu8, _mm_maddubs_epi16, _mm_packus_epi16,
    _mm_set1_epi8, _mm_set1_epi16, _mm_setzero_si128, _mm_shuffle_epi8, _mm_srai_epi16,
    _mm_sub_epi8, _mm_unpackhi_epi8, _mm_unpacklo_epi8, _mm_unpacklo_epi64, _mm_xor_si128,
};

use super::predict::{load, low};
use crate::predict::{Target, View};
use crate::quarter::Quarter;
use crate::simd::rows::Rows;
use crate::simd::taps::{END, START, WHOLE, mirrored};

/// The weights of taps 0 and 1, 2 and 3, 4 and 5, and 6 and 7, the first of each two in the low byte.
const WEIGHTS: [[i8; 2]; 4] = [[-1, 3], [-6, 20], [20, -6], [3, -1]];

/// The tables' taps two by two, their places side by side.
const fn pairs(taps: &[[u8; 8]; 8]) -> [[u8; 16]; 4] {
    let [a, b, c, d, e, f, g, h] = taps;
    [side(a, b), side(c, d), side(e, f), side(g, h)]
}

const fn side(a: &[u8; 8], b: &[u8; 8]) -> [u8; 16] {
    let [a0, a1, a2, a3, a4, a5, a6, a7] = *a;
    let [b0, b1, b2, b3, b4, b5, b6, b7] = *b;
    [
        a0, b0, a1, b1, a2, b2, a3, b3, a4, b4, a5, b5, a6, b6, a7, b7,
    ]
}

const START_PAIRS: [[u8; 16]; 4] = pairs(&START);
const END_PAIRS: [[u8; 16]; 4] = pairs(&END);
const WHOLE_PAIRS: [[u8; 16]; 4] = pairs(&WHOLE);

/// How halves round: what is added to a sum of taps, and a 1 in each byte to round means down.
#[derive(Clone, Copy)]
struct Round {
    sum: __m128i,
    floor: __m128i,
}

/// The mean of `a` and `b`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn mean(a: __m128i, b: __m128i, round: Round) -> __m128i {
    let odd = _mm_and_si128(_mm_xor_si128(a, b), round.floor);
    _mm_sub_epi8(_mm_avg_epu8(a, b), odd)
}

/// Eight half samples in 16 bits from their taps two by two, samples side by side.
#[inline]
#[target_feature(enable = "sse4.1")]
fn halves([a, b, c, d]: [__m128i; 4], round: Round) -> __m128i {
    let weighed = |v, w: [i8; 2]| {
        _mm_maddubs_epi16(v, _mm_set1_epi16(i16::from_le_bytes(w.map(|w| w as u8))))
    };
    let [wa, wb, wc, wd] = WEIGHTS;
    let sum = _mm_add_epi16(
        _mm_add_epi16(weighed(a, wa), weighed(b, wb)),
        _mm_add_epi16(weighed(c, wc), weighed(d, wd)),
    );
    _mm_srai_epi16::<5>(_mm_add_epi16(sum, round.sum))
}

/// The half samples after each of `here`'s, `next` being the samples one to the right.
#[inline]
#[target_feature(enable = "sse4.1")]
fn across<const W: usize>(here: __m128i, next: __m128i, round: Round) -> __m128i {
    let filtered =
        |line, pairs: &[[u8; 16]; 4]| halves(pairs.map(|p| _mm_shuffle_epi8(line, load(p))), round);
    if W == 16 {
        _mm_packus_epi16(filtered(here, &START_PAIRS), filtered(next, &END_PAIRS))
    } else {
        let sums = filtered(_mm_unpacklo_epi64(here, next), &WHOLE_PAIRS);
        _mm_packus_epi16(sums, sums)
    }
}

/// The half samples below the fourth of eight lines.
#[inline]
#[target_feature(enable = "sse4.1")]
fn down<const W: usize>(taps: &[__m128i; 8], round: Round) -> __m128i {
    let [a, b, c, d, e, f, g, h] = *taps;
    let low = [
        _mm_unpacklo_epi8(a, b),
        _mm_unpacklo_epi8(c, d),
        _mm_unpacklo_epi8(e, f),
        _mm_unpacklo_epi8(g, h),
    ];
    let low = halves(low, round);
    if W == 16 {
        let high = [
            _mm_unpackhi_epi8(a, b),
            _mm_unpackhi_epi8(c, d),
            _mm_unpackhi_epi8(e, f),
            _mm_unpackhi_epi8(g, h),
        ];
        _mm_packus_epi16(low, halves(high, round))
    } else {
        _mm_packus_epi16(low, low)
    }
}

/// [`crate::quarter::predict`] for a block of 8 or 16 lines, or that itself where a line isn't in
/// its plane or there are more or fewer.
#[target_feature(enable = "sse4.1")]
pub(super) fn predict<const W: usize>(
    src: &View<'_>,
    (x, y): (usize, usize),
    by: Quarter,
    t: &mut Target<'_>,
) {
    let n = t.height;
    let first = src.start + y * src.stride + x;
    let count = n + usize::from(by.down != 0);
    let from = |first| Rows::<W>::over(src.data, first, src.stride, count);
    let reads = (from(first), from(first + usize::from(by.right != 0)));
    let out = Rows::<W, &mut [u8]>::new(t.data, t.offset, t.stride, n);
    let ((Some(near), Some(next)), Some(mut out), 8 | 16) = (reads, out, n) else {
        crate::quarter::predict::<W>(src, (x, y), by, t);
        return;
    };
    let round = Round {
        sum: _mm_set1_epi16(16 - i16::from(by.floor)),
        floor: _mm_set1_epi8(i8::from(by.floor)),
    };
    // The lines moved across, from the fourth place on, with those mirrored above and below.
    let mut lines = [_mm_setzero_si128(); 23];
    for (j, line) in lines.iter_mut().skip(3).take(count).enumerate() {
        let here = load(near.row(j));
        *line = if by.right == 0 {
            here
        } else {
            let next = load(next.row(j));
            let half = across::<W>(here, next, round);
            match by.right {
                1 => mean(half, here, round),
                2 => half,
                _ => mean(half, next, round),
            }
        };
    }
    let mut put = |j: usize, line: __m128i| {
        let line = if by.average {
            _mm_avg_epu8(load(out.row(j)), line)
        } else {
            line
        };
        out.put(j, low(line));
    };
    if by.down == 0 {
        for (j, &line) in lines.iter().skip(3).take(n).enumerate() {
            put(j, line);
        }
        return;
    }
    for (to, from) in mirrored(n) {
        let line = lines.get(from).copied();
        if let (Some(to), Some(line)) = (lines.get_mut(to), line) {
            *to = line;
        }
    }
    for (j, taps) in lines.array_windows::<8>().take(n).enumerate() {
        let half = down::<W>(taps, round);
        let [_, _, _, here, next, ..] = *taps;
        put(
            j,
            match by.down {
                1 => mean(half, here, round),
                2 => half,
                _ => mean(half, next, round),
            },
        );
    }
}
