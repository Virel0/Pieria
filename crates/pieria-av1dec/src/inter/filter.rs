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

use super::Rounding;
use crate::plane::Sample;
use crate::simd::interp::{Last, Shape, Source};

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

/// Filters the rows of `out` with the taps of the filter that aren't always 0
/// ([`Source::filter`]).
fn pass<T: Source>(data: &[T], shape: Shape, taps: &Taps, last: Last, out: &mut [i16]) {
    match taps.filter {
        0 | 1 => T::filter::<1, 6>(data, shape, &taps.taps, last, out),
        2 => T::filter::<0, 8>(data, shape, &taps.taps, last, out),
        3 => T::filter::<3, 2>(data, shape, &taps.taps, last, out),
        _ => T::filter::<2, 4>(data, shape, &taps.taps, last, out),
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
                    // 10 bits and four more at most.
                    let s = Into::<u16>::into(s) as i16;
                    *out = (s << rounding.post) - bias as i16;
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
            let n = w * (h + MORE);
            if mids.len() < n {
                mids.resize(n, 0);
            }
            let mids = mids.get_mut(..n).unwrap_or_default();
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
