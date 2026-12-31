//! The 1D inverse transforms on several rows or columns at once: the steps of `transform`
//! with every value of the working array held [`LANES`] times, one for each row or column,
//! so the compiler turns each step into vector instructions.
//!
//! The values are 32 bits wide where the single transform's are 64. That gives the same
//! results wherever the single transform reports no value out of range, and reports a value
//! out of range wherever it does: every value a step reads is at most `r` bits, `r` at most
//! 18, until the first that isn't (the inputs are clamped to `r` bits, `H` clamps what it
//! stores, and `B` and the ADST4 check what they store), so up to and including that first
//! one no product or sum leaves 32 bits (`B`: two products of 17 bits and 13, under 2^30
//! each; the ADST4: sums of at most four products under 2^30 that are checked against 30
//! bits before a fifth is added). After it the values may wrap, and the result is thrown
//! away, as the single transform's is.

pub(crate) mod fused;
mod narrow;

use self::narrow::Narrow;
use super::{Steps, cos128, iadst_steps, idct_steps, inverse_2d_single, round2, sin128};
use crate::tables::{TRANSFORM_ROW_SHIFT, tx_type};

/// How many rows or columns go through the transform at once.
const LANES: usize = 4;

/// One value of the working array for each lane.
type Lane = [i32; LANES];

/// The working array `T` of [`LANES`] rows or columns, each value held to `r` bits.
struct Wide {
    /// `T[ i ]` of each lane.
    pub(super) t: [Lane; 32],
    /// The bits a value may take.
    r: u32,
    /// Not zero in the lanes where a value broke the range 7.13.2 requires.
    bad: [u32; LANES],
}

/// What isn't zero if `v` is not representable by a signed integer of `bits` bits.
fn outside(v: i32, bits: u32) -> u32 {
    (v as u32).wrapping_add(1 << (bits - 1)) >> bits
}

impl Wide {
    /// An array of zeros whose values are held to `r` bits, 18 at most.
    pub(super) fn new(r: u32) -> Self {
        Self {
            t: [[0; LANES]; 32],
            r,
            bad: [0; LANES],
        }
    }

    /// The 1D inverse transform of every lane, `1 << n` points: ADST if `adst`, else DCT.
    /// Gives whether every value stayed in the range 7.13.2 requires.
    pub(super) fn inverse(&mut self, n: u32, adst: bool) -> bool {
        if adst {
            iadst_steps(self, n);
        } else {
            idct_steps(self, n);
        }
        self.bad.iter().all(|&b| b == 0)
    }

    /// `T[ a ]` and `T[ b ]` of every lane.
    fn pair(&self, a: usize, bb: usize) -> (Lane, Lane) {
        let at = |i: usize| self.t.get(i).copied().unwrap_or([0; LANES]);
        (at(a), at(bb))
    }

    /// Stores `x` as `T[ a ]` and `y` as `T[ b ]`.
    fn store(&mut self, a: usize, bb: usize, x: Lane, y: Lane) {
        if let Some(t) = self.t.get_mut(a) {
            *t = x;
        }
        if let Some(t) = self.t.get_mut(bb) {
            *t = y;
        }
    }
}

impl Steps for Wide {
    fn permute(&mut self, count: usize, from: impl Fn(usize) -> usize) {
        let copy = self.t;
        for (i, t) in self.t.iter_mut().enumerate().take(count) {
            *t = copy.get(from(i)).copied().unwrap_or([0; LANES]);
        }
    }

