//! The interpolation filters (7.11.3.4) over a block at the reference's own scale.
//!
//! The specification runs both filters over every block, rounding after each. At a whole
//! sample a filter is its middle tap alone, 128, whose product a rounding takes back whole
//! but for the bits kept, so one filter or both are left out there, and the result is the
//! same:
//!
//! - `Round2( 128 * s, 3 )` is `16 * s`, and `Round2( 16 * x, n )` is `Round2( x, n - 4 )`;
//! - `Round2( 128 * x, n )` is `Round2( x, n - 7 )`.
//!
//! The taps that are 0 at every position of a filter are left out too.

use std::array::from_fn;

use super::Rounding;
use crate::plane::Sample;
use crate::util::at;

/// How far before a sample its filter's first tap lies, and how many samples more than its
/// own a block reads each way.
pub(super) const BEFORE: usize = 3;
pub(super) const MORE: usize = 7;

/// A filter at one position: its taps, and which filter it is of `Subpel_Filters`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Taps {
    pub(super) taps: [i16; 8],
    pub(super) filter: usize,
}

/// The samples a block is filtered from: `at` is the first one a filter of eight taps each
/// way reads.
#[derive(Debug, Clone, Copy)]
pub(super) struct From<'a, T> {
    pub(super) data: &'a [T],
    pub(super) stride: usize,
    pub(super) at: usize,
}

/// A last rounding: `Round2( x, shift )`, less the bias a prediction is held with.
#[derive(Debug, Clone, Copy)]
struct Last {
    shift: u32,
    bias: i32,
}

/// One row filtered: `lines[k]` holds the samples tap `k` is applied to.
#[inline(always)]
fn row<T: Copy + Into<i32>, const L: usize, const N: usize>(
    lines: [&[T]; N],
    taps: [i32; N],
    last: Last,
    out: &mut [i16],
) {
    let start = ((1 << last.shift) >> 1) - (last.bias << last.shift);
    for (x, out) in out.as_chunks_mut::<L>().0.iter_mut().enumerate() {
        let mut sums = [start; L];
        for (line, tap) in lines.iter().zip(taps) {
            let samples = line.get(x * L..).and_then(|line| line.first_chunk::<L>());
            for (sum, &s) in sums.iter_mut().zip(samples.into_iter().flatten()) {
                *sum += tap * s.into();
            }
        }
        for (out, sum) in out.iter_mut().zip(sums) {
            *out = (sum >> last.shift) as i16;
        }
    }
}

/// Which samples a filter runs over: rows of `w` samples `stride` apart, the samples of one
/// filter `step` apart.
#[derive(Debug, Clone, Copy)]
struct Shape {
    w: usize,
    stride: usize,
    step: usize,
}

/// The filter of `N` taps from tap `FIRST` on over the rows of `out`, `L` samples at once.
/// `data` starts at the sample the first of eight taps is applied to for the first of `out`.
#[inline(always)]
fn rows<T: Copy + Into<i32>, const L: usize, const FIRST: usize, const N: usize>(
    data: &[T],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    let taps = from_fn(|k| i32::from(at(taps, FIRST + k)));
    for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
        let lines: [&[T]; N] = from_fn(|k| {
            let from = y * shape.stride + (FIRST + k) * shape.step;
            data.get(from..).unwrap_or_default()
        });
        row::<T, L, N>(lines, taps, last, out);
    }
}

/// [`rows`] with as many samples at once as the width allows.
fn by_width<T: Copy + Into<i32>, const FIRST: usize, const N: usize>(
    data: &[T],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    match shape.w {
        2 => rows::<T, 2, FIRST, N>(data, shape, taps, last, out),
        4 => rows::<T, 4, FIRST, N>(data, shape, taps, last, out),
        8 => rows::<T, 8, FIRST, N>(data, shape, taps, last, out),
        16 | 32 | 64 | 128 => rows::<T, 16, FIRST, N>(data, shape, taps, last, out),
        _ => rows::<T, 1, FIRST, N>(data, shape, taps, last, out),
    }
}

/// [`by_width`] with the taps of the filter that aren't always 0.
fn pass<T: Copy + Into<i32>>(data: &[T], shape: Shape, taps: &Taps, last: Last, out: &mut [i16]) {
    match taps.filter {
        0 | 1 => by_width::<T, 1, 6>(data, shape, &taps.taps, last, out),
        2 => by_width::<T, 0, 8>(data, shape, &taps.taps, last, out),
        3 => by_width::<T, 3, 2>(data, shape, &taps.taps, last, out),
        _ => by_width::<T, 2, 4>(data, shape, &taps.taps, last, out),
    }
}

/// The prediction of a block of `w` by `h` samples from the samples `from`, through the
/// filters `taps` (down, across), none at a whole sample: rows of `w` samples in `pred`, each
/// less the bias of `rounding`.
pub(super) fn block<T: Sample>(
    from: From<'_, T>,
    [w, h]: [usize; 2],
    taps: [Option<Taps>; 2],
    rounding: Rounding,
    mids: &mut Vec<i16>,
    pred: &mut [i16],
) {
    let From { data, stride, at } = from;
    let start = |at: usize| data.get(at..).unwrap_or_default();
    let pred = pred.get_mut(..w * h).unwrap_or_default();
    let across = Shape { w, stride, step: 1 };
    let down = Shape {
        w,
        stride,
        step: stride,
    };
    let bias = rounding.bias;
    match taps {
        [None, None] => {
            let rows = start(at + BEFORE * stride + BEFORE).chunks(stride);
            for (out, row) in pred.chunks_exact_mut(w).zip(rows) {
                for (out, &s) in out.iter_mut().zip(row) {
                    *out = ((Into::<i32>::into(s) << rounding.post) - bias) as i16;
                }
            }
        }
        [None, Some(taps)] => {
            let data = start(at + BEFORE * stride);
            let more = rounding.round1 - 7;
            if more == 0 {
                let shift = rounding.round0;
                pass(data, across, &taps, Last { shift, bias }, pred);
                return;
            }
            let shift = rounding.round0;
            pass(data, across, &taps, Last { shift, bias: 0 }, pred);
            for out in pred.iter_mut() {
                *out = (*out + (1 << (more - 1))) >> more;
            }
            debug_assert_eq!(bias, 0);
        }
        [Some(taps), None] => {
            let shift = rounding.round1 - 4;
            pass(start(at + BEFORE), down, &taps, Last { shift, bias }, pred);
        }
        [Some(vertical), Some(horizontal)] => {
            mids.clear();
            mids.resize(w * (h + MORE), 0);
            let shift = rounding.round0;
            pass(
                start(at),
                across,
                &horizontal,
                Last { shift, bias: 0 },
                mids,
            );
            let shift = rounding.round1;
            let down = Shape {
                w,
                stride: w,
                step: w,
            };
            pass(mids, down, &vertical, Last { shift, bias }, pred);
        }
    }
}
