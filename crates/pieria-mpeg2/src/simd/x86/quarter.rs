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
use crate::simd::taps::{END, START, WHOLE};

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

/// The first `count` of a block's lines, and zeros, moved `RIGHT` quarters of a sample: `next`'s are
/// `near`'s one sample further on.
#[target_feature(enable = "sse4.1")]
fn moved_across<const W: usize, const LINES: usize, const RIGHT: u8>(
    [near, next]: [&Rows<'_, W>; 2],
    count: usize,
    round: Round,
) -> [__m128i; LINES] {
    std::array::from_fn(|j| {
        if j >= count {
            return _mm_setzero_si128();
        }
        let here = load(near.row(j));
        if RIGHT == 0 {
            return here;
        }
        let next = load(next.row(j));
        let half = across::<W>(here, next, round);
        match RIGHT {
            1 => mean(half, here, round),
            2 => half,
            _ => mean(half, next, round),
        }
    })
}

/// Writes the `W` lines of a block, the `LINES` of `lines` but the last moved `DOWN` quarters of a
/// line, to `out`, or its means with what `out` holds. `BESIDE` is `W` and 6.
#[target_feature(enable = "sse4.1")]
fn moved_down<'a, const W: usize, const LINES: usize, const BESIDE: usize, const DOWN: u8>(
    lines: &[__m128i; LINES],
    round: Round,
    average: bool,
    out: &mut Rows<'a, W, &'a mut [u8]>,
) {
    let line = |j: usize| lines.get(j).copied().unwrap_or(_mm_setzero_si128());
    // The lines from three above the block to three below it, mirrored at its ends, each one's
    // samples beside those of the next: a filter's taps are four of these.
    let mirrored = |j: usize| match j {
        0..3 => line(2 - j),
        _ if j < W + 4 => line(j - 3),
        _ => line(2 * W + 4 - j),
    };
    let low: [__m128i; BESIDE] =
        std::array::from_fn(|j| _mm_unpacklo_epi8(mirrored(j), mirrored(j + 1)));
    let high: [__m128i; BESIDE] = std::array::from_fn(|j| {
        if W == 16 {
            _mm_unpackhi_epi8(mirrored(j), mirrored(j + 1))
        } else {
            _mm_setzero_si128()
        }
    });
    let windows = low.array_windows::<7>().zip(high.array_windows::<7>());
    for (j, ([a, _, b, _, c, _, d], [e, _, f, _, g, _, h])) in windows.enumerate() {
        let sums = halves([*a, *b, *c, *d], round);
        let half = if W == 16 {
            _mm_packus_epi16(sums, halves([*e, *f, *g, *h], round))
        } else {
            _mm_packus_epi16(sums, sums)
        };
        let moved = match DOWN {
            1 => mean(half, line(j), round),
            2 => half,
            _ => mean(half, line(j + 1), round),
        };
        put(out, j, moved, average);
    }
}

/// Puts `line` in row `j` of `out`, or its mean with what that holds.
#[inline]
#[target_feature(enable = "sse4.1")]
fn put<'a, const W: usize>(
    out: &mut Rows<'a, W, &'a mut [u8]>,
    j: usize,
    line: __m128i,
    average: bool,
) {
    let line = if average {
        _mm_avg_epu8(load(out.row(j)), line)
    } else {
        line
    };
    out.put(j, low(line));
}

/// [`crate::quarter::predict`] for a block as high as it is wide, or that itself for another or where
/// a line isn't in its plane.
#[target_feature(enable = "sse4.1")]
pub(super) fn predict<const W: usize>(
    src: &View<'_>,
    at: (usize, usize),
    by: Quarter,
    t: &mut Target<'_>,
) {
    let formed = match W {
        16 => square::<W, 17, 22>(src, at, by, t),
        8 => square::<W, 9, 14>(src, at, by, t),
        _ => false,
    };
    if !formed {
        crate::quarter::predict::<W>(src, at, by, t);
    }
}

/// [`predict`] for a block of `W` lines, `LINES` being one more and `BESIDE` six more, and whether it
/// was one and its samples are in the plane; nothing is written otherwise.
#[inline]
#[target_feature(enable = "sse4.1")]
fn square<const W: usize, const LINES: usize, const BESIDE: usize>(
    src: &View<'_>,
    (x, y): (usize, usize),
    by: Quarter,
    t: &mut Target<'_>,
) -> bool {
    let first = src.start + y * src.stride + x;
    let count = W + usize::from(by.down != 0);
    let from = |first| Rows::<W>::over(src.data, first, src.stride, count);
    let reads = (from(first), from(first + usize::from(by.right != 0)));
    let out = Rows::<W, &mut [u8]>::new(t.data, t.offset, t.stride, W);
    let ((Some(near), Some(next)), Some(mut out), true) = (reads, out, t.height == W) else {
        return false;
    };
    let round = Round {
        sum: _mm_set1_epi16(16 - i16::from(by.floor)),
        floor: _mm_set1_epi8(i8::from(by.floor)),
    };
    let reads = [&near, &next];
    let lines: [__m128i; LINES] = match by.right {
        0 => moved_across::<W, LINES, 0>(reads, count, round),
        1 => moved_across::<W, LINES, 1>(reads, count, round),
        2 => moved_across::<W, LINES, 2>(reads, count, round),
        _ => moved_across::<W, LINES, 3>(reads, count, round),
    };
    match by.down {
        0 => (lines.iter().take(W).enumerate())
            .for_each(|(j, &line)| put(&mut out, j, line, by.average)),
        1 => moved_down::<W, LINES, BESIDE, 1>(&lines, round, by.average, &mut out),
        2 => moved_down::<W, LINES, BESIDE, 2>(&lines, round, by.average, &mut out),
        _ => moved_down::<W, LINES, BESIDE, 3>(&lines, round, by.average, &mut out),
    }
    true
}