    fn b(&mut self, a: usize, bb: usize, angle: i32, flip: bool) {
        let (cos, sin) = (cos128(angle) as i32, sin128(angle) as i32);
        let (ta, tb) = self.pair(a, bb);
        let (mut x, mut y) = ([0; LANES], [0; LANES]);
        let r = self.r;
        let lanes = x.iter_mut().zip(&mut y).zip(ta.iter().zip(&tb));
        for (((x, y), (&ta, &tb)), bad) in lanes.zip(&mut self.bad) {
            let rotated = ta.wrapping_mul(cos).wrapping_sub(tb.wrapping_mul(sin));
            let other = ta.wrapping_mul(sin).wrapping_add(tb.wrapping_mul(cos));
            *x = rotated.wrapping_add(1 << 11) >> 12;
            *y = other.wrapping_add(1 << 11) >> 12;
            *bad |= outside(*x, r) | outside(*y, r);
        }
        if flip {
            self.store(a, bb, y, x);
        } else {
            self.store(a, bb, x, y);
        }
    }

    fn h(&mut self, a: usize, bb: usize, flip: bool) {
        let (a, bb) = if flip { (bb, a) } else { (a, bb) };
        let (ta, tb) = self.pair(a, bb);
        let (lo, hi) = (-(1i32 << (self.r - 1)), (1i32 << (self.r - 1)) - 1);
        let (mut x, mut y) = ([0; LANES], [0; LANES]);
        for ((x, y), (&ta, &tb)) in x.iter_mut().zip(&mut y).zip(ta.iter().zip(&tb)) {
            *x = ta.wrapping_add(tb).clamp(lo, hi);
            *y = ta.wrapping_sub(tb).clamp(lo, hi);
        }
        self.store(a, bb, x, y);
    }

    fn negate(&mut self, i: usize) {
        if let Some(t) = self.t.get_mut(i) {
            t.iter_mut().for_each(|v| *v = v.wrapping_neg());
        }
    }

    fn adst4(&mut self) {
        const SINPI_1_9: i32 = 1321;
        const SINPI_2_9: i32 = 2482;
        const SINPI_3_9: i32 = 3344;
        const SINPI_4_9: i32 = 3803;
        let r = self.r;
        let [t0, t1, t2, t3, ..] = self.t;
        let mut out = [[0; LANES]; 4];
        for (l, bad) in self.bad.iter_mut().enumerate() {
            let at = |t: &Lane| t.get(l).copied().unwrap_or(0);
            let (t0, t1, t2, t3) = (at(&t0), at(&t1), at(&t2), at(&t3));
            let mul = i32::wrapping_mul;
            let (add, sub) = (i32::wrapping_add, i32::wrapping_sub);
            // Every value stored in `s` and `x`, in the order the process stores them.
            let s0 = mul(SINPI_1_9, t0);
            let s1 = mul(SINPI_2_9, t0);
            let s2 = mul(SINPI_3_9, t1);
            let s3 = mul(SINPI_4_9, t2);
            let s4 = mul(SINPI_1_9, t2);
            let s5 = mul(SINPI_2_9, t3);
            let s6 = mul(SINPI_4_9, t3);
            let a7 = sub(t0, t2);
            let b7 = add(a7, t3);
            let s0b = add(s0, s3);
            let s1b = sub(s1, s4);
            let s3b = s2;
            let s2b = mul(SINPI_3_9, b7);
            let s0c = add(s0b, s5);
            let s1c = sub(s1b, s6);
            let x0 = add(s0c, s3b);
            let x1 = add(s1c, s3b);
            let x2 = s2b;
            let x3a = add(s0c, s1c);
            let x3 = sub(x3a, s3b);
            let stored = [
                s0, s1, s2, s3, s4, s5, s6, s0b, s1b, s3b, s2b, s0c, s1c, x0, x1, x2, x3a, x3,
            ];
            *bad |= outside(a7, r + 1) | outside(b7, r);
            *bad |= stored.iter().fold(0, |b, &v| b | outside(v, r + 12));
            let rounded = [x0, x1, x2, x3].map(|x| add(x, 1 << 11) >> 12);
            for (o, v) in out.iter_mut().zip(rounded) {
                if let Some(o) = o.get_mut(l) {
                    *o = v;
                }
            }
        }
        for (t, o) in self.t.iter_mut().zip(out) {
            *t = o;
        }
    }
}

