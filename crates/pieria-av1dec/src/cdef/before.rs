//! The samples CDEF filters blocks from, copied before any of them changes.

use crate::plane::{Plane, Sample};
use crate::simd::cdef::{REACH, SIDE, Window};

/// One plane of a line of blocks.
#[derive(Debug, Clone, Copy)]
pub(super) struct Part {
    /// A block's width and height, and the line's first row.
    pub(super) block: [usize; 2],
    pub(super) y: usize,
    /// How many of the plane's samples, across and down, are in the frame's blocks.
    pub(super) size: [usize; 2],
}

/// Copies into `window` what the blocks of `plane` from sample `x0` of the line `part` are
/// filtered from: their rows, and [`REACH`] more each way. A row has `N` samples in five parts
/// of `U`, of which those the blocks `marks` reach are copied. The rows above are `above`, if
/// they aren't in the plane as they were.
#[inline(never)]
pub(super) fn load<T: Sample, const N: usize, const U: usize>(
    window: &mut Window<T>,
    plane: &Plane<T>,
    above: Option<&[T]>,
    part: &Part,
    (x0, marks): (usize, u8),
) {
    let ([w, h], [width, _], y) = (part.block, part.size, part.y);
    let (first, last) = (
        marks.trailing_zeros() as usize,
        8 - marks.leading_zeros() as usize,
    );
    let parts = first * w / U..(last * w + 2 * REACH).div_ceil(U);
    let (first, rest) = window.split_at_mut(REACH);
    let from = x0.checked_sub(REACH);
    let mut own = 0;
    if let Some(above) = above {
        for (i, to) in first.iter_mut().enumerate() {
            let row = from.and_then(|x| above.get(i * width + x..));
            if !some::<T, N, U>(to, row, &parts) {
                let row = above.get(i * width..(i + 1) * width).unwrap_or_default();
                fill(to, x0, |x, len| row.get(x..(x + len).min(row.len())));
            }
        }
        own = REACH;
    }
    let corner = from.zip((y + own).checked_sub(REACH));
    let (lines, stride) = corner
        .and_then(|(x, y)| plane.from(x, y))
        .unwrap_or_default();
    let into = first.iter_mut().chain(rest).enumerate().take(h + 2 * REACH);
    for (k, (i, to)) in into.skip(own).enumerate() {
        if !some::<T, N, U>(to, lines.get(k * stride..), &parts) {
            let y = (y + i).checked_sub(REACH);
            fill(to, x0, |x, len| y.map(|y| plane.row(x, y, len)));
        }
    }
}

/// Copies the parts `parts` of the first `N` samples of `from` to `to`, if it has as many
/// samples.
#[inline(always)]
fn some<T: Sample, const N: usize, const U: usize>(
    to: &mut [T; SIDE],
    from: Option<&[T]>,
    parts: &std::ops::Range<usize>,
) -> bool {
    let from = from.and_then(|from| from.first_chunk::<N>());
    let (Some(from), Some(to)) = (from, to.first_chunk_mut::<N>()) else {
        return false;
    };
    if parts.len() * U == N {
        *to = from.map(T::held);
    } else {
        let pairs = to
            .as_chunks_mut::<U>()
            .0
            .iter_mut()
            .zip(from.as_chunks::<U>().0);
        let pairs = pairs.take(parts.end).skip(parts.start);
        pairs.for_each(|(to, from)| *to = from.map(T::held));
    }
    true
}

/// [`load`] for one row of a window, whose first block starts at sample `x0`, as far as
/// there are samples: `row` gives up to so many from a sample on.
#[cold]
fn fill<'a, T: Sample>(
    to: &mut [T; SIDE],
    x0: usize,
    row: impl FnOnce(usize, usize) -> Option<&'a [T]>,
) {
    // Nothing is before the frame's first column.
    let (x, to) = match x0.checked_sub(REACH) {
        Some(x) => (x, &mut to[..]),
        None => (x0, to.get_mut(REACH..).unwrap_or_default()),
    };
    let row = row(x, to.len()).unwrap_or_default();
    to.iter_mut().zip(row).for_each(|(to, &s)| *to = s.held());
}
