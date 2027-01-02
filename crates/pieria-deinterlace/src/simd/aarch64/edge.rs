//! The mean of the lines around a missing one along the edge at each sample.

use std::arch::aarch64::{
    uint8x16_t, vabdq_u8, vbslq_u8, vcltq_u8, vdupq_n_u8, vextq_u8, vmaxvq_u8, vminq_u8, vqaddq_u8,
    vrhaddq_u8,
};

use super::{at, load, put};
use crate::plain::SLANTED;
use crate::simd::{blocks, blocks_mut};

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

/// [`edge`] in `count` blocks from sample `from` on, but where nothing moves; none where a line is too
/// short. By itself, as what the samples are made of besides fills the registers. `STEP` is how far on the
/// sample beside one is, and `TWICE` two of them.
#[inline(never)]
#[target_feature(enable = "neon")]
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
