//! The CDEF filter process (7.15.3) for a block whose neighbours all lie inside the frame,
//! as nearly every block's do: a row of the block at a time against the rows its neighbours
//! lie in, in 16-bit lanes ([`crate::simd::cdef`]), with no test of where a neighbour lies.
//! It gives [`filter_with`]'s samples.
//!
//! Neighbours whose strength is zero are not read. They add nothing to the sum; they do count
//! among the samples the result is held between, but with one strength at zero that hold
//! never binds: the other's taps weigh 12 sixteenths together and `constrain` gives each
//! neighbour's difference or less, so the result already lies between the sample and those
//! neighbours.

use super::{At, CDEF_DIRECTIONS, CDEF_PRI_TAPS, CDEF_SEC_TAPS, Filter, floor_log2};
use crate::plane::{Plane, Samples};
use crate::simd::{self, cdef::Tap};

/// The neighbours `f` reads with a strength that isn't zero, in a plane of `stride` samples
/// a row, each placed from the sample two rows above and two columns left of the one it is
/// a neighbour of; and how many there are.
#[inline(always)]
pub(crate) fn taps(f: Filter, stride: usize) -> ([Tap; 12], usize) {
    let set = usize::from((f.pri >> f.shift) & 1 == 1) * 2;
    let offset = |dir: usize, k: usize, i: usize| {
        isize::from(
            CDEF_DIRECTIONS
                .get(dir * 4 + k * 2 + i)
                .copied()
                .unwrap_or(0),
        )
    };
    let mut out = [(0, 0, 0, 0); 12];
    let mut count = 0;
    for k in 0..2 {
        let weights = [
            (f.dir, CDEF_PRI_TAPS.get(set + k), f.pri),
            ((f.dir + 6) & 7, CDEF_SEC_TAPS.get(set + k), f.sec),
            ((f.dir + 2) & 7, CDEF_SEC_TAPS.get(set + k), f.sec),
        ];
        for (dir, weight, strength) in weights {
            for sign in [-1, 1] {
                let weight = weight.copied().unwrap_or(0);
                // A neighbour lies at most 2 samples away, each way.
                let (dy, dx) = (sign * offset(dir, k, 0), sign * offset(dir, k, 1));
                let after = (2 + dy) * stride as isize + 2 + dx;
                let adjust = (f.damping - floor_log2(strength)).max(0) as u32;
                let tap = (after as usize, weight as i16, strength as i16, adjust);
                if let (true, Some(slot)) = (strength != 0, out.get_mut(count)) {
                    *slot = tap;
                    count += 1;
                }
            }
        }
    }
    (out, count)
}

/// Filters the block `b` of `plane` of `input` with `f` into `out`, if every neighbour the
/// process could read lies inside the frame; otherwise does nothing and gives false.
pub(super) fn filter_inside(
    input: &Plane,
    out: &mut impl Samples,
    plane: usize,
    b: At,
    f: Filter,
) -> bool {
    let sub = usize::from(plane > 0);
    let (x0, y0) = ((b.c * 4) >> sub, (b.r * 4) >> sub);
    let n = 8 >> sub;
    let (w, h) = ((b.area.mi_cols * 4) >> sub, (b.area.mi_rows * 4) >> sub);
    // A neighbour lies at most 2 samples away, each way.
    if x0 < 2 || y0 < 2 || x0 + n + 2 > w || y0 + n + 2 > h {
        return filter_edged(input, out, (x0, y0, n), (w, h), f);
    }
    let stride = input.width();
    let (taps, count) = taps(f, stride);
    let block = simd::cdef::Block {
        window: input.from(x0 - 2, y0 - 2),
        stride,
        own: 2 * stride + 2,
        n,
    };
    let mut made = [[0u16; 8]; 8];
    let taps = taps.get(..count).unwrap_or(&[]);
    if !simd::cdef::filter_block(simd::level(), &block, taps, &mut made) {
        return false;
    }
    for (i, line) in made.iter().enumerate().take(n) {
        for (d, &s) in out.row_mut(x0, y0 + i, n).iter_mut().zip(line) {
            *d = s;
        }
    }
    true
}

/// [`filter_inside`] for the block of `n` × `n` samples at `x0`, `y0` at an edge of the
/// frame of `w` × `h` samples: the block and its neighbours are gathered in a window of
/// their own, those outside the frame marked as gone, and filtered as a block inside is.
fn filter_edged(
    input: &Plane,
    out: &mut impl Samples,
    (x0, y0, n): (usize, usize, usize),
    (w, h): (usize, usize),
    f: Filter,
) -> bool {
    const SIDE: usize = 12;
    if n > 8 || x0 + n > w || y0 + n > h {
        return false;
    }
    let mut window = [simd::cdef::GONE; SIDE * SIDE];
    for (i, line) in window
        .as_chunks_mut::<SIDE>()
        .0
        .iter_mut()
        .enumerate()
        .take(n + 4)
    {
        // Row `y0 - 2 + i`, from column `x0 - 2` on, as far as the frame goes.
        let Some(y) = (y0 + i).checked_sub(2).filter(|&y| y < h) else {
            continue;
        };
        let before = 2usize.saturating_sub(x0);
        let x = (x0 + before).saturating_sub(2);
        let row = input.row(x, y, (n + 4 - before).min(w - x));
        for (d, &s) in line.iter_mut().skip(before).zip(row) {
            *d = s;
        }
    }
    let (taps, count) = taps(f, SIDE);
    let block = simd::cdef::Block {
        window: &window,
        stride: SIDE,
        own: 2 * SIDE + 2,
        n,
    };
    let mut made = [[0u16; 8]; 8];
    let taps = taps.get(..count).unwrap_or(&[]);
    if !simd::cdef::filter_block_edged(simd::level(), &block, taps, &mut made) {
        return false;
    }
    for (i, line) in made.iter().enumerate().take(n) {
        for (d, &s) in out.row_mut(x0, y0 + i, n).iter_mut().zip(line) {
            *d = s;
        }
    }
    true
}