/// The 2D inverse transform of 7.13.3 for the square transform `4 << tx` wide (`tx` 0 to 3,
/// `TX_4X4` to `TX_32X32`) of type `kind`, not lossless: `dequant` holds the coefficients by
/// rows (`Dequant[ i ][ j ]` at `i * w + j`), and `residual` gets the result the same way.
/// Gives whether every value stayed in the ranges 7.13.2 requires: coefficients that break
/// them make a stream that isn't conformant, which decoders may reconstruct differently, so
/// an encoder must not send them; `residual` is then of no use.
///
/// Rows, then columns, go through the 1D transform [`LANES`] at a time, or
/// [`narrow::LANES`] where their values have 16 bits; rows of zeros, which give zeros, are left out. Coefficients beyond the bits 7.12.3 clamps them
/// to, which the lanes don't hold, go through [`inverse_2d_single`].
#[cfg(any(test, feature = "twins"))]
#[must_use]
pub(crate) fn inverse_2d(
    dequant: &[i32],
    tx: usize,
    kind: u8,
    bit_depth: u8,
    residual: &mut [i32],
) -> bool {
    inverse_2d_first(dequant, (tx, 4 << tx), kind, bit_depth, residual)
}

/// [`inverse_2d`] of coefficients that are zero past their first `rows` rows: only those
/// are read, and the rows after them up to a multiple of 8, which must hold zeros.
#[must_use]
pub(crate) fn inverse_2d_first(
    dequant: &[i32],
    (tx, rows): (usize, usize),
    kind: u8,
    bit_depth: u8,
    residual: &mut [i32],
) -> bool {
    let n = tx as u32 + 2;
    let w = 1usize << n;
    let row_shift = u32::from(TRANSFORM_ROW_SHIFT.get(tx).copied().unwrap_or(0));
    let row_clamp = u32::from(bit_depth) + 8;
    let col_clamp = (u32::from(bit_depth) + 6).max(16);
    let limit = 1i32 << (row_clamp - 1);
    let clamped = |&d: &i32| (-limit..limit).contains(&d);
    // Whole bands of rows, whichever way they go through.
    let used = rows.next_multiple_of(narrow::LANES).min(w) * w;
    let read = dequant.get(..used).unwrap_or(dequant);
    if dequant.len() < w * w || residual.len() < w * w || !read.iter().all(clamped) {
        return inverse_2d_single(dequant, tx, kind, bit_depth, residual);
    }
    let column_adst = matches!(kind, tx_type::ADST_DCT | tx_type::ADST_ADST);
    let row_adst = matches!(kind, tx_type::DCT_ADST | tx_type::ADST_ADST);
    let (lo, hi) = (-(1i32 << (col_clamp - 1)), (1i32 << (col_clamp - 1)) - 1);
    // Eight at a time in 16 bits where the pass is held to those, four in 32 otherwise.
    let eight = |clamp: u32| clamp == 16 && w >= narrow::LANES;
    let mut ok = true;
    let band = w * if eight(row_clamp) {
        narrow::LANES
    } else {
        LANES
    };
    let bands = dequant.chunks(band).zip(residual.chunks_mut(band));
    for (i, (input, output)) in bands.take(w * w / band).enumerate() {
        if i * band >= used || input.iter().all(|&d| d == 0) {
            output.fill(0);
            continue;
        }
        let rounded = |v: i32| round2(v, row_shift).clamp(lo, hi);
        ok &= if eight(row_clamp) {
            narrow_rows(input, output, (n, row_adst), rounded)
        } else {
            wide_rows(input, output, (n, row_adst, row_clamp), rounded)
        };
    }
    if eight(col_clamp) {
        for j in (0..w).step_by(narrow::LANES) {
            ok &= narrow_columns(residual, j, (n, column_adst));
        }
    } else {
        for j in (0..w).step_by(LANES) {
            ok &= wide_columns(residual, j, (n, column_adst, col_clamp));
        }
    }
    ok
}

