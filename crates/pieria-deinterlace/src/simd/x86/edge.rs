//! The mean of the lines around a missing one along the edge at each sample.

use std::arch::x86_64::{
    __m128i, _mm_adds_epu8, _mm_alignr_epi8, _mm_avg_epu8, _mm_cmpeq_epi8, _mm_min_epu8,
    _mm_set1_epi8, _mm_subs_epu8, _mm_testz_si128,
};

use super::{at, distance, either, load, put};
use crate::plain::SLANTED;
use crate::simd::{blocks, blocks_mut};

/// The mean of the lines above and below along the edge, given with their neighbours on both sides, and how
/// far apart they are straight down, as it costs.
#[inline]
#[target_feature(enable = "sse4.1")]
fn edge(
    straight: __m128i,
    [a0, a1, a2, a3, a4]: [__m128i; 5],
    [b0, b1, b2, b3, b4]: [__m128i; 5],
) -> __m128i {
    let cost = |a: [__m128i; 3], b: [__m128i; 3]| {
        let sides = _mm_avg_epu8(distance(a[0], b[0]), distance(a[2], b[2]));
        _mm_avg_epu8(sides, distance(a[1], b[1]))
    };
    let slanted = _mm_set1_epi8(SLANTED as i8);
    let down = _mm_avg_epu8(a2, b2);
    // No other costs less than this already: so it is wherever little happens.
    if _mm_testz_si128(_mm_subs_epu8(straight, slanted), _mm_set1_epi8(-1)) == 1 {
        return down;
    }
    let right = _mm_adds_epu8(cost([a2, a3, a4], [b0, b1, b2]), slanted);
    let left = _mm_adds_epu8(cost([a0, a1, a2], [b2, b3, b4]), slanted);
    let least = _mm_min_epu8(straight, right);
    let kept = _mm_cmpeq_epi8(least, straight);
    let mean = either(kept, down, _mm_avg_epu8(a3, b1));
    let kept = _mm_cmpeq_epi8(_mm_min_epu8(least, left), least);
    either(kept, mean, _mm_avg_epu8(a1, b3))
}

/// [`edge`] in `count` blocks from sample `from` on, but where nothing moves; none where a line is too
/// short. By itself, as what the samples are made of besides fills the registers. `STEP` is how far on the
/// sample beside one is, and `TWICE` two of them.
#[inline(never)]
#[target_feature(enable = "sse4.1")]
pub(super) fn edge_blocks<const STEP: i32, const TWICE: i32>(
    [above, below]: [&[u8]; 2],
    moved: &[u8],
    (from, count): (usize, usize),
    out: &mut [u8],
) -> Option<()> {
    let around = |line, from, count| {
        let row = |from| blocks(line, from, count);
        let step = STEP as usize;
        Some([
            row(from - 2 * step)?,
            row(from - step)?,
            row(from)?,
            row(from + step)?,
            row(from + 2 * step)?,
        ])
    };
    let Some(inner) = count.checked_sub(1) else {
        return Some(());
    };
    let (rows_above, rows_below) = (around(above, from, inner)?, around(below, from, inner)?);
    let ahead = |line| blocks(line, from - STEP as usize + 16, inner);
    let (ahead_above, ahead_below) = (ahead(above)?, ahead(below)?);
    let rows_moved = blocks(moved, from, inner)?;
    let first = |line| Some(load(blocks(line, from - STEP as usize, 1)?.first()?));
    let mut left = distance(first(above)?, first(below)?);
    for (n, out) in (0..inner).zip(blocks_mut(out, from, inner)?) {
        // How far apart they are beside the samples is the same a step on, in the next block too.
        let next = distance(at(ahead_above, n), at(ahead_below, n));
        let (here, right) = (
            _mm_alignr_epi8::<STEP>(next, left),
            _mm_alignr_epi8::<TWICE>(next, left),
        );
        let straight = _mm_avg_epu8(_mm_avg_epu8(left, right), here);
        left = next;
        let moved = at(rows_moved, n);
        if _mm_testz_si128(moved, moved) == 1 {
            continue;
        }
        let [above, below] = [rows_above, rows_below].map(|rows| rows.map(|row| at(row, n)));
        put(edge(straight, above, below), out);
    }
    // The last block has none after it.
    let last = from + 16 * inner;
    let above = around(above, last, 1)?.map(|row| at(row, 0));
    let below = around(below, last, 1)?.map(|row| at(row, 0));
    let apart = |[_, a, b, c, _]: [__m128i; 5], [_, d, e, f, _]: [__m128i; 5]| {
        _mm_avg_epu8(_mm_avg_epu8(distance(a, d), distance(c, f)), distance(b, e))
    };
    for out in blocks_mut(out, last, 1)? {
        put(edge(apart(above, below), above, below), out);
    }
    Some(())
}
