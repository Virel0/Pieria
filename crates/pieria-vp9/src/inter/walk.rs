//! How the vector code goes over a block of samples of 8 bits to filter it one way
//! ([`super::taps`]): the same walk for every kind of register, which only makes the sums
//! ([`Sums`]).
//!
//! Across a row, the samples of all eight taps of sixteen places lie in 23 bytes, found
//! once. Down the columns, a strip of sixteen columns is walked from the top: each row of
//! it is found once and stays at hand for the eight places below that it is a tap of.

use super::taps::{Block, plain_row};

/// What makes the filtered samples from the samples of each tap.
pub(crate) trait Sums: Copy {
    /// Sixteen places, from sixteen samples of each tap.
    fn sixteen(self, from: [&[u8; 16]; 8]) -> [u8; 16];
    /// Eight places.
    fn eight(self, from: [&[u8; 8]; 8]) -> [u8; 8];
}

/// The `N` bytes of `from` from `at` on; `at + N` is within it wherever this is called.
#[inline(always)]
fn part<const N: usize, const M: usize>(from: &[u8; M], at: usize) -> &[u8; N] {
    const { assert!(N <= M) };
    from.get(at..)
        .and_then(|rest| rest.first_chunk())
        .unwrap_or(&[0; N])
}

/// A row filtered across: each place's taps are the samples from it on.
#[inline(always)]
fn across<S: Sums>(sums: S, row: &[u8], taps: &[i16; 8], out: &mut [u8]) {
    let mut x = 0;
    for to in out.as_chunks_mut::<16>().0 {
        let Some(all) = row.get(x..).and_then(|r| r.first_chunk::<23>()) else {
            break;
        };
        *to = sums.sixteen(std::array::from_fn(|k| part(all, k)));
        x += 16;
    }
    while let Some(to) = out.get_mut(x..).filter(|to| !to.is_empty()) {
        let Some(all) = row.get(x..).and_then(|r| r.first_chunk::<15>()) else {
            // The row ends within the samples: one place at a time.
            plain_row(row.get(x..).unwrap_or_default(), 1, taps, to);
            return;
        };
        let made = sums.eight(std::array::from_fn(|k| part(all, k)));
        match to.first_chunk_mut() {
            Some(to) => *to = made,
            None => to.iter_mut().zip(made).for_each(|(to, s)| *to = s),
        }
        x += 8;
    }
}

/// The rows of a strip of `N` columns from column `x` of a block, each found once.
struct Strip<'a, const N: usize> {
    src: &'a [u8],
    stride: usize,
    x: usize,
}

impl<'a, const N: usize> Strip<'a, N> {
    #[inline(always)]
    fn row(&self, y: usize) -> Option<&'a [u8; N]> {
        self.src.get(y * self.stride + self.x..)?.first_chunk()
    }

    /// The rows the first row's places are filtered from.
    #[inline(always)]
    fn first(&self) -> Option<[&'a [u8; N]; 8]> {
        Some([
            self.row(0)?,
            self.row(1)?,
            self.row(2)?,
            self.row(3)?,
            self.row(4)?,
            self.row(5)?,
            self.row(6)?,
            self.row(7)?,
        ])
    }
}

/// The rows from `y` on of the columns from `x` on of `block`, `wide` of them or as many as
/// the block has, filtered down a place at a time: where the samples end within a strip.
fn plainly(block: &mut Block<'_, u8>, [x, y]: [usize; 2], wide: usize) {
    let rows = block.out.chunks_mut(block.out_stride.max(1));
    for (y, out) in rows.enumerate().take(block.size[1]).skip(y) {
        let row = block.src.get(y * block.src_stride + x..);
        let out = out.get_mut(x..).unwrap_or_default();
        let wide = wide.min(block.size[0].saturating_sub(x)).min(out.len());
        plain_row(
            row.unwrap_or_default(),
            block.step,
            block.taps,
            out.get_mut(..wide).unwrap_or_default(),
        );
    }
}

/// A strip of `N` columns of `block` from column `x`, filtered down: `made` makes a row's
/// places from the eight rows that are its taps.
#[inline(always)]
fn down<const N: usize>(
    block: &mut Block<'_, u8>,
    x: usize,
    made: impl Fn([&[u8; N]; 8]) -> [u8; N],
) {
    let [w, h] = block.size;
    let strip = Strip::<N> {
        src: block.src,
        stride: block.step,
        x,
    };
    let Some(mut rows) = strip.first() else {
        return plainly(block, [x, 0], N);
    };
    for y in 0..h {
        let to = block
            .out
            .get_mut(y * block.out_stride + x..)
            .unwrap_or_default();
        let new = made(rows);
        match to.first_chunk_mut::<N>() {
            Some(to) if x + N <= w => *to = new,
            _ => to
                .iter_mut()
                .zip(new)
                .take(w - x)
                .for_each(|(to, s)| *to = s),
        }
        if y + 1 == h {
            break;
        }
        let [_, a, b, c, d, e, f, g] = rows;
        let Some(next) = strip.row(y + 8) else {
            return plainly(block, [x, y + 1], N);
        };
        rows = [a, b, c, d, e, f, g, next];
    }
}

/// Filters `block` with `sums`. To be inlined where the processor has their instructions.
#[inline(always)]
pub(crate) fn walk<S: Sums>(sums: S, mut block: Block<'_, u8>) {
    let [w, h] = block.size;
    if block.step == 1 {
        let rows = block.out.chunks_mut(block.out_stride.max(1));
        for (y, out) in rows.take(h).enumerate() {
            let row = block.src.get(y * block.src_stride..).unwrap_or_default();
            let wide = w.min(out.len());
            across(
                sums,
                row,
                block.taps,
                out.get_mut(..wide).unwrap_or_default(),
            );
        }
        return;
    }
    let mut x = 0;
    while x + 16 <= w {
        down::<16>(&mut block, x, |rows| sums.sixteen(rows));
        x += 16;
    }
    while x < w {
        down::<8>(&mut block, x, |rows| sums.eight(rows));
        x += 8;
    }
}
