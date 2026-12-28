//! The intra prediction process (8.5.1).
//!
//! Each directional mode's rows are the same run of averages, each starting a sample or two
//! from the one before: the run is worked out once from the samples along the block's
//! edges and copied from ([`directional`]). The tests compare it with the process as the
//! specification words it.

use crate::picture::{Plane, Sample};
use crate::util::{at, put};

/// The intra modes.
const V_PRED: u8 = 1;
const H_PRED: u8 = 2;
const D45_PRED: u8 = 3;
const D135_PRED: u8 = 4;
const D117_PRED: u8 = 5;
const D153_PRED: u8 = 6;
const D207_PRED: u8 = 7;
const D63_PRED: u8 = 8;
const TM_PRED: u8 = 9;

/// What a transform block is predicted from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Edges {
    /// `haveLeft`, `haveAbove` and `notOnRight`.
    pub(crate) have_left: bool,
    pub(crate) have_above: bool,
    pub(crate) not_on_right: bool,
    /// `maxX` and `maxY`.
    pub(crate) max_x: usize,
    pub(crate) max_y: usize,
    pub(crate) bit_depth: u32,
}

/// The samples around a block of `N` by `N`.
struct Around<T, const N: usize> {
    /// `aboveRow[ -1 ]`.
    corner: T,
    /// `aboveRow` from 0: that over the block, and the `N` after it.
    above: [[T; N]; 2],
    /// `leftCol`.
    left: [T; N],
}

/// `aboveRow` and `leftCol` for the block at (`x`, `y`).
#[inline(always)]
fn around<T: Sample, const N: usize>(
    plane: &Plane<T>,
    [x, y]: [usize; 2],
    e: &Edges,
) -> Around<T, N> {
    let base = 1 << (e.bit_depth - 1);
    let mut s = Around {
        corner: T::of(base - 1),
        above: [[T::of(base - 1); N]; 2],
        left: [T::of(base + 1); N],
    };
    if e.have_above {
        let row = plane.unfiltered(y - 1);
        let row = row.get(..=e.max_x).unwrap_or(row);
        s.corner = T::of(base + 1);
        if e.have_left {
            s.corner = at(row, x - 1);
        }
        let from = row.get(x..).unwrap_or_default();
        let [over, after] = &mut s.above;
        reach(from, over);
        *after = [at(over, N - 1); N];
        if e.not_on_right && N == 4 {
            reach(from.get(N..).unwrap_or(&[]), after);
            if from.len() <= N {
                *after = [at(row, row.len().wrapping_sub(1)); N];
            }
        }
    }
    if e.have_left {
        let lines = plane.lines(x - 1, y);
        let held = N.min(e.max_y + 1 - y);
        let mut last = T::default();
        for (slot, line) in s.left.iter_mut().zip(lines.take(held)) {
            last = at(line, 0);
            *slot = last;
        }
        s.left.iter_mut().skip(held).for_each(|slot| *slot = last);
    }
    s
}

/// The first of `from` in `to`, the last again past its end.
#[inline(always)]
fn reach<T: Sample, const N: usize>(from: &[T], to: &mut [T; N]) {
    if let Some(all) = from.first_chunk() {
        *to = *all;
        return;
    }
    let last = from.last().copied().unwrap_or_default();
    let held = from.iter().copied().chain(std::iter::repeat(last));
    to.iter_mut().zip(held).for_each(|(to, s)| *to = s);
}

/// The most samples a run of averages has: three blocks' width.
const MOST: usize = 96;

/// A run of samples, or of averages of them, held as numbers.
type Run = [u16; MOST];

/// Rounded averages: entry `i` that of `edge[ i ]` and the one after it, and that of
/// `edge[ i ]` to `edge[ i + 2 ]`, the middle one counted twice.
#[inline(always)]
fn averages(edge: &Run) -> [Run; 2] {
    let (mut two, mut three) = ([0; MOST], [0; MOST]);
    for (slot, pair) in two.iter_mut().zip(edge.array_windows::<2>()) {
        *slot = (pair[0] + pair[1] + 1) >> 1;
    }
    for (slot, [a, b, c]) in three.iter_mut().zip(edge.array_windows::<3>()) {
        *slot = (a + 2 * b + c + 2) >> 2;
    }
    [two, three]
}

/// The samples along the block's edges as one run: from the last of `leftCol` up to its first,
/// the corner, then `aboveRow`.
#[inline(always)]
fn bent<T: Sample, const N: usize>(s: &Around<T, N>) -> Run {
    let mut edge = [0; MOST];
    let up = s.left.iter().rev().chain([&s.corner]);
    let all = up.chain(s.above.as_flattened());
    edge.iter_mut()
        .zip(all)
        .for_each(|(to, s)| *to = s.get() as u16);
    edge
}

/// The directional modes: a run of samples, and where in it each row starts, `N` samples
/// long: row 0 at `first`, and each next one `step` further, or before where `step` is less
/// than 0. D63 and D117 have two runs, for the even rows and the odd ones.
struct Rows {
    runs: [Run; 2],
    first: isize,
    step: isize,
}

