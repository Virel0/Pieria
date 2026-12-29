//! Prediction from another frame (RFC 6386, 18): blocks of its samples a motion vector away,
//! between which a filter finds those at fractions of a sample.

use crate::frame::View;
use crate::simd;
use crate::tables::{SIX_TAPS, TWO_TAPS};

/// Where a block lies in the frame it is predicted from: its first sample, and how many eighths of a
/// sample past it, each across and down.
#[derive(Debug, Clone, Copy)]
pub(crate) struct From8 {
    pub(crate) whole: [isize; 2],
    pub(crate) part: [usize; 2],
}

/// The most lines or samples a line a block's filters read.
const MOST: usize = 16 + 5;
/// What the lines of a block copied from around a frame's edge are apart.
const COPY_STRIDE: usize = 32;

/// A block of `size` to predict, its lines `stride` apart from `at` on in `plane`.
#[derive(Debug)]
pub(crate) struct To<'a> {
    pub(crate) plane: &'a mut [u8],
    pub(crate) at: usize,
    pub(crate) stride: usize,
    pub(crate) size: [usize; 2],
}

/// Predicts the block `to` from `view`, a plane whose samples go on past its edges as they are there;
/// between samples by the filter of six samples, or that of two if `two`.
pub(crate) fn predict(view: &View<'_>, from: From8, two: bool, to: To<'_>) {
    let [w, h] = to.size;
    let [x, y] = from.whole;
    let taps = if two { &TWO_TAPS } else { &SIX_TAPS };
    let [across, down] = from.part.map(|part| taps.get(part & 7).unwrap_or(&taps[0]));
    // The samples before and after each that its filter reads.
    let [(left, right), (over, under)] = from.part.map(|part| match part {
        0 => (0, 0),
        _ => (2, 3),
    });
    let (x0, y0) = (x - left as isize, y - over as isize);
    let (wide, high) = (simd::read(w) + left + right, h + over + under);
    let inside = x0 >= 0
        && y0 >= 0
        && x0 as usize + wide <= view.stride
        && y0 as usize + high <= view.height;
    let mut copy = [0; COPY_STRIDE * MOST];
    let (src, at, stride) = if inside {
        let at = y as usize * view.stride + x as usize;
        (view.data, at, view.stride)
    } else {
        around(view, [x0, y0], [wide, high], &mut copy);
        (&copy[..], over * COPY_STRIDE + left, COPY_STRIDE)
    };
    let block = simd::Block {
        src,
        at,
        stride,
        across,
        down,
        to: to.plane,
        to_at: to.at,
        to_stride: to.stride,
        size: to.size,
    };
    simd::interpolate(block, from.part.map(|part| part != 0));
}

/// Copies the `wide` by `high` samples from `x0` and `y0` on to `copy`, those outside the plane from
/// its nearest.
#[cold]
fn around(
    view: &View<'_>,
    [x0, y0]: [isize; 2],
    [wide, high]: [usize; 2],
    copy: &mut [u8; COPY_STRIDE * MOST],
) {
    let last = [view.stride, view.height].map(|n| n as isize - 1);
    for (row, y) in copy
        .as_chunks_mut::<COPY_STRIDE>()
        .0
        .iter_mut()
        .take(high)
        .zip(y0..)
    {
        let y = y.clamp(0, last[1].max(0)) as usize;
        let line = view.data.get(y * view.stride..(y + 1) * view.stride);
        let line = line.unwrap_or_default();
        let (Some(&first), Some(&end)) = (line.first(), line.last()) else {
            continue;
        };
        // How many samples come from before the line, and how many from it.
        let before = (-x0).clamp(0, wide as isize) as usize;
        let from = x0.clamp(0, last[0] + 1) as usize;
        let within = (wide - before).min(line.len() - from);
        let row = row.get_mut(..wide).unwrap_or_default();
        row.fill(end);
        let (head, tail) = row.split_at_mut(before);
        head.fill(first);
        let samples = line.get(from..from + within).unwrap_or_default();
        tail.iter_mut().zip(samples).for_each(|(to, &s)| *to = s);
    }
}

#[cfg(test)]
mod tests;