/// The 1D transform (`n` and whether it is the ADST) of the [`LANES`] rows of `input`, held
/// to the bits given, into `output` through `rounded`; and whether every value stayed in range.
fn wide_rows(
    input: &[i32],
    output: &mut [i32],
    (n, adst, bits): (u32, bool, u32),
    rounded: impl Fn(i32) -> i32,
) -> bool {
    let w = 1usize << n;
    let mut wide = Wide::new(bits);
    for (l, row) in input.chunks(w).enumerate() {
        for (t, &d) in wide.t.iter_mut().zip(row) {
            t.get_mut(l).into_iter().for_each(|t| *t = d);
        }
    }
    let ok = wide.inverse(n, adst);
    for (l, row) in output.chunks_mut(w).enumerate() {
        for (o, t) in row.iter_mut().zip(&wide.t) {
            *o = rounded(t.get(l).copied().unwrap_or(0));
        }
    }
    ok
}

/// [`wide_rows`] of the [`narrow::LANES`] rows of `input`, of values of 16 bits.
fn narrow_rows(
    input: &[i32],
    output: &mut [i32],
    (n, adst): (u32, bool),
    rounded: impl Fn(i32) -> i32,
) -> bool {
    let w = 1usize << n;
    let mut wide = Narrow::new();
    for (l, row) in input.chunks(w).enumerate() {
        for (t, &d) in wide.t.iter_mut().zip(row) {
            t.get_mut(l).into_iter().for_each(|t| *t = d as i16);
        }
    }
    let ok = wide.inverse(n, adst);
    for (x, t) in wide.rows().take(w).enumerate() {
        let t = t.map(&rounded);
        for (row, v) in output.chunks_mut(w).zip(t) {
            row.get_mut(x).into_iter().for_each(|o| *o = v);
        }
    }
    ok
}

/// The 1D transform of the [`LANES`] columns of `residual` from column `j`, and 7.13.3's last
/// rounding, in place; and whether every value stayed in range.
fn wide_columns(residual: &mut [i32], j: usize, (n, adst, bits): (u32, bool, u32)) -> bool {
    let w = 1usize << n;
    let mut wide = Wide::new(bits);
    for (t, row) in wide.t.iter_mut().zip(residual.chunks(w)) {
        if let Some(src) = row.get(j..j + LANES) {
            t.copy_from_slice(src);
        }
    }
    let ok = wide.inverse(n, adst);
    for (t, row) in wide.t.iter().zip(residual.chunks_mut(w)) {
        for (o, &v) in row.iter_mut().skip(j).zip(t) {
            *o = round2(v, 4);
        }
    }
    ok
}

/// [`wide_columns`] of [`narrow::LANES`] columns of values of 16 bits.
fn narrow_columns(residual: &mut [i32], j: usize, (n, adst): (u32, bool)) -> bool {
    let w = 1usize << n;
    let mut wide = Narrow::new();
    // Eight values of a known place a row, which the compiler narrows and widens together.
    let eight = |row: &[i32]| {
        row.get(j..)
            .and_then(|row| row.first_chunk::<{ narrow::LANES }>().copied())
    };
    for (t, row) in wide.t.iter_mut().zip(residual.chunks(w)) {
        if let Some(from) = eight(row) {
            *t = from.map(|v| v as i16);
        }
    }
    let ok = wide.inverse(n, adst);
    for (t, row) in wide.rows().zip(residual.chunks_mut(w)) {
        let into = row
            .get_mut(j..)
            .and_then(|row| row.first_chunk_mut::<{ narrow::LANES }>());
        if let Some(into) = into {
            *into = t.map(|v| round2(v, 4));
        }
    }
    ok
}

#[cfg(test)]
mod tests;