/// The run of samples a directional `mode`'s rows are parts of.
#[inline(always)]
fn directional<T: Sample, const N: usize>(mode: u8, s: &Around<T, N>) -> Rows {
    let n = N as isize;
    let mut turns = [0; MOST];
    match mode {
        D45_PRED | D63_PRED => {
            let mut above = [at(&s.above[1], N - 1).get() as u16; MOST];
            let held = s.above.as_flattened();
            above
                .iter_mut()
                .zip(held)
                .for_each(|(to, s)| *to = s.get() as u16);
            let [two, mut three] = averages(&above);
            if mode == D63_PRED {
                return Rows {
                    runs: [two, three],
                    first: 0,
                    step: 1,
                };
            }
            // The last average would reach past `aboveRow`.
            put(&mut three, 2 * N - 2, at(&above, 2 * N - 1));
            Rows {
                runs: [three, three],
                first: 0,
                step: 1,
            }
        }
        D207_PRED => {
            let mut left = [at(&s.left, N - 1).get() as u16; MOST];
            left.iter_mut()
                .zip(&s.left)
                .for_each(|(to, s)| *to = s.get() as u16);
            let [two, three] = averages(&left);
            let pairs = turns.as_chunks_mut::<2>().0.iter_mut();
            pairs
                .zip(two.iter().zip(&three))
                .for_each(|(to, (&a, &b))| *to = [a, b]);
            Rows {
                runs: [turns, turns],
                first: 0,
                step: 2,
            }
        }
        D135_PRED => {
            let [_, three] = averages(&bent(s));
            Rows {
                runs: [three, three],
                first: n - 1,
                step: -1,
            }
        }
        D117_PRED => {
            // Down the left the averages are of three, and by turns the even rows' and the
            // odd ones'.
            let [two, three] = averages(&bent(s));
            let mut runs = [[0; MOST]; 2];
            let half = N / 2 - 1;
            for (odd, (run, over)) in runs.iter_mut().zip([&two, &three]).enumerate() {
                let over = over.iter().skip(N - odd);
                run.iter_mut()
                    .skip(half)
                    .zip(over)
                    .for_each(|(to, &v)| *to = v);
                for (k, to) in run.iter_mut().take(half).enumerate() {
                    *to = at(&three, 2 * k + 2 - odd);
                }
            }
            Rows {
                runs,
                first: half as isize,
                step: -1,
            }
        }
        _ => {
            let [two, three] = averages(&bent(s));
            let pairs = turns.as_chunks_mut::<2>().0.iter_mut();
            pairs
                .zip(two.iter().zip(&three))
                .for_each(|(to, (&a, &b))| *to = [a, b]);
            let over = three.iter().skip(N);
            turns
                .iter_mut()
                .skip(2 * N)
                .zip(over)
                .for_each(|(to, &v)| *to = v);
            Rows {
                runs: [turns, turns],
                first: 2 * n - 2,
                step: -2,
            }
        }
    }
}

/// The value every sample of a block has with DC_PRED: the average of the samples beside it
/// that there are.
#[inline(always)]
fn average<T: Sample, const N: usize>(s: &Around<T, N>, e: &Edges) -> T {
    let sum = |of: &[T; N]| of.iter().map(|s| s.get()).sum::<i32>();
    let (left, above, n) = (sum(&s.left), sum(&s.above[0]), N as i32);
    T::of(match (e.have_left, e.have_above) {
        (true, true) => (left + above + n) >> (n.trailing_zeros() + 1),
        (true, false) => (left + n / 2) >> n.trailing_zeros(),
        (false, true) => (above + n / 2) >> n.trailing_zeros(),
        (false, false) => 1 << (e.bit_depth - 1),
    })
}

/// [`predict`] for blocks of `N` samples.
#[inline(always)]
fn sized<T: Sample, const N: usize>(plane: &mut Plane<T>, at: [usize; 2], mode: u8, e: &Edges) {
    let s = around::<T, N>(plane, at, e);
    let rows = plane.rows_mut(at[0], at[1]).take(N);
    let rows = rows.filter_map(|row| row.first_chunk_mut::<N>());
    match mode {
        V_PRED => rows.for_each(|row| *row = s.above[0]),
        H_PRED => rows.zip(s.left).for_each(|(row, left)| *row = [left; N]),
        TM_PRED => {
            let max = (1 << e.bit_depth) - 1;
            for (row, left) in rows.zip(s.left) {
                let up = left.get() as i16 - s.corner.get() as i16;
                for (to, above) in row.iter_mut().zip(s.above[0]) {
                    *to = T::of(i32::from((above.get() as i16 + up).clamp(0, max)));
                }
            }
        }
        D45_PRED | D135_PRED | D117_PRED | D153_PRED | D207_PRED | D63_PRED => {
            let r = directional(mode, &s);
            let two = matches!(mode, D63_PRED | D117_PRED);
            for (i, row) in rows.enumerate() {
                let (run, down) = if two { (i & 1, i / 2) } else { (0, i) };
                let run = r.runs.get(run).unwrap_or(&r.runs[0]);
                let from = (r.first + r.step * down as isize) as usize;
                let from = run.get(from..).and_then(|run| run.first_chunk::<N>());
                *row = from.unwrap_or(&[0; N]).map(|s| T::of(i32::from(s)));
            }
        }
        _ => {
            let value = average(&s, e);
            rows.for_each(|row| *row = [value; N]);
        }
    }
}

/// Predicts the transform block of `size` samples at `at` of `plane` with `mode`.
pub(crate) fn predict<T: Sample>(
    plane: &mut Plane<T>,
    at: [usize; 2],
    size: usize,
    mode: u8,
    e: &Edges,
) {
    match size {
        4 => sized::<T, 4>(plane, at, mode, e),
        8 => sized::<T, 8>(plane, at, mode, e),
        16 => sized::<T, 16>(plane, at, mode, e),
        _ => sized::<T, 32>(plane, at, mode, e),
    }
}

#[cfg(test)]
mod tests;
