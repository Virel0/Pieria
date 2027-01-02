//! x86-64: SSE4.1, checked for at run time.

use std::arch::x86_64::{
    __m128i, _mm_add_epi8, _mm_add_epi16, _mm_add_epi64, _mm_adds_epu8, _mm_and_si128,
    _mm_andnot_si128, _mm_avg_epu8, _mm_cmpeq_epi8, _mm_cvtsi128_si64, _mm_loadu_si128,
    _mm_maddubs_epi16, _mm_max_epu8, _mm_min_epu8, _mm_or_si128, _mm_packus_epi16, _mm_sad_epu8,
    _mm_set1_epi8, _mm_set1_epi16, _mm_setzero_si128, _mm_shuffle_epi8, _mm_srai_epi16,
    _mm_srli_epi16, _mm_srli_si128, _mm_storeu_si128, _mm_subs_epu8, _mm_testz_si128,
    _mm_unpackhi_epi8, _mm_unpacklo_epi8,
};

use super::{blocks, blocks_mut, spans};
use crate::plain::{self, BESIDE, NOISE, Near, STANDS, TILE, Tally};
use crate::weights::{CLASSES, Weights};

mod edge;

use edge::edge_blocks;

/// Calls a function compiled for SSE4.1.
macro_rules! checked {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of SSE4.1, which only
        // `super::level` and `super::sets` make, after `is_x86_feature_detected!("sse4.1")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

/// [`plain::differ`].
pub(super) fn differ(a: &[u8], b: &[u8], out: &mut [u8]) {
    checked!(differ_with(a, b, out));
}

/// [`plain::steps`] and [`plain::smooth`].
pub(super) fn moved(apart: [&[u8]; 5], step: usize, raw: &mut [u8], out: &mut [u8]) {
    checked!(moved_with(apart, step, raw, out));
}

/// [`plain::spread`].
pub(super) fn spread(line: &[u8], out: &mut [u8]) {
    checked!(spread_with(line, out));
}

/// [`plain::stand`].
pub(super) fn stand(apart: [&[u8]; 3], woven: [&[u8]; 2], around: [&[u8]; 2], counts: &mut [u8]) {
    checked!(stand_with(apart, woven, around, counts));
}

/// [`plain::hold`].
pub(super) fn hold(counts: [&[u8]; 3], woven: [&[u8]; 2], moved: &mut [u8], lines: [&mut [u8]; 2]) {
    checked!(hold_with(counts, woven, moved, lines));
}

/// [`plain::line`].
pub(super) fn line(
    near: &Near<'_, u8>,
    by: (&[u8], &Weights),
    step: usize,
    (room, out): (&mut [u8], &mut [u8]),
) {
    checked!(line_with(near, by, step, (room, out)));
}

/// [`plain::tally`].
pub(super) fn tally(own: [&[u8]; 3], others: [&[u8]; 2], tallies: &mut [Tally]) {
    checked!(tally_with(own, others, tallies));
}

/// Block `n` of `row`, zeros where it has no such.
#[inline]
#[target_feature(enable = "sse4.1")]
fn at(row: &[[u8; 16]], n: usize) -> __m128i {
    match row.get(n) {
        // SAFETY: the array holds the 16 bytes read.
        Some(s) => unsafe { _mm_loadu_si128(s.as_ptr().cast()) },
        None => _mm_setzero_si128(),
    }
}

/// The samples of a block.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load(samples: &[u8; 16]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { _mm_loadu_si128(samples.as_ptr().cast()) }
}

/// Puts `samples` in `out`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn put(samples: __m128i, out: &mut [u8; 16]) {
    // SAFETY: the array holds the 16 bytes written.
    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), samples) }
}

/// How far apart samples are.
#[inline]
#[target_feature(enable = "sse4.1")]
fn distance(a: __m128i, b: __m128i) -> __m128i {
    _mm_or_si128(_mm_subs_epu8(a, b), _mm_subs_epu8(b, a))
}

