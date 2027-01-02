//! aarch64: NEON, checked for at run time.

use std::arch::aarch64::{
    int8x16_t, uint8x16_t, uint16x8_t, vabdq_u8, vaddlvq_u8, vaddq_u8, vandq_u8, vbicq_u8,
    vbslq_u8, vcgeq_u8, vcgtq_u8, vcltq_u8, vdupq_n_u8, vextq_u8, vget_low_u8, vld1q_s8, vld1q_u8,
    vmaxq_u8, vmaxvq_u8, vminq_u8, vmlal_high_u8, vmlal_u8, vmlsl_high_u8, vmlsl_u8, vmull_high_u8,
    vmull_u8, vorrq_u8, vqaddq_u8, vqrshrun_high_n_s16, vqrshrun_n_s16, vqsubq_u8, vqtbl1q_u8,
    vreinterpretq_s16_u16, vreinterpretq_u8_s8, vrhaddq_u8, vshrq_n_u8, vst1q_u8, vsubq_u8,
};

use super::{blocks, blocks_mut, spans};
use crate::plain::{self, BESIDE, Counts, NOISE, Near, SLANTED, STANDS, TILE, Tally};
use crate::weights::{CLASSES, Weights};

/// Calls a function compiled for NEON.
macro_rules! checked {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of NEON, which only
        // `super::level` and `super::sets` make, after `is_aarch64_feature_detected!("neon")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

/// [`plain::differ`].
pub(super) fn differ(a: &[u8], b: &[u8], out: &mut [u8]) {
    checked!(differ_with(a, b, out));
}

/// [`plain::steps`] and [`plain::smooth`] of padded rows.
pub(super) fn moved(apart: [&[u8]; 5], step: usize, out: &mut [u8]) {
    // Where a row is short of its blocks nothing is made, which no caller has.
    let _ = match step {
        1 => checked!(moved_with::<15, 1>(apart, out)),
        _ => checked!(moved_with::<14, 2>(apart, out)),
    };
}

/// [`plain::stand`].
pub(super) fn stand(apart: [&[u8]; 3], woven: [&[u8]; 2], around: [&[u8]; 2], counts: Counts<'_>) {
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
#[target_feature(enable = "neon")]
fn at(row: &[[u8; 16]], n: usize) -> uint8x16_t {
    match row.get(n) {
        // SAFETY: the array holds the 16 bytes read.
        Some(s) => unsafe { vld1q_u8(s.as_ptr()) },
        None => vdupq_n_u8(0),
    }
}

/// The samples of a block.
#[inline]
#[target_feature(enable = "neon")]
fn load(samples: &[u8; 16]) -> uint8x16_t {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_u8(samples.as_ptr()) }
}

/// Puts `samples` in `out`.
#[inline]
#[target_feature(enable = "neon")]
fn put(samples: uint8x16_t, out: &mut [u8; 16]) {
    // SAFETY: the array holds the 16 bytes written.
    unsafe { vst1q_u8(out.as_mut_ptr(), samples) }
}

#[target_feature(enable = "neon")]
fn differ_with(a: &[u8], b: &[u8], out: &mut [u8]) {
    let whole = a.len() & !15;
    let pairs = a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0);
    for ((a, b), out) in pairs.zip(out.as_chunks_mut::<16>().0) {
        put(vabdq_u8(load(a), load(b)), out);
    }
    plain::differ(whole, a, b, out);
}

