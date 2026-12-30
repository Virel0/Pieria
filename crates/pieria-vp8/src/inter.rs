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

/// A block's source lines copied from around a frame's edge.
type Copied = [u8; COPY_STRIDE * MOST];

/// What a block of some size is made from, wherever it lies: its first sample in the frame it is
/// predicted from and the filters between samples.
struct Way {
    whole: [isize; 2],
    taps: [&'static [i16; 6]; 2],
    /// Whether it goes through the filters, across and down.
    ways: [bool; 2],
    size: [usize; 2],
}

impl Way {
    /// Between samples goes by the filter of six samples, or that of two if `two`.
    fn new(from: From8, two: bool, size: [usize; 2]) -> Self {
        let taps = if two { &TWO_TAPS } else { &SIX_TAPS };
        Self {
            whole: from.whole,
            taps: from.part.map(|part| taps.get(part & 7).unwrap_or(&taps[0])),
            ways: from.part.map(|part| part != 0),
            size,
        }
    }

    /// The block of `to`, whose source is in `view` or, where some of it is past the plane's edges,
    /// put in `copy`.
    fn block<'a>(
        &self,
        view: &View<'a>,
        copy: &'a mut Option<Copied>,
        to: To<'a>,
    ) -> simd::Block<'a> {
        let ([x, y], [w, h]) = (self.whole, self.size);
        // The samples before and after each that its filter reads.
        let [(left, right), (over, under)] = self.ways.map(|way| if way { (2, 3) } else { (0, 0) });
        let (x0, y0) = (x - left as isize, y - over as isize);
        let (wide, high) = (simd::read(w) + left + right, h + over + under);
        let inside = x0 >= 0
            && y0 >= 0
            && x0 as usize + wide <= view.stride
            && y0 as usize + high <= view.height;
        let (src, at, stride) = if inside {
            let at = y as usize * view.stride + x as usize;
            (view.data, at, view.stride)
        } else {
            let copy = copy.insert([0; COPY_STRIDE * MOST]);
            around(view, [x0, y0], [wide, high], copy);
            (&copy[..], over * COPY_STRIDE + left, COPY_STRIDE)
        };
        simd::Block {
            src,
            at,
            stride,
            across: self.taps[0],
            down: self.taps[1],
            to: to.plane,
            to_at: to.at,
            to_stride: to.stride,
            size: self.size,
        }
    }
}

/// Predicts the block `to` from `view`, a plane whose samples go on past its edges as they are there;
/// between samples by the filter of six samples, or that of two if `two`.
pub(crate) fn predict(view: &View<'_>, from: From8, two: bool, to: To<'_>) {
    let way = Way::new(from, two, to.size);
    simd::interpolate(way.block(view, &mut None, to), way.ways);
}

/// [`predict`] for the two planes of chroma at once: blocks of one size in the same place, at most 8
/// samples wide.
pub(crate) fn predict_two([u, v]: [&View<'_>; 2], from: From8, two: bool, [a, b]: [To<'_>; 2]) {
    let way = Way::new(from, two, a.size);
    let (mut copy_u, mut copy_v) = (None, None);
    let blocks = [way.block(u, &mut copy_u, a), way.block(v, &mut copy_v, b)];
    simd::interpolate_two(blocks, way.ways);
}

/// Copies the `wide` by `high` samples from `x0` and `y0` on to `copy`, those outside the plane from
/// its nearest.
#[cold]
fn around(view: &View<'_>, [x0, y0]: [isize; 2], [wide, high]: [usize; 2], copy: &mut Copied) {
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
