//! Inter prediction (7.11.3) from a plane with borders: `crate::inter`'s, sample for
//! sample, with every block read where it lies, as the borders hold what the clamp of
//! 7.11.3.3 gives past the frame's edges.

use super::planes::Plane;
use super::sample::{Sample, most};
use crate::frame::Mv;
use crate::inter::{SCALE_SUBPEL_BITS, start, taps_16};

/// The most rows a first pass makes: a block of 64, the seven more the second filter
/// reads, and the one more that vectors a quarter sample either side of another take.
const ROWS: usize = 64 + 8;

/// The rows of a first pass, kept from one prediction to the next.
#[derive(Debug)]
pub(crate) struct Passes {
    rows: Vec<i16>,
    column: Vec<i16>,
}

impl Default for Passes {
    fn default() -> Self {
        Self {
            rows: vec![0; 64 * ROWS],
            column: vec![0; 64 * ROWS],
        }
    }
}

/// Where a block's prediction starts in the reference and the filters' phases: column and
/// row, each the whole sample and the sixteenth.
fn place((plane, x, y): (usize, usize, usize), mv: Mv) -> ((i64, usize), (i64, usize)) {
    let sub = u32::from(plane > 0);
    let (sx, sy) = (start(x, mv[1], sub), start(y, mv[0], sub));
    let of = |s: i64| (s >> SCALE_SUBPEL_BITS, ((s >> 6) & 15) as usize);
    (of(sx), of(sy))
}

/// Predicts the `w` × `h` block of the plane numbered `at.0` at column `at.1` of row
/// `at.2` from `reference`, that plane of the frame before, moved by `mv`, into `out` by
/// rows.
pub(crate) fn predict<T: Sample>(
    reference: &Plane<T>,
    at: (usize, usize, usize),
    (w, h): (usize, usize),
    mv: Mv,
    out: &mut [T],
    passes: &mut Passes,
) {
    let ((ix, fx), (iy, fy)) = place(at, mv);
    if fx == 0 && fy == 0 {
        let rows = reference.from(ix, iy).chunks(reference.stride());
        for (line, row) in out.chunks_mut(w).take(h).zip(rows) {
            line.copy_from_slice(row.get(..line.len()).unwrap_or(&[]));
        }
        return;
    }
    let (rows, top) = if fy == 0 { (h, iy) } else { (h + 7, iy - 3) };
    first(reference, (ix, fx), (top, rows), w, &mut passes.rows);
    second(&passes.rows, (w, h), fy, out);
}

/// The first pass for a block `w` wide whose first column is `ix` and whose filter is that
/// of phase `fx`: `rows` rows of the reference from row `top`, filtered along the row.
fn first<T: Sample>(
    reference: &Plane<T>,
    (ix, fx): (i64, usize),
    (top, rows): (i64, usize),
    w: usize,
    out: &mut [i16],
) {
    let stride = reference.stride();
    if fx == 0 {
        // The filter is `{ 0, 0, 0, 128, 0, 0, 0, 0 }`: 16 times the sample.
        let from = reference.from(ix, top).chunks(stride);
        for (line, row) in out.chunks_mut(w).take(rows).zip(from) {
            for (d, &s) in line.iter_mut().zip(row) {
                *d = (Into::<u16>::into(s) << 4) as i16;
            }
        }
    } else {
        // EIGHTTAP, or its four-tap form (filter 4) for a side of 4 or less.
        let taps = taps_16(if w <= 4 { 4 } else { 0 }, fx);
        T::along((reference.from(ix - 3, top), stride), (w, rows), &taps, out);
    }
}

/// The second pass and the clip to the depth, into `out`: the `w` × `h` block filtered
/// down the columns with the filter of phase `fy` from `rows`, the first pass's from 3
/// above the block's first row, or from its first if `fy` is 0.
fn second<T: Sample>(rows: &[i16], (w, h): (usize, usize), fy: usize, out: &mut [T]) {
    if fy == 0 {
        let max = most::<T>() as i16;
        for (d, &v) in out.iter_mut().zip(rows).take(w * h) {
            *d = T::of((v.wrapping_add(8) >> 4).clamp(0, max) as u16);
        }
    } else {
        let taps = taps_16(if h <= 4 { 4 } else { 0 }, fy);
        T::down(rows, (w, h), &taps, out);
    }
}