#[target_feature(enable = "sse4.1")]
fn differ_with(a: &[u8], b: &[u8], out: &mut [u8]) {
    let (a_blocks, b_blocks) = (a.as_chunks::<16>().0, b.as_chunks::<16>().0);
    for (n, out) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        put(distance(at(a_blocks, n), at(b_blocks, n)), out);
    }
    plain::differ(a.len() & !15, a, b, out);
}

#[target_feature(enable = "sse4.1")]
fn moved_with(apart: [&[u8]; 5], step: usize, raw: &mut [u8], out: &mut [u8]) {
    let wide = out.len();
    let rows = apart.map(|line| line.as_chunks::<16>().0);
    for (n, raw) in raw.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        let [a, b, c, d, e] = rows.map(|row| at(row, n));
        let around = _mm_avg_epu8(_mm_avg_epu8(b, d), _mm_avg_epu8(a, e));
        put(_mm_avg_epu8(c, around), raw);
    }
    plain::steps(raw.len() & !15, apart, raw);
    let inner = wide.saturating_sub(2 * step);
    for (from, count) in spans(inner) {
        let _ = smooth_blocks(raw, step, (from + step, count), out);
    }
    let ends = if inner < 16 {
        [0..wide, 0..0]
    } else {
        [0..step, wide - step..wide]
    };
    for end in ends {
        plain::smooth(end, raw, step, out);
    }
}

/// [`plain::smooth`] of `count` blocks from sample `from` on; none where a line is too short.
#[inline]
#[target_feature(enable = "sse4.1")]
fn smooth_blocks(
    raw: &[u8],
    step: usize,
    (from, count): (usize, usize),
    out: &mut [u8],
) -> Option<()> {
    let left = blocks(raw, from - step, count)?;
    let here = blocks(raw, from, count)?;
    let right = blocks(raw, from + step, count)?;
    for (n, out) in blocks_mut(out, from, count)?.iter_mut().enumerate() {
        let sides = _mm_avg_epu8(at(left, n), at(right, n));
        put(_mm_avg_epu8(sides, at(here, n)), out);
    }
    Some(())
}

#[target_feature(enable = "sse4.1")]
fn spread_with(line: &[u8], out: &mut [u8]) {
    let wide = out.len();
    let inner = wide.saturating_sub(2);
    for (from, count) in spans(inner) {
        let _ = spread_blocks(line, (from + 1, count), out);
    }
    let ends = if inner < 16 {
        [0..wide, 0..0]
    } else {
        [0..1, wide - 1..wide]
    };
    for end in ends {
        plain::spread(end, line, out);
    }
}

/// [`plain::spread`] of `count` blocks from sample `from` on; none where a line is too short.
#[inline]
#[target_feature(enable = "sse4.1")]
fn spread_blocks(line: &[u8], (from, count): (usize, usize), out: &mut [u8]) -> Option<()> {
    let left = blocks(line, from - 1, count)?;
    let here = blocks(line, from, count)?;
    let right = blocks(line, from + 1, count)?;
    for (n, out) in blocks_mut(out, from, count)?.iter_mut().enumerate() {
        let sides = _mm_max_epu8(at(left, n), at(right, n));
        put(_mm_max_epu8(sides, at(here, n)), out);
    }
    Some(())
}

