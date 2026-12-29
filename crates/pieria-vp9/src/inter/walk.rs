//! How the vector code goes over a block of samples to filter it one way
//! ([`super::taps`]): the same walk for every kind of register and sample, which only makes the
//! sums ([`Sums`], [`Down`]).
//!
//! Across a row, the samples of all eight taps of sixteen places lie in 23 samples, found
//! once. Down the columns, a strip of columns is walked from the top: each row of it is
//! read once, joined with the one above it once, and what that makes stays in registers for the
//! four places below that it holds two taps of.

use super::taps::Block;
use crate::picture::Sample;

/// The sums of a filter's taps for samples of one kind.
pub(crate) trait Places: Copy {
    /// The samples.
    type Sample: Sample;
    /// One row, a place at a time: `out` from the samples of `row` `step` apart.
    fn plain_row(self, row: &[Self::Sample], step: usize, out: &mut [Self::Sample]);
}

/// What makes the filtered samples of a row from the samples of each tap.
pub(crate) trait Sums: Down<8> {
    /// Sixteen places across: a place's taps are the samples from it on.
    fn sixteen(self, from: &[Self::Sample; 23]) -> [Self::Sample; 16];
    /// Eight places across; the last sample of `from` is a tap of none.
    fn eight(self, from: &[Self::Sample; 16]) -> [Self::Sample; 8];
    /// Filters the sixteen columns of `block` from column `x` down with [`down`], if there
    /// are registers for that many at once; says whether it did.
    #[inline(always)]
    fn sixteen_down(self, _: &mut Block<'_, Self::Sample>, _: usize) -> bool {
        false
    }
}

/// What makes the filtered samples of a strip of `N` columns from its rows.
pub(crate) trait Down<const N: usize>: Places {
    /// A row of the strip.
    type Row: Copy;
    /// Two rows, one below the other, as two taps are multiplied with them.
    type Two: Copy;
    /// Reads a row.
    fn row(self, from: &[Self::Sample; N]) -> Self::Row;
    /// Joins a row with the one below it.
    fn two(self, above: Self::Row, below: Self::Row) -> Self::Two;
    /// A row's places, from the eight rows that are its taps, by twos.
    fn made(self, rows: [Self::Two; 4]) -> [Self::Sample; N];
}

/// Filters `block` a place at a time, from column `x` of row `y` on, and the rows below from
/// `x` on, `wide` columns or as many as there are: blocks of widths no frame has, and those whose
/// samples end within the registers' reach.
#[cold]
fn plainly<S: Places>(sums: S, block: &mut Block<'_, S::Sample>, [x, y]: [usize; 2], wide: usize) {
    let rows = block.out.chunks_mut(block.out_stride.max(1));
    for (y, out) in rows.enumerate().take(block.size[1]).skip(y) {
        let row = block.src.get(y * block.src_stride + x..);
        let out = out.get_mut(x..).unwrap_or_default();
        let wide = wide.min(block.size[0].saturating_sub(x)).min(out.len());
        let out = out.get_mut(..wide).unwrap_or_default();
        sums.plain_row(row.unwrap_or_default(), block.step, out);
    }
}

/// Filters the first `W` columns of `block` across, `W` being 4 or 8: says how many rows it
/// did before the samples ended.
#[inline(always)]
fn narrow<S: Sums, const W: usize>(sums: S, block: &mut Block<'_, S::Sample>) -> usize {
    let rows = block.src.chunks(block.src_stride.max(1));
    let outs = block.out.chunks_mut(block.out_stride.max(1));
    let mut done = 0;
    for (from, out) in rows.zip(outs).take(block.size[1]) {
        let mut held = [S::Sample::default(); 16];
        let from = if let Some(all) = from.first_chunk::<16>() {
            all
        } else if let Some(all) = from.get(..W + 7) {
            held.iter_mut().zip(all).for_each(|(to, &s)| *to = s);
            &held
        } else {
            break;
        };
        let (Some(to), Some(made)) = (
            out.first_chunk_mut::<W>(),
            sums.eight(from).first_chunk().copied(),
        ) else {
            break;
        };
        *to = made;
        done += 1;
    }
    done
}