/// The samples a step before and after each are those of the block before it from `BEFORE` on, and of this one
/// from `AFTER` on. None where a row is too short.
#[target_feature(enable = "neon")]
fn moved_with<const BEFORE: i32, const AFTER: i32>(
    apart: [&[u8]; 5],
    out: &mut [u8],
) -> Option<()> {
    let out = out.as_chunks_mut::<16>().0;
    let count = out.len();
    let raw = |[a, b, c, d, e]: [uint8x16_t; 5]| {
        vrhaddq_u8(c, vrhaddq_u8(vrhaddq_u8(b, d), vrhaddq_u8(a, e)))
    };
    let (mut before, mut here) = (raw(ahead(apart, 0)?), raw(ahead(apart, 1)?));
    let [a, b, c, d, e] = apart.map(|row| blocks(row, 2 * 16, count));
    let rows = [a?, b?, c?, d?, e?];
    for (n, out) in (0..count).zip(out) {
        let after = raw(rows.map(|row| at(row, n)));
        let sides = vrhaddq_u8(
            vextq_u8::<BEFORE>(before, here),
            vextq_u8::<AFTER>(here, after),
        );
        put(vrhaddq_u8(sides, here), out);
        (before, here) = (here, after);
    }
    Some(())
}

/// Block `n` of each of `rows`; none where one is too short.
#[inline]
#[target_feature(enable = "neon")]
fn ahead<const N: usize>(rows: [&[u8]; N], n: usize) -> Option<[uint8x16_t; N]> {
    let enough = rows.iter().all(|row| row.len() >= 16 * (n + 1));
    enough.then(|| rows.map(|row| at(row.as_chunks().0, n)))
}

#[target_feature(enable = "neon")]
fn stand_with(
    apart: [&[u8]; 3],
    woven: [&[u8]; 2],
    around: [&[u8]; 2],
    Counts { each, flags }: Counts<'_>,
) {
    let whole = each.len() / 16;
    let _ = stand_blocks(
        apart,
        [woven, around],
        (each.as_chunks_mut().0, &mut *flags),
    );
    plain::stand(16 * whole, apart, woven, around, Counts { each, flags });
}

/// [`plain::stand`] of whole blocks; none where a line is too short.
#[inline]
#[target_feature(enable = "neon")]
fn stand_blocks(
    apart: [&[u8]; 3],
    [[before, after], [above, below]]: [[&[u8]; 2]; 2],
    (each, flags): (&mut [[u8; 16]], &mut [bool]),
) -> Option<()> {
    let count = each.len();
    let most = |[above, here, below]: [uint8x16_t; 3]| vmaxq_u8(vmaxq_u8(above, below), here);
    let row = |line| blocks(line, 0, count);
    let woven_rows = [row(before)?, row(after)?];
    let around_rows = [row(above)?, row(below)?];
    let (mut before, mut here) = (most(ahead(apart, 0)?), most(ahead(apart, 1)?));
    let [above, there, below] = apart.map(|row| blocks(row, 2 * 16, count));
    let apart_rows = [above?, there?, below?];
    for (n, (counts, flag)) in (0..count).zip(each.iter_mut().zip(flags)) {
        let [woven, around] =
            [woven_rows, around_rows].map(|[a, b]| vrhaddq_u8(at(a, n), at(b, n)));
        let out = vabdq_u8(woven, around);
        let after = most(apart_rows.map(|row| at(row, n)));
        let sides = vmaxq_u8(vextq_u8::<15>(before, here), vextq_u8::<1>(here, after));
        let over = vmaxq_u8(sides, here);
        (before, here) = (here, after);
        let twice = vqaddq_u8(over, over);
        let (stands, plainly) = (vcgtq_u8(out, over), vcgtq_u8(out, vqaddq_u8(twice, twice)));
        // All bits set are one less than none.
        let more = vsubq_u8(vdupq_n_u8(1), plainly);
        let counted = vandq_u8(vqaddq_u8(load(counts), more), stands);
        put(counted, counts);
        *flag = vmaxvq_u8(counted) >= STANDS;
    }
    Some(())
}

