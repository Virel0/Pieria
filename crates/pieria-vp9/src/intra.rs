//! The intra prediction process (8.5.1).

use crate::picture::{Plane, Sample};
use crate::util::at;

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

/// The samples around a block: `above[ 1 + i ]` is `aboveRow[ i ]`, and `left[ i ]` is
/// `leftCol[ i ]`.
struct Around {
    above: [i32; 65],
    left: [i32; 32],
}

impl Around {
    /// `aboveRow[ i ]`, from -1.
    #[inline]
    fn a(&self, i: isize) -> i32 {
        at(&self.above, (i + 1) as usize)
    }

    /// `leftCol[ i ]`.
    #[inline]
    fn l(&self, i: usize) -> i32 {
        at(&self.left, i)
    }
}

/// `aboveRow` and `leftCol` for the block of `size` samples at (`x`, `y`).
fn around<T: Sample>(plane: &Plane<T>, [x, y]: [usize; 2], size: usize, e: &Edges) -> Around {
    let base = 1 << (e.bit_depth - 1);
    let mut around = Around {
        above: [base - 1; 65],
        left: [base + 1; 32],
    };
    if e.have_above {
        let wide = if e.not_on_right && size == 4 {
            2 * size
        } else {
            size
        };
        let row = plane.unfiltered(y - 1);
        let row = row.get(..=e.max_x).unwrap_or(row);
        let last = row.last().copied().unwrap_or_default();
        for (i, slot) in around.above.iter_mut().skip(1).take(wide).enumerate() {
            *slot = row.get(x + i).copied().unwrap_or(last).get();
        }
        let end = around.a(wide as isize - 1);
        for slot in around.above.iter_mut().skip(1 + wide).take(2 * size - wide) {
            *slot = end;
        }
        around.above[0] = if e.have_left {
            row.get(x - 1).copied().unwrap_or_default().get()
        } else {
            base + 1
        };
    }
    if e.have_left {
        for (i, slot) in around.left.iter_mut().take(size).enumerate() {
            *slot = plane.get(x - 1, (y + i).min(e.max_y)).get();
        }
    }
    around
}

/// Rounds an average of two or of four.
#[inline]
fn avg2(a: i32, b: i32) -> i32 {
    (a + b + 1) >> 1
}

#[inline]
fn avg3(a: i32, b: i32, c: i32) -> i32 {
    (a + 2 * b + c + 2) >> 2
}

/// The directional modes the specification gives as steps, some entries copied from others
/// (D207, D117, D135 and D153): `pred[ i ][ j ]`.
fn stepped(mode: u8, s: &Around, n: usize, pred: &mut [i32]) {
    let mut p = Grid { pred, n };
    let end = n as isize;
    match mode {
        D207_PRED => {
            for j in 0..n {
                p.set(n - 1, j, s.l(n - 1));
            }
            for i in 0..n - 1 {
                p.set(i, 0, avg2(s.l(i), s.l(i + 1)));
            }
            for i in 0..n - 2 {
                p.set(i, 1, avg3(s.l(i), s.l(i + 1), s.l(i + 2)));
            }
            p.set(n - 2, 1, avg3(s.l(n - 2), s.l(n - 1), s.l(n - 1)));
            for i in (0..n - 1).rev() {
                for j in 2..n {
                    p.set(i, j, p.get(i + 1, j - 2));
                }
            }
        }
        D117_PRED => {
            for j in 0..end {
                p.set(0, j as usize, avg2(s.a(j - 1), s.a(j)));
                p.set(1, j as usize, avg3(s.a(j - 2), s.a(j - 1), s.a(j)));
            }
            p.set(1, 0, avg3(s.l(0), s.a(-1), s.a(0)));
            p.set(2, 0, avg3(s.a(-1), s.l(0), s.l(1)));
            for i in 3..n {
                p.set(i, 0, avg3(s.l(i - 3), s.l(i - 2), s.l(i - 1)));
            }
            p.copy(2, 1, [2, 1]);
        }
        D135_PRED => {
            p.set(0, 0, avg3(s.l(0), s.a(-1), s.a(0)));
            for j in 1..end {
                p.set(0, j as usize, avg3(s.a(j - 2), s.a(j - 1), s.a(j)));
            }
            p.set(1, 0, avg3(s.a(-1), s.l(0), s.l(1)));
            for i in 2..n {
                p.set(i, 0, avg3(s.l(i - 2), s.l(i - 1), s.l(i)));
            }
            p.copy(1, 1, [1, 1]);
        }
        _ => {
            p.set(0, 0, avg2(s.l(0), s.a(-1)));
            for i in 1..n {
                p.set(i, 0, avg2(s.l(i - 1), s.l(i)));
            }
            p.set(0, 1, avg3(s.l(0), s.a(-1), s.a(0)));
            p.set(1, 1, avg3(s.a(-1), s.l(0), s.l(1)));
            for i in 2..n {
                p.set(i, 1, avg3(s.l(i - 2), s.l(i - 1), s.l(i)));
            }
            for j in 2..end {
                p.set(0, j as usize, avg3(s.a(j - 3), s.a(j - 2), s.a(j - 1)));
            }
            p.copy(1, 2, [1, 2]);
        }
    }
}