#[target_feature(enable = "sse4.1")]
fn stand_with(apart: [&[u8]; 3], woven: [&[u8]; 2], around: [&[u8]; 2], counts: &mut [u8]) {
    let whole = counts.len() & !15;
    let apart_rows = apart.map(|line| line.as_chunks::<16>().0);
    let woven_rows = woven.map(|line| line.as_chunks::<16>().0);
    let around_rows = around.map(|line| line.as_chunks::<16>().0);
    for (n, counts) in counts.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        let [above, here, below] = apart_rows.map(|row| at(row, n));
        let most = _mm_max_epu8(_mm_max_epu8(above, below), here);
        let twice = _mm_adds_epu8(most, most);
        let twice_twice = _mm_adds_epu8(twice, twice);
        let [woven, around] =
            [woven_rows, around_rows].map(|[a, b]| _mm_avg_epu8(at(a, n), at(b, n)));
        let out = distance(woven, around);
        // What is left of one less the other is nothing where it isn't more.
        let zeros = _mm_setzero_si128();
        let under = |a, b| _mm_cmpeq_epi8(_mm_subs_epu8(a, b), zeros);
        let one = _mm_set1_epi8(1);
        let more = _mm_add_epi8(one, _mm_andnot_si128(under(out, twice_twice), one));
        put(
            _mm_andnot_si128(under(out, most), _mm_adds_epu8(load(counts), more)),
            counts,
        );
    }
    plain::stand(whole, apart, woven, around, counts);
}

#[target_feature(enable = "sse4.1")]
fn hold_with(
    counts: [&[u8]; 3],
    woven: [&[u8]; 2],
    moved: &mut [u8],
    [above, below]: [&mut [u8]; 2],
) {
    let wide = moved.len();
    // A second time, over samples done already, it changes nothing more.
    for span in spans(wide) {
        let _ = hold_blocks(counts, woven, span, moved, [&mut *above, &mut *below]);
    }
    if wide < 16 {
        plain::hold(0, counts, woven, moved, [above, below]);
    }
}

/// [`plain::hold`] of `count` blocks from sample `from` on; none where a line is too short.
#[inline]
#[target_feature(enable = "sse4.1")]
fn hold_blocks(
    [above_counts, counts, below_counts]: [&[u8]; 3],
    [before, after]: [&[u8]; 2],
    (from, count): (usize, usize),
    moved: &mut [u8],
    [above, below]: [&mut [u8]; 2],
) -> Option<()> {
    let row = |line| blocks(line, from, count);
    let counts = [row(above_counts)?, row(counts)?, row(below_counts)?];
    let (before, after) = (row(before)?, row(after)?);
    let above = blocks_mut(above, from, count)?.iter_mut();
    let lines = above.zip(blocks_mut(below, from, count)?);
    let moved = blocks_mut(moved, from, count)?;
    let (stands, beside) = (_mm_set1_epi8(STANDS as i8), _mm_set1_epi8(BESIDE as i8));
    for (n, ((above, below), moved)) in lines.zip(moved).enumerate() {
        let [still_above, still, still_below] =
            counts.map(|row| _mm_cmpeq_epi8(_mm_max_epu8(at(row, n), stands), at(row, n)));
        let any = _mm_or_si128(_mm_or_si128(still_above, still_below), still);
        if _mm_testz_si128(any, any) == 1 {
            continue;
        }
        put(_mm_andnot_si128(still, load(moved)), moved);
        let (up, down) = (load(above), load(below));
        let woven = _mm_avg_epu8(at(before, n), at(after, n));
        let (from_up, from_down) = (distance(woven, up), distance(woven, down));
        // Taken away from the one that should be further, as twice the other may run over.
        let clearly = |near, far| {
            let left = _mm_subs_epu8(_mm_subs_epu8(far, near), near);
            _mm_cmpeq_epi8(_mm_max_epu8(left, beside), left)
        };
        let as_below = _mm_and_si128(still_above, clearly(from_down, from_up));
        let as_above = _mm_and_si128(still_below, clearly(from_up, from_down));
        put(either(as_below, down, up), above);
        put(either(as_above, up, down), below);
    }
    Some(())
}

/// The sixteen numbers of a class each.
#[inline]
#[target_feature(enable = "sse4.1")]
fn table(numbers: &[i8; CLASSES]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { _mm_loadu_si128(numbers.as_ptr().cast()) }
}