#[target_feature(enable = "neon")]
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
#[target_feature(enable = "neon")]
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
    let (stands, beside) = (vdupq_n_u8(STANDS), vdupq_n_u8(BESIDE as u8));
    for (n, ((above, below), moved)) in (0..count).zip(lines.zip(moved)) {
        let [still_above, still, still_below] = counts.map(|row| vcgeq_u8(at(row, n), stands));
        let any = vorrq_u8(vorrq_u8(still_above, still_below), still);
        if vmaxvq_u8(any) == 0 {
            continue;
        }
        put(vbicq_u8(load(moved), still), moved);
        let (up, down) = (load(above), load(below));
        let woven = vrhaddq_u8(at(before, n), at(after, n));
        let (from_up, from_down) = (vabdq_u8(woven, up), vabdq_u8(woven, down));
        // Taken away from the one that should be further, as twice the other may run over.
        let clearly = |near, far| {
            let left = vqsubq_u8(vqsubq_u8(far, near), near);
            vcgeq_u8(left, beside)
        };
        let as_below = vandq_u8(still_above, clearly(from_down, from_up));
        let as_above = vandq_u8(still_below, clearly(from_up, from_down));
        put(vbslq_u8(as_below, down, up), above);
        put(vbslq_u8(as_above, up, down), below);
    }
    Some(())
}

/// The sixteen numbers of a class each.
#[inline]
#[target_feature(enable = "neon")]
fn table(numbers: &[i8; CLASSES]) -> uint8x16_t {
    // SAFETY: the array holds the 16 bytes read.
    let numbers: int8x16_t = unsafe { vld1q_s8(numbers.as_ptr()) };
    vreinterpretq_u8_s8(numbers)
}

/// `sums` and `samples` times `by`: the first eight samples', and the others'.
#[inline]
#[target_feature(enable = "neon")]
fn plus([low, high]: [uint16x8_t; 2], samples: uint8x16_t, by: uint8x16_t) -> [uint16x8_t; 2] {
    [
        vmlal_u8(low, vget_low_u8(samples), vget_low_u8(by)),
        vmlal_high_u8(high, samples, by),
    ]
}

/// The same taken away.
#[inline]
#[target_feature(enable = "neon")]
fn less([low, high]: [uint16x8_t; 2], samples: uint8x16_t, by: uint8x16_t) -> [uint16x8_t; 2] {
    [
        vmlsl_u8(low, vget_low_u8(samples), vget_low_u8(by)),
        vmlsl_high_u8(high, samples, by),
    ]
}

/// The mean of the lines above and below along the edge, given with their neighbours on both sides, and how
/// far apart they are straight down, as it costs.
#[inline]
#[target_feature(enable = "neon")]
fn edge(
    straight: uint8x16_t,
    [a0, a1, a2, a3, a4]: [uint8x16_t; 5],
    [b0, b1, b2, b3, b4]: [uint8x16_t; 5],
) -> uint8x16_t {
    let cost = |a: [uint8x16_t; 3], b: [uint8x16_t; 3]| {
        let sides = vrhaddq_u8(vabdq_u8(a[0], b[0]), vabdq_u8(a[2], b[2]));
        vrhaddq_u8(sides, vabdq_u8(a[1], b[1]))
    };
    let slanted = vdupq_n_u8(SLANTED as u8);
    let down = vrhaddq_u8(a2, b2);
    // No other costs less than this already: so it is wherever little happens.
    if vmaxvq_u8(straight) <= SLANTED as u8 {
        return down;
    }
    let right = vqaddq_u8(cost([a2, a3, a4], [b0, b1, b2]), slanted);
    let left = vqaddq_u8(cost([a0, a1, a2], [b2, b3, b4]), slanted);
    let taken = vcltq_u8(right, straight);
    let mean = vbslq_u8(taken, vrhaddq_u8(a3, b1), down);
    let taken = vcltq_u8(left, vminq_u8(straight, right));
    vbslq_u8(taken, vrhaddq_u8(a1, b3), mean)
}

/// What the far lines' weights are moved up by, so that none is below zero.
const UP: i8 = 32;