/// `pred`, `n` samples to a row.
struct Grid<'a> {
    pred: &'a mut [i32],
    n: usize,
}

impl Grid<'_> {
    fn get(&self, i: usize, j: usize) -> i32 {
        at(self.pred, i * self.n + j)
    }

    fn set(&mut self, i: usize, j: usize, v: i32) {
        if let Some(slot) = self.pred.get_mut(i * self.n + j) {
            *slot = v;
        }
    }

    /// Sets every entry from row `i0` and column `j0` on to the one `back[ 0 ]` rows up and
    /// `back[ 1 ]` columns left of it.
    fn copy(&mut self, i0: usize, j0: usize, back: [usize; 2]) {
        for i in i0..self.n {
            for j in j0..self.n {
                self.set(i, j, self.get(i - back[0], j - back[1]));
            }
        }
    }
}

/// `pred[ i ][ j ]` for the modes that read `aboveRow` alone or one value.
fn simple(mode: u8, s: &Around, size: usize, e: &Edges, pred: &mut [i32]) {
    let n = size;
    let log2 = size.trailing_zeros();
    let sum_left: i32 = (0..n).map(|k| s.l(k)).sum();
    let sum_above: i32 = (0..n as isize).map(|k| s.a(k)).sum();
    let dc = match (e.have_left, e.have_above) {
        (true, true) => (sum_left + sum_above + n as i32) >> (log2 + 1),
        (true, false) => (sum_left + (1 << (log2 - 1))) >> log2,
        (false, true) => (sum_above + (1 << (log2 - 1))) >> log2,
        (false, false) => 1 << (e.bit_depth - 1),
    };
    let max = (1 << e.bit_depth) - 1;
    for (i, row) in pred.chunks_exact_mut(n).take(n).enumerate() {
        for (j, slot) in row.iter_mut().enumerate() {
            let (ii, jj) = (i as isize, j as isize);
            *slot = match mode {
                V_PRED => s.a(jj),
                H_PRED => s.l(i),
                D45_PRED if i + j + 2 < 2 * n => {
                    avg3(s.a(ii + jj), s.a(ii + jj + 1), s.a(ii + jj + 2))
                }
                D45_PRED => s.a(2 * n as isize - 1),
                D63_PRED if i & 1 != 0 => {
                    let k = ii / 2 + jj;
                    avg3(s.a(k), s.a(k + 1), s.a(k + 2))
                }
                D63_PRED => avg2(s.a(ii / 2 + jj), s.a(ii / 2 + jj + 1)),
                TM_PRED => (s.a(jj) + s.l(i) - s.a(-1)).clamp(0, max),
                _ => dc,
            };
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
    let s = around(plane, at, size, e);
    let mut pred = [0i32; 32 * 32];
    let Some(pred) = pred.get_mut(..size * size) else {
        return;
    };
    match mode {
        D207_PRED | D117_PRED | D135_PRED | D153_PRED => stepped(mode, &s, size, pred),
        _ => simple(mode, &s, size, e, pred),
    }
    let rows = plane.rows_mut(at[0], at[1]);
    for (out, pred) in rows.zip(pred.chunks_exact(size)) {
        for (out, &p) in out.iter_mut().zip(pred) {
            *out = T::of(p);
        }
    }
}