/// `a` and `b` times `by` and `and`, added up, in 16 bits: the first eight samples', and the others'.
#[inline]
#[target_feature(enable = "sse4.1")]
fn times([a, b]: [__m128i; 2], [by, and]: [__m128i; 2]) -> [__m128i; 2] {
    [
        _mm_maddubs_epi16(_mm_unpacklo_epi8(a, b), _mm_unpacklo_epi8(by, and)),
        _mm_maddubs_epi16(_mm_unpackhi_epi8(a, b), _mm_unpackhi_epi8(by, and)),
    ]
}

/// Two such sums added up.
#[inline]
#[target_feature(enable = "sse4.1")]
fn plus([a, b]: [__m128i; 2], [c, d]: [__m128i; 2]) -> [__m128i; 2] {
    [_mm_add_epi16(a, c), _mm_add_epi16(b, d)]
}

/// `a` where `mask` is set and `b` elsewhere.
#[inline]
#[target_feature(enable = "sse4.1")]
fn either(mask: __m128i, a: __m128i, b: __m128i) -> __m128i {
    _mm_or_si128(_mm_and_si128(mask, a), _mm_andnot_si128(mask, b))
}

/// A plane's weights, each the sixteen numbers of its classes.
struct Tables {
    /// The movement from which on nothing limits what is made.
    free: __m128i,
    kept: __m128i,
    woven: __m128i,
    edge: __m128i,
    median: __m128i,
    far: __m128i,
    /// Below zero, as they are taken away.
    around: __m128i,
}

#[target_feature(enable = "sse4.1")]
fn line_with(
    near: &Near<'_, u8>,
    (moved, weights): (&[u8], &Weights),
    step: usize,
    (edges, out): (&mut [u8], &mut [u8]),
) {
    let tables = Tables {
        free: _mm_set1_epi8(weights.free as i8),
        kept: table(&weights.kept),
        woven: table(&weights.woven),
        edge: table(&weights.edge),
        median: table(&weights.median),
        far: table(&weights.far),
        around: table(&weights.around.map(|w| -w)),
    };
    let wide = out.len();
    if wide < 16 {
        plain::line(near, (moved, weights), step, out);
        return;
    }
    let lines = [near.own[1], near.own[2]];
    let inner = wide.saturating_sub(4 * step);
    for (from, count) in spans(inner) {
        let _ = edge_blocks(lines, moved, step, (from + 2 * step, count), edges);
    }
    let ends = if inner < 16 {
        [0..wide, 0..0]
    } else {
        [0..2 * step, wide - 2 * step..wide]
    };
    for end in ends {
        plain::edges(end, lines, step, edges);
    }
    for span in spans(wide) {
        let _ = line_blocks(near, (moved, edges, &tables), span, out);
    }
}