/// [`edge`] in `count` blocks from sample `from` on, but where nothing moves; none where a line is too
/// short. By itself, as what the samples are made of besides fills the registers. `STEP` is how far on the
/// sample beside one is, and `TWICE` two of them.
#[inline(never)]
#[target_feature(enable = "neon")]
fn edge_blocks<const STEP: i32, const TWICE: i32>(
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
    let mut left = vabdq_u8(first(above)?, first(below)?);
    for (n, out) in (0..inner).zip(blocks_mut(out, from, inner)?) {
        // How far apart they are beside the samples is the same a step on, in the next block too.
        let next = vabdq_u8(at(ahead_above, n), at(ahead_below, n));
        let (here, right) = (vextq_u8::<STEP>(left, next), vextq_u8::<TWICE>(left, next));
        let straight = vrhaddq_u8(vrhaddq_u8(left, right), here);
        left = next;
        let moved = at(rows_moved, n);
        if vmaxvq_u8(moved) == 0 {
            continue;
        }
        let [above, below] = [rows_above, rows_below].map(|rows| rows.map(|row| at(row, n)));
        put(edge(straight, above, below), out);
    }
    // The last block has none after it.
    let last = from + 16 * inner;
    let above = around(above, last, 1)?.map(|row| at(row, 0));
    let below = around(below, last, 1)?.map(|row| at(row, 0));
    let apart = |[_, a, b, c, _]: [uint8x16_t; 5], [_, d, e, f, _]: [uint8x16_t; 5]| {
        vrhaddq_u8(vrhaddq_u8(vabdq_u8(a, d), vabdq_u8(c, f)), vabdq_u8(b, e))
    };
    for out in blocks_mut(out, last, 1)? {
        put(edge(apart(above, below), above, below), out);
    }
    Some(())
}

/// A plane's weights, each the sixteen numbers of its classes.
struct Tables {
    /// The movement from which on nothing limits what is made.
    free: uint8x16_t,
    kept: uint8x16_t,
    woven: uint8x16_t,
    edge: uint8x16_t,
    median: uint8x16_t,
    /// Moved up by [`UP`].
    far: uint8x16_t,
    around: uint8x16_t,
}

