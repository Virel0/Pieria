//! aarch64: NEON, checked for at run time.

use std::arch::aarch64::{
    int8x16_t, uint8x16_t, uint16x8_t, vabdq_u8, vaddlvq_u8, vaddq_u8, vbslq_u8, vcltq_u8,
    vdupq_n_u8, vget_low_u8, vld1q_s8, vld1q_u8, vmaxq_u8, vmaxvq_u8, vminq_u8, vmlal_high_u8,
    vmlal_u8, vmlsl_high_u8, vmlsl_u8, vmull_high_u8, vmull_u8, vorrq_u8, vqaddq_u8,
    vqrshrun_high_n_s16, vqrshrun_n_s16, vqsubq_u8, vqtbl1q_u8, vreinterpretq_s16_u16,
    vreinterpretq_u8_s8, vrhaddq_u8, vshrq_n_u8, vst1q_u8,
};

use super::{blocks, blocks_mut, spans};
use crate::plain::{self, NOISE, Near, SLANTED, TILE, Tally};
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

/// [`plain::steps`] and [`plain::smooth`].
pub(super) fn moved(apart: [&[u8]; 5], step: usize, raw: &mut [u8], out: &mut [u8]) {
    checked!(moved_with(apart, step, raw, out));
}

/// [`plain::line`].
pub(super) fn line(near: &Near<'_, u8>, by: (&[u8], &Weights), step: usize, out: &mut [u8]) {
    checked!(line_with(near, by, step, out));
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

/// Puts `samples` in `out`.
#[inline]
#[target_feature(enable = "neon")]
fn put(samples: uint8x16_t, out: &mut [u8; 16]) {
    // SAFETY: the array holds the 16 bytes written.
    unsafe { vst1q_u8(out.as_mut_ptr(), samples) }
}

#[target_feature(enable = "neon")]
fn differ_with(a: &[u8], b: &[u8], out: &mut [u8]) {
    let (a_blocks, b_blocks) = (a.as_chunks::<16>().0, b.as_chunks::<16>().0);
    for (n, out) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        put(vabdq_u8(at(a_blocks, n), at(b_blocks, n)), out);
    }
    plain::differ(a.len() & !15, a, b, out);
}

#[target_feature(enable = "neon")]
fn moved_with(apart: [&[u8]; 5], step: usize, raw: &mut [u8], out: &mut [u8]) {
    let wide = out.len();
    let rows = apart.map(|line| line.as_chunks::<16>().0);
    for (n, raw) in raw.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        let [a, b, c, d, e] = rows.map(|row| at(row, n));
        let around = vrhaddq_u8(vrhaddq_u8(b, d), vrhaddq_u8(a, e));
        put(vrhaddq_u8(c, around), raw);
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
#[target_feature(enable = "neon")]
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
        let sides = vrhaddq_u8(at(left, n), at(right, n));
        put(vrhaddq_u8(sides, at(here, n)), out);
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

/// The mean of the lines above and below along the edge, given with their neighbours on both sides.
#[inline]
#[target_feature(enable = "neon")]
fn edge(
    [a0, a1, a2, a3, a4]: [uint8x16_t; 5],
    [b0, b1, b2, b3, b4]: [uint8x16_t; 5],
) -> uint8x16_t {
    let cost = |a: [uint8x16_t; 3], b: [uint8x16_t; 3]| {
        let sides = vrhaddq_u8(vabdq_u8(a[0], b[0]), vabdq_u8(a[2], b[2]));
        vrhaddq_u8(sides, vabdq_u8(a[1], b[1]))
    };
    let slanted = vdupq_n_u8(SLANTED as u8);
    let straight = cost([a1, a2, a3], [b1, b2, b3]);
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

/// A plane's weights, each the sixteen numbers of its classes.
struct Tables {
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
    out: &mut [u8],
) {
    let tables = Tables {
        kept: table(&weights.kept),
        woven: table(&weights.woven),
        edge: table(&weights.edge),
        median: table(&weights.median),
        far: table(&weights.far.map(|w| w + UP)),
        around: table(&weights.around),
    };
    let wide = out.len();
    let inner = wide.saturating_sub(4 * step);
    for (from, count) in spans(inner) {
        let _ = line_blocks(near, (moved, &tables), step, (from + 2 * step, count), out);
    }
    let ends = if inner < 16 {
        [0..wide, 0..0]
    } else {
        [0..2 * step, wide - 2 * step..wide]
    };
    for end in ends {
        plain::line(end, near, (moved, weights), step, out);
    }
}

/// [`plain::line`] of `count` blocks from sample `from` on; none where a line is too short.
#[inline]
#[target_feature(enable = "neon")]
fn line_blocks(
    near: &Near<'_, u8>,
    (moved, tables): (&[u8], &Tables),
    step: usize,
    (from, count): (usize, usize),
    out: &mut [u8],
) -> Option<()> {
    let row = |line, from| blocks(line, from, count);
    let [far_up, up, down, far_down] = near.own;
    let (far_up, far_down) = (row(far_up, from)?, row(far_down, from)?);
    let (up0, up1) = (row(up, from - 2 * step)?, row(up, from - step)?);
    let (up2, up3, up4) = (
        row(up, from)?,
        row(up, from + step)?,
        row(up, from + 2 * step)?,
    );
    let (down0, down1) = (row(down, from - 2 * step)?, row(down, from - step)?);
    let (down2, down3) = (row(down, from)?, row(down, from + step)?);
    let down4 = row(down, from + 2 * step)?;
    let [before_up, before, before_down] = near.before;
    let (before_up, before) = (row(before_up, from)?, row(before, from)?);
    let [after_up, after, after_down] = near.after;
    let (after_up, after) = (row(after_up, from)?, row(after, from)?);
    let (before_down, after_down) = (row(before_down, from)?, row(after_down, from)?);
    let moved = row(moved, from)?;
    let eight = vdupq_n_u8(8);
    for (n, out) in blocks_mut(out, from, count)?.iter_mut().enumerate() {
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
        let above = [at(up0, n), at(up1, n), at(up2, n), at(up3, n), at(up4, n)];
        let below = [
            at(down0, n),
            at(down1, n),
            at(down2, n),
            at(down3, n),
            at(down4, n),
        ];
        let least = vminq_u8(above[2], below[2]);
        let most = vmaxq_u8(above[2], below[2]);
        let median = vminq_u8(vmaxq_u8(between, least), most);
        let outer = vrhaddq_u8(at(far_up, n), at(far_down, n));
        let others = vrhaddq_u8(
            vrhaddq_u8(at(before_up, n), at(before_down, n)),
            vrhaddq_u8(at(after_up, n), at(after_down, n)),
        );
        let (kept, woven) = (by(tables.kept), by(tables.woven));
        // In 16 bits that may run over on the way, but not at the end.
        let sums = [
            vmull_u8(vget_low_u8(above[2]), vget_low_u8(kept)),
            vmull_high_u8(above[2], kept),
        ];
        let sums = plus(sums, below[2], kept);
        let sums = plus(plus(sums, before, woven), after, woven);
        let sums = plus(sums, edge(above, below), by(tables.edge));
        let sums = plus(plus(sums, median, by(tables.median)), outer, by(tables.far));
        let sums = less(sums, outer, vdupq_n_u8(UP as u8));
        let [low, high] = less(sums, others, by(tables.around)).map(|s| vreinterpretq_s16_u16(s));
        put(
            vqrshrun_high_n_s16::<6>(vqrshrun_n_s16::<6>(low), high),
            out,
        );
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