/// [`plain::line`] of `count` blocks from sample `from` on; none where a line is too short.
#[inline]
#[target_feature(enable = "sse4.1")]
fn line_blocks(
    near: &Near<'_, u8>,
    (moved, edges, tables): (&[u8], &[u8], &Tables),
    (from, count): (usize, usize),
    out: &mut [u8],
) -> Option<()> {
    let row = |line, from| blocks(line, from, count);
    let [far_up, up, down, far_down] = near.own;
    let (far_up, far_down) = (row(far_up, from)?, row(far_down, from)?);
    let (up, down, edges) = (row(up, from)?, row(down, from)?, row(edges, from)?);
    let [before_up, before, before_down] = near.before;
    let (before_up, before) = (row(before_up, from)?, row(before, from)?);
    let [after_up, after, after_down] = near.after;
    let (after_up, after) = (row(after_up, from)?, row(after, from)?);
    let (before_down, after_down) = (row(before_down, from)?, row(after_down, from)?);
    let moved = row(moved, from)?;
    let (eight, half) = (_mm_set1_epi8(8), _mm_set1_epi16(32));
    for (n, out) in blocks_mut(out, from, count)?.iter_mut().enumerate() {
        let moved = at(moved, n);
        let (before, after) = (at(before, n), at(after, n));
        let between = _mm_avg_epu8(before, after);
        // What stands still is woven, and there is much of it.
        if _mm_testz_si128(moved, moved) == 1 {
            put(between, out);
            continue;
        }
        let more = _mm_srli_epi16::<2>(_mm_subs_epu8(moved, eight));
        let more = _mm_min_epu8(_mm_and_si128(more, _mm_set1_epi8(63)), _mm_set1_epi8(7));
        let class = _mm_adds_epu8(_mm_min_epu8(moved, eight), more);
        let by = |table| _mm_shuffle_epi8(table, class);
        let (above, below) = (at(up, n), at(down, n));
        let least = _mm_min_epu8(above, below);
        let most = _mm_max_epu8(above, below);
        let median = _mm_min_epu8(_mm_max_epu8(between, least), most);
        let outer = [
            _mm_avg_epu8(at(far_up, n), at(far_down, n)),
            _mm_avg_epu8(
                _mm_avg_epu8(at(before_up, n), at(before_down, n)),
                _mm_avg_epu8(at(after_up, n), at(after_down, n)),
            ),
        ];
        let (kept, woven) = (by(tables.kept), by(tables.woven));
        let sums = times([above, below], [kept, kept]);
        let sums = plus(sums, times([before, after], [woven, woven]));
        let by_both = [by(tables.edge), by(tables.median)];
        let sums = plus(sums, times([at(edges, n), median], by_both));
        let by_both = [by(tables.far), by(tables.around)];
        let [low, high] = plus(plus(sums, times(outer, by_both)), [half; 2]);
        let made = _mm_packus_epi16(_mm_srai_epi16::<6>(low), _mm_srai_epi16::<6>(high));
        let (least, most) = (_mm_min_epu8(least, between), _mm_max_epu8(most, between));
        let limited = _mm_min_epu8(_mm_max_epu8(made, least), most);
        let free = _mm_cmpeq_epi8(_mm_max_epu8(moved, tables.free), moved);
        put(either(free, made, limited), out);
    }
    Some(())
}

/// The sum of the bytes of two blocks.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sum([a, b]: [__m128i; 2]) -> u32 {
    let zeros = _mm_setzero_si128();
    let sums = _mm_add_epi64(_mm_sad_epu8(a, zeros), _mm_sad_epu8(b, zeros));
    let all = _mm_add_epi64(sums, _mm_srli_si128::<8>(sums));
    _mm_cvtsi128_si64(all) as u32
}

#[target_feature(enable = "sse4.1")]
fn tally_with(own: [&[u8]; 3], others: [&[u8]; 2], tallies: &mut [Tally]) {
    let noise = _mm_set1_epi8(NOISE as i8);
    let out = |v, a, b| {
        let below = _mm_subs_epu8(_mm_min_epu8(a, b), v);
        let above = _mm_subs_epu8(v, _mm_max_epu8(a, b));
        _mm_subs_epu8(_mm_or_si128(below, above), noise)
    };
    let whole = own[1].len() / TILE;
    let rows = own.map(|line| line.as_chunks::<16>().0);
    let other_rows = others.map(|line| line.as_chunks::<16>().0);
    for (n, tally) in tallies.iter_mut().enumerate().take(whole) {
        let blocks = [2 * n, 2 * n + 1].map(|n| {
            let [far, up, down] = rows.map(|row| at(row, n));
            let [before, after] = other_rows.map(|row| at(row, n));
            [
                out(after, up, down),
                out(before, up, down),
                out(up, far, down),
                distance(before, after),
            ]
        });
        let [a, b] = blocks;
        tally.after += sum([a[0], b[0]]);
        tally.before += sum([a[1], b[1]]);
        tally.own += sum([a[2], b[2]]);
        tally.moved += sum([a[3], b[3]]);
    }
    plain::tally(whole * TILE, own, others, tallies);
}
