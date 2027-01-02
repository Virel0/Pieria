//! The mean of the lines around a missing one along the edge at each sample.

use std::arch::x86_64::{
    __m128i, _mm_adds_epu8, _mm_avg_epu8, _mm_cmpeq_epi8, _mm_min_epu8, _mm_set1_epi8,
    _mm_subs_epu8, _mm_testz_si128,
};

use super::{at, distance, either, put};
use crate::plain::SLANTED;
use crate::simd::{blocks, blocks_mut};

/// The mean of the lines above and below along the edge, given with their neighbours on both sides.
#[inline]
#[target_feature(enable = "sse4.1")]
fn edge([a0, a1, a2, a3, a4]: [__m128i; 5], [b0, b1, b2, b3, b4]: [__m128i; 5]) -> __m128i {
    let cost = |a: [__m128i; 3], b: [__m128i; 3]| {
        let sides = _mm_avg_epu8(distance(a[0], b[0]), distance(a[2], b[2]));
        _mm_avg_epu8(sides, distance(a[1], b[1]))
    };
    let slanted = _mm_set1_epi8(SLANTED as i8);
    let straight = cost([a1, a2, a3], [b1, b2, b3]);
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
/// short. By itself, as what the samples are made of besides fills the registers.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn edge_blocks(
    [above, below]: [&[u8]; 2],
    moved: &[u8],
    step: usize,
    (from, count): (usize, usize),
    out: &mut [u8],
) -> Option<()> {
    let row = |line, from| blocks(line, from, count);
    let around = |line| {
        Some([
            row(line, from - 2 * step)?,
            row(line, from - step)?,
            row(line, from)?,
            row(line, from + step)?,
            row(line, from + 2 * step)?,
        ])
    };
    let (above, below) = (around(above)?, around(below)?);
    let moved = row(moved, from)?;
    for (n, out) in blocks_mut(out, from, count)?.iter_mut().enumerate() {
        if _mm_testz_si128(at(moved, n), at(moved, n)) == 1 {
            continue;
        }
        put(
            edge(above.map(|row| at(row, n)), below.map(|row| at(row, n))),
            out,
        );
    }
    Some(())
}