/// Filters `block`, of a multiple of sixteen columns, across: says how many rows it did
/// before the samples ended.
#[inline(always)]
fn wide<S: Sums>(sums: S, block: &mut Block<'_, S::Sample>) -> usize {
    let [w, h] = block.size;
    let outs = block.out.chunks_mut(block.out_stride.max(1));
    for (y, out) in outs.take(h).enumerate() {
        let from = block.src.get(y * block.src_stride..);
        let from = from.and_then(|from| from.get(..w + 7));
        let (Some(from), Some(out)) = (from, out.get_mut(..w)) else {
            return y;
        };
        for (k, to) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            if let Some(all) = from.get(16 * k..).and_then(|from| from.first_chunk()) {
                *to = sums.sixteen(all);
            }
        }
    }
    h
}

/// Filters `W` columns of `block` from column `x` down with `sums`, a strip of `N`, which
/// may be more, at once: two rows a step, as every other row's taps come in the same twos.
#[inline(always)]
pub(crate) fn down<S: Down<N>, const N: usize, const W: usize>(
    sums: S,
    block: &mut Block<'_, S::Sample>,
    x: usize,
) {
    let from = block.src.get(x..).unwrap_or_default();
    let mut rows = from.chunks(block.step.max(1));
    let mut row = || Some(sums.row(rows.next()?.first_chunk()?));
    let first = || {
        let (a, b, c, d) = (row()?, row()?, row()?, row()?);
        let (e, f, g) = (row()?, row()?, row()?);
        let even = [sums.two(a, b), sums.two(c, d), sums.two(e, f)];
        let odd = [sums.two(b, c), sums.two(d, e), sums.two(f, g)];
        Some((even, odd, g, row))
    };
    let Some((mut even, mut odd, mut last, mut row)) = first() else {
        return plainly(sums, block, [x, 0], W);
    };
    let to = block.out.get_mut(x..).unwrap_or_default();
    let mut outs = to.chunks_mut(block.out_stride.max(1)).take(block.size[1]);
    let mut done = 0;
    let give = |to: &mut [S::Sample], made: [S::Sample; N]| {
        if let (Some(to), Some(made)) = (to.first_chunk_mut::<W>(), made.first_chunk()) {
            *to = *made;
        }
    };
    while let Some(to) = outs.next() {
        let Some(next) = row() else {
            return plainly(sums, block, [x, done], W);
        };
        let two = sums.two(last, next);
        give(to, sums.made([even[0], even[1], even[2], two]));
        even = [even[1], even[2], two];
        let Some(to) = outs.next() else {
            return;
        };
        let Some(after) = row() else {
            return plainly(sums, block, [x, done + 1], W);
        };
        let two = sums.two(next, after);
        give(to, sums.made([odd[0], odd[1], odd[2], two]));
        odd = [odd[1], odd[2], two];
        last = after;
        done += 2;
    }
}

/// Filters `block` with `sums`. To be inlined where the processor has their instructions.
#[inline(always)]
pub(crate) fn walk<S: Sums>(sums: S, mut block: Block<'_, S::Sample>) {
    let [w, h] = block.size;
    if block.step == 1 {
        let done = match w {
            4 => narrow::<S, 4>(sums, &mut block),
            8 => narrow::<S, 8>(sums, &mut block),
            _ if w.is_multiple_of(16) => wide(sums, &mut block),
            _ => 0,
        };
        if done < h {
            plainly(sums, &mut block, [0, done], w);
        }
        return;
    }
    let mut x = 0;
    while x + 16 <= w && sums.sixteen_down(&mut block, x) {
        x += 16;
    }
    while x + 8 <= w {
        down::<S, 8, 8>(sums, &mut block, x);
        x += 8;
    }
    if x + 4 == w {
        down::<S, 8, 4>(sums, &mut block, x);
    } else if x < w {
        plainly(sums, &mut block, [x, 0], w - x);
    }
}