/// One frame's part of a prediction from two frames (7.11.3.4 with `InterRound1` 7): the
/// `w` × `h` block at column `at.1` of row `at.2` of the plane numbered `at.0`, moved by
/// `mv` in `reference`, at sixteen times a sample's scale, into `out` by rows.
pub(crate) fn predict_wide<T: Sample>(
    reference: &Plane<T>,
    at: (usize, usize, usize),
    (w, h): (usize, usize),
    mv: Mv,
    out: &mut [i16],
    passes: &mut Passes,
) {
    let ((ix, fx), (iy, fy)) = place(at, mv);
    if fy == 0 {
        // The second filter is `{ 0, 0, 0, 128, 0, 0, 0, 0 }`, which its rounding undoes.
        first(reference, (ix, fx), (iy, h), w, out);
        return;
    }
    first(reference, (ix, fx), (iy - 3, h + 7), w, &mut passes.rows);
    let taps = taps_16(if h <= 4 { 4 } else { 0 }, fy).map(i32::from);
    for (r, line) in out.chunks_mut(w).take(h).enumerate() {
        let from = passes.rows.get(r * w..(r + 8) * w).unwrap_or(&[]);
        let mut sums = [0i32; 64];
        for (row, t) in from.chunks(w).zip(taps) {
            for (s, &v) in sums.iter_mut().zip(row) {
                *s += i32::from(v) * t;
            }
        }
        for (d, s) in line.iter_mut().zip(sums) {
            *d = ((s + 64) >> 7) as i16;
        }
    }
}

/// The mean of two frames' parts as [`predict_wide`] makes them, rounded and clipped to
/// the depth (7.11.3.1, `COMPOUND_AVERAGE`), into `out`.
pub(crate) fn average<T: Sample>(a: &[i16], b: &[i16], out: &mut [T]) {
    let max = i32::from(most::<T>());
    for (d, (&a, &b)) in out.iter_mut().zip(a.iter().zip(b)) {
        *d = T::of(((i32::from(a) + i32::from(b) + 16) >> 5).clamp(0, max) as u16);
    }
}

/// The first pass of a luma block's prediction, kept for vectors that differ in their row
/// component alone.
pub(crate) struct Column {
    /// The reference row the first of the pass's rows was made from.
    top: i64,
    /// The block's first row and its side.
    y: usize,
    n: usize,
}

impl Column {
    /// The first pass for the `n` × `n` luma block at `x`, `y` moved by vectors whose
    /// column component is `mv_column` and whose row components run from `rows.0` to
    /// `rows.1`, into the column of `passes`.
    pub(crate) fn new<T: Sample>(
        reference: &Plane<T>,
        (x, y, n): (usize, usize, usize),
        mv_column: i32,
        rows: (i32, i32),
        passes: &mut Passes,
    ) -> Self {
        let ((ix, fx), _) = place((0, x, y), [0, mv_column]);
        let first_row = start(y, rows.0, 0) >> SCALE_SUBPEL_BITS;
        let last = start(y, rows.1, 0) >> SCALE_SUBPEL_BITS;
        let top = first_row.min(last) - 3;
        let count = ((first_row.max(last) - top) as usize + n + 4).min(ROWS);
        first(reference, (ix, fx), (top, count), n, &mut passes.column);
        Self { top, y, n }
    }

    /// The block's prediction moved by the row component `mv_row`, which must lie in the
    /// range the pass was made for, into `out`: [`predict`]'s, sample for sample.
    pub(crate) fn predict<T: Sample>(&self, mv_row: i32, passes: &Passes, out: &mut [T]) {
        let sy = start(self.y, mv_row, 0);
        let (iy, fy) = (sy >> SCALE_SUBPEL_BITS, ((sy >> 6) & 15) as usize);
        let from = if fy == 0 { iy } else { iy - 3 };
        let skip = usize::try_from(from - self.top).unwrap_or(0) * self.n;
        let rows = passes.column.get(skip..).unwrap_or(&[]);
        second(rows, (self.n, self.n), fy, out);
    }
}