#[target_feature(enable = "neon")]
fn line_with(
    near: &Near<'_, u8>,
    (moved, weights): (&[u8], &Weights),
    step: usize,
    (edges, out): (&mut [u8], &mut [u8]),
) {
    let tables = Tables {
        free: vdupq_n_u8(weights.free),
        kept: table(&weights.kept),
        woven: table(&weights.woven),
        edge: table(&weights.edge),
        median: table(&weights.median),
        far: table(&weights.far.map(|w| w + UP)),
        around: table(&weights.around),
    };
    let wide = out.len();
    if wide < 16 {
        plain::line(near, (moved, weights), step, out);
        return;
    }
    let Some(edges) = edges.get_mut(..wide) else {
        return;
    };
    let lines = [near.own[1], near.own[2]];
    let inner = wide.saturating_sub(4 * step);
    for (from, count) in spans(inner) {
        let span = (from + 2 * step, count);
        let _ = match step {
            1 => edge_blocks::<1, 2>(lines, moved, span, edges),
            _ => edge_blocks::<2, 4>(lines, moved, span, edges),
        };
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
#[inline(never)]
#[target_feature(enable = "neon")]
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
    let eight = vdupq_n_u8(8);
    for (n, out) in (0..count).zip(blocks_mut(out, from, count)?) {
        let moved = at(moved, n);
        let (before, after) = (at(before, n), at(after, n));
        let between = vrhaddq_u8(before, after);
        // What stands still is woven, and there is much of it.
        if vmaxvq_u8(moved) == 0 {
            put(between, out);
            continue;
        }
        let more = vshrq_n_u8::<2>(vqsubq_u8(moved, eight));
        let class = vaddq_u8(vminq_u8(moved, eight), vminq_u8(more, vdupq_n_u8(7)));
        let by = |table| vqtbl1q_u8(table, class);
        let (above, below) = (at(up, n), at(down, n));
        let least = vminq_u8(above, below);
        let most = vmaxq_u8(above, below);
        let median = vminq_u8(vmaxq_u8(between, least), most);
        let outer = vrhaddq_u8(at(far_up, n), at(far_down, n));
        let others = vrhaddq_u8(
            vrhaddq_u8(at(before_up, n), at(before_down, n)),
            vrhaddq_u8(at(after_up, n), at(after_down, n)),
        );
        let (kept, woven) = (by(tables.kept), by(tables.woven));
        // In 16 bits that may run over on the way, but not at the end.
        let sums = [
            vmull_u8(vget_low_u8(above), vget_low_u8(kept)),
            vmull_high_u8(above, kept),
        ];
        let sums = plus(sums, below, kept);
        let sums = plus(plus(sums, before, woven), after, woven);
        let sums = plus(sums, at(edges, n), by(tables.edge));
        let sums = plus(plus(sums, median, by(tables.median)), outer, by(tables.far));
        let sums = less(sums, outer, vdupq_n_u8(UP as u8));
        let [low, high] = less(sums, others, by(tables.around)).map(|s| vreinterpretq_s16_u16(s));
        let made = vqrshrun_high_n_s16::<6>(vqrshrun_n_s16::<6>(low), high);
        let limited = vminq_u8(
            vmaxq_u8(made, vminq_u8(least, between)),
            vmaxq_u8(most, between),
        );
        put(vbslq_u8(vcltq_u8(moved, tables.free), limited, made), out);
    }
    Some(())
}

#[target_feature(enable = "neon")]
fn tally_with(own: [&[u8]; 3], others: [&[u8]; 2], tallies: &mut [Tally]) {
    let noise = vdupq_n_u8(NOISE as u8);
    let out = |v, a, b| {
        let below = vqsubq_u8(vminq_u8(a, b), v);
        let above = vqsubq_u8(v, vmaxq_u8(a, b));
        vqsubq_u8(vorrq_u8(below, above), noise)
    };
    let sum = |[a, b]: [uint8x16_t; 2]| u32::from(vaddlvq_u8(a)) + u32::from(vaddlvq_u8(b));
    let whole = own[1].len() / TILE;
    let rows = own.map(|line| line.as_chunks::<16>().0);
    let other_rows = others.map(|line| line.as_chunks::<16>().0);
    for (n, tally) in tallies.iter_mut().enumerate().take(whole) {
        let [a, b] = [2 * n, 2 * n + 1].map(|n| {
            let [far, up, down] = rows.map(|row| at(row, n));
            let [before, after] = other_rows.map(|row| at(row, n));
            [
                out(after, up, down),
                out(before, up, down),
                out(up, far, down),
                vabdq_u8(before, after),
            ]
        });
        tally.after += sum([a[0], b[0]]);
        tally.before += sum([a[1], b[1]]);
        tally.own += sum([a[2], b[2]]);
        tally.moved += sum([a[3], b[3]]);
    }
    plain::tally(whole * TILE, own, others, tallies);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weights::LUMA;

    /// All that reads or writes memory here: Miri runs these, and not every instruction the rest
    /// is made of.
    #[test]
    fn samples_are_read_and_written_within_their_rows() {
        let row: Vec<u8> = (1..=36).collect();
        let copied = |n: usize| {
            let mut out = [0; 16];
            // SAFETY: every aarch64 processor the tests run on has NEON, which is all they need.
            unsafe { put(at(row.as_chunks().0, n), &mut out) };
            out
        };
        assert_eq!([copied(0), copied(1)].as_flattened(), &row[..32]);
        assert_eq!(copied(2), [0; 16]);
        let mut out = [0; 16];
        // SAFETY: as above.
        unsafe { put(table(&LUMA.edge), &mut out) };
        assert!(out.iter().zip(&LUMA.edge).all(|(a, b)| *a as i8 == *b));
    }
}
