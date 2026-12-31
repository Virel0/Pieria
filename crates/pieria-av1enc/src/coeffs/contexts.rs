//! The contexts of `coeff_base` and `coeff_br` (8.3.2) for every position of a block at once.
//!
//! A position's contexts add up the levels of a few neighbours to its right and below. In
//! the specification's process those are the levels coded so far, from the last in scan order
//! back; the scans here go diagonal by diagonal, so every neighbour a context reads, one or
//! two diagonals further, is coded before it, or lies past the end of block and is zero. So
//! the contexts of a block follow from its levels alone, and rows of them are worked out as
//! bytes, which the compiler turns into vector instructions.

use super::GOLOMB_ABOVE;
use crate::tables::{COEFF_BASE_CTX_OFFSET, MAG_REF_OFFSET, SIG_REF_DIFF_OFFSET};

/// The side of the largest transform, 32 × 32.
const MOST: usize = 32;
/// How far right or down of its position a context reads.
const REACH: usize = 2;
/// Bytes from one row of [`Room::held`] to the next.
const STRIDE: usize = MOST + REACH;

/// What the contexts are worked out in, kept from one block to the next.
#[derive(Debug, Clone)]
pub(super) struct Room {
    /// The block's levels without their signs, 15 at most, which no context tells from more;
    /// past its last column and row, zeros.
    held: Vec<u8>,
    /// The `coeff_base` and the `coeff_br` context of each position, by the block's rows.
    base: Vec<u8>,
    br: Vec<u8>,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            held: vec![0; STRIDE * STRIDE],
            base: vec![0; MOST * MOST],
            br: vec![0; MOST * MOST],
        }
    }
}

impl Room {
    /// The `coeff_base` contexts, for any position but the end of block, and the `coeff_br`
    /// contexts of a block of `levels`, `4 << tx` wide, by its rows. Its levels past
    /// position `last`, the last in scan order that isn't zero, are zero; the contexts of
    /// rows without levels up to it are left out, and are of no use.
    pub(super) fn contexts(&mut self, levels: &[i32], tx: usize, last: usize) -> [&[u8]; 2] {
        crate::simd::wider(
            #[inline(always)]
            || match tx {
                0 => self.fill::<4>(levels, tx, last),
                1 => self.fill::<8>(levels, tx, last),
                2 => self.fill::<16>(levels, tx, last),
                _ => self.fill::<32>(levels, tx, last),
            },
        );
        [&self.base, &self.br]
    }

    /// [`Room::contexts`] for a block `N` wide.
    #[inline(always)]
    fn fill<const N: usize>(&mut self, levels: &[i32], tx: usize, last: usize) {
        // The last diagonal with a level reaches this row at most.
        let rows = (last / N + last % N + 1).min(N);
        let most = GOLOMB_ABOVE + 1;
        let (from, _) = levels.as_chunks::<N>();
        let nothing = [0; N];
        let from = from.iter().chain(std::iter::repeat(&nothing));
        let held = self.held.chunks_mut(STRIDE).take(rows + REACH);
        for (held, from) in held.zip(from) {
            if let Some((held, past)) = held.split_first_chunk_mut::<N>() {
                for (h, l) in held.iter_mut().zip(from) {
                    *h = l.unsigned_abs().min(most) as u8;
                }
                past.iter_mut().take(REACH).for_each(|p| *p = 0);
            }
        }
        let (base, _) = self.base.as_chunks_mut::<N>();
        let (br, _) = self.br.as_chunks_mut::<N>();
        for (row, (base, br)) in base.iter_mut().zip(br).take(rows).enumerate() {
            let held = self.held.get(row * STRIDE..).unwrap_or(&[]);
            let sums = neighbours::<N>(held, SIG_REF_DIFF_OFFSET.as_chunks().0, 5, 3);
            let offsets = COEFF_BASE_CTX_OFFSET.get(tx * 25 + row.min(4) * 5..);
            let offsets = offsets.and_then(|o| o.first_chunk::<5>());
            let [a, b, c, d, rest] = offsets.copied().unwrap_or_default();
            let mut added = [rest; N];
            added.iter_mut().zip([a, b, c, d]).for_each(|(o, v)| *o = v);
            for ((base, sum), offset) in base.iter_mut().zip(sums).zip(added) {
                *base = ((sum + 1) >> 1).min(4) + offset;
            }
            let sums = neighbours::<N>(held, MAG_REF_OFFSET.as_chunks().0, 3, u8::MAX);
            let mut added = [14; N];
            if row < 2 {
                added.iter_mut().take(2).for_each(|o| *o = 7);
            }
            for ((br, sum), offset) in br.iter_mut().zip(sums).zip(added) {
                *br = ((sum + 1) >> 1).min(6) + offset;
            }
        }
        // The first position's own rules: context 0, and nothing added.
        if let Some(first) = self.base.first_mut() {
            *first = 0;
        }
        if let Some(first) = self.br.first_mut() {
            *first -= 7;
        }
    }
}

/// For each of the `N` positions of the row that `held` starts with, the sum of the levels at
/// the first `count` of `offsets` (rows down and columns right) from it, each `most` at most.
#[inline(always)]
fn neighbours<const N: usize>(held: &[u8], offsets: &[[u8; 2]], count: usize, most: u8) -> [u8; N] {
    let mut sums = [0u8; N];
    for &[down, right] in offsets.iter().take(count) {
        let from = usize::from(down) * STRIDE + usize::from(right);
        if let Some(held) = held.get(from..).and_then(|h| h.first_chunk::<N>()) {
            for (sum, &h) in sums.iter_mut().zip(held) {
                // At most 5 levels of 3, or 3 of 15.
                *sum = sum.wrapping_add(h.min(most));
            }
        }
    }
    sums
}

#[cfg(test)]
mod tests;
