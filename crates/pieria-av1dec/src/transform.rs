//! The inverse transforms (7.13): the two-dimensional process over a block of dequantized
//! coefficients, and the residual it gives added to the prediction. The one-dimensional
//! transforms run on several rows or columns at once (`steps.rs`, `lanes.rs`), and leave out
//! what is zero.

use pieria_av1_tables::TRANSFORM_ROW_SHIFT;

use crate::consts::{tx_height_log2, tx_width_log2, txtype as t};
use crate::plane::{Plane, Sample};
use crate::recon::Dequant;
use crate::tape::Levels;
use crate::util::{at, clip1, idx};

pub(crate) mod lanes;
#[cfg(test)]
mod reference;
pub(crate) mod steps;

use crate::simd::transform::{self as simd, Job};
use steps::{Held, Kind, Lanes};

/// How many coefficients a block has at most each way: those past the first 32 are zero.
pub(crate) const COEF_SIDE: usize = 32;

/// A block's coefficients, dequantized, and what is known of them.
#[derive(Debug, Clone)]
pub(crate) struct Coefs {
    /// `Dequant[ i ][ j ]` at `j * COEF_SIDE + i`: a column after another, so that the values
    /// several rows have in one place of the working array lie together.
    values: Vec<i32>,
    /// Every row and column from these on is zero.
    rows: usize,
    cols: usize,
    /// The sum of the coefficients' magnitudes.
    sum: u32,
}

impl Coefs {
    pub(crate) fn new() -> Self {
        Self {
            values: vec![0; COEF_SIDE * COEF_SIDE],
            rows: 0,
            cols: 0,
            sum: 0,
        }
    }

    /// Sets the coefficient at (`row`, `col`), which was zero.
    #[cfg(any(test, feature = "twins"))]
    pub(crate) fn set(&mut self, row: usize, col: usize, value: i32) {
        if let Some(v) = self.values.get_mut(col * COEF_SIDE + row) {
            *v = value;
        }
        self.rows = self.rows.max(row + 1);
        self.cols = self.cols.max(col + 1);
        self.sum = self.sum.saturating_add(value.unsigned_abs());
    }

    /// Sets the coefficients `words` of a tape says (`tape.rs`), all of which were zero.
    pub(crate) fn load(&mut self, words: &[u32]) {
        let (mut row, mut col, mut sum) = (0, 0, 0u32);
        for &word in words {
            let place = word as usize & (COEF_SIDE * COEF_SIDE - 1);
            let value = word as i32 >> 10;
            if let Some(v) = self.values.get_mut(place) {
                *v = value;
            }
            row = row.max(place % COEF_SIDE);
            col = col.max(place / COEF_SIDE);
            // At most 1,024 coefficients of 20 bits.
            sum = sum.wrapping_add(value.unsigned_abs());
        }
        (self.rows, self.cols, self.sum) = (row + 1, col + 1, sum);
    }

    /// Sets the coefficients `levels` gives with `dequant`, all of which were zero.
    pub(crate) fn load_levels(&mut self, levels: &Levels<'_>, dequant: &Dequant<'_>) {
        let (mut row, mut col, mut sum) = (0, 0, 0u32);
        if let (Some((level, negative)), Some(v)) = (levels.first, self.values.first_mut()) {
            *v = dequant.coef(0, level, negative);
            sum = v.unsigned_abs();
        }
        for (place, level, negative) in levels.iter() {
            let value = dequant.coef(place, level, negative);
            if let Some(v) = self.values.get_mut(place) {
                *v = value;
            }
            row = row.max(place % COEF_SIDE);
            col = col.max(place / COEF_SIDE);
            sum = sum.wrapping_add(value.unsigned_abs());
        }
        (self.rows, self.cols, self.sum) = (row + 1, col + 1, sum);
    }

    /// Sets every coefficient to zero.
    fn clear(&mut self) {
        let cols = self.values.as_chunks_mut::<COEF_SIDE>().0;
        for col in cols.iter_mut().take(self.cols) {
            col.iter_mut().take(self.rows).for_each(|v| *v = 0);
        }
        (self.rows, self.cols, self.sum) = (0, 0, 0);
    }
}

/// What the two-dimensional inverse transform is run with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Transform {
    pub(crate) tx_size: usize,
    pub(crate) tx_type: usize,
    pub(crate) lossless: bool,
    pub(crate) bit_depth: u32,
}

/// Whether there are transforms of `tx_type` in both passes of a block of `tx_size`: 64
/// points have the DCT alone, 32 the identity too.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn exists(tx_size: usize, tx_type: usize) -> bool {
    let largest = tx_width_log2(tx_size).max(tx_height_log2(tx_size));
    kinds(tx_type).into_iter().all(|kind| match kind {
        Kind::Dct => true,
        Kind::Adst => largest <= 4,
        Kind::Identity => largest <= 5,
    })
}

/// The transforms of the row pass and of the column pass for `tx_type`.
fn kinds(tx_type: usize) -> [Kind; 2] {
    let row = match tx_type {
        t::DCT_DCT | t::ADST_DCT | t::FLIPADST_DCT | t::H_DCT => Kind::Dct,
        t::IDTX | t::V_DCT | t::V_ADST | t::V_FLIPADST => Kind::Identity,
        _ => Kind::Adst,
    };
    let col = match tx_type {
        t::DCT_DCT | t::DCT_ADST | t::DCT_FLIPADST | t::V_DCT => Kind::Dct,
        t::IDTX | t::H_DCT | t::H_ADST | t::H_FLIPADST => Kind::Identity,
        _ => Kind::Adst,
    };
    [row, col]
}

/// Whether the residual is turned upside down, and whether it is turned left to right.
fn flips(tx_type: usize) -> (bool, bool) {
    let up_down = matches!(
        tx_type,
        t::FLIPADST_DCT | t::FLIPADST_ADST | t::V_FLIPADST | t::FLIPADST_FLIPADST
    );
    let left_right = matches!(
        tx_type,
        t::DCT_FLIPADST | t::ADST_FLIPADST | t::H_FLIPADST | t::FLIPADST_FLIPADST
    );
    (up_down, left_right)
}

/// A block's two passes.
struct Passes {
    log2_w: u32,
    log2_h: u32,
    kinds: [Kind; 2],
    /// The shift after the row pass.
    row_shift: u32,
    /// Whether one side is twice the other: the coefficients are scaled first.
    rectangular: bool,
    bit_depth: u32,
    /// The residual turned upside down, and left to right.
    flips: (bool, bool),
}

/// The largest a value of the working array gets for each unit of its inputs' magnitudes,
/// in sixteenths, and what rounding may add to it: true of every step of every size, as the
/// tests work out.
fn gain(kind: Kind, n: u32) -> u32 {
    match (kind, n) {
        (Kind::Identity, 3) => 32,
        (Kind::Identity, 4) => 46,
        (Kind::Identity, 5) => 64,
        _ => 23,
    }
}
const ROUNDING: u32 = 64;

/// Both passes of a block, the residual added to the block of `to` at `place`. `mids` holds
/// the values between them, a row after another.
struct Run<'a, T: Sample> {
    passes: Passes,
    coefs: &'a Coefs,
    to: &'a mut Plane<T>,
    place: [usize; 2],
    mids: &'a mut [i16],
}

impl<T: Sample> Job for Run<'_, T> {
    #[inline(always)]
    fn run<V: Lanes>(self, has: V::Has) {
        self.passes
            .run::<V, T>(has, self.coefs, self.to, self.place, self.mids);
    }
}

impl Passes {
    /// Those of a block that isn't lossless.
    fn of(tr: &Transform) -> Self {
        let (log2_w, log2_h) = (tx_width_log2(tr.tx_size), tx_height_log2(tr.tx_size));
        Self {
            log2_w: log2_w as u32,
            log2_h: log2_h as u32,
            kinds: kinds(tr.tx_type),
            row_shift: idx(&TRANSFORM_ROW_SHIFT, tr.tx_size) as u32,
            rectangular: log2_w.abs_diff(log2_h) == 1,
            bit_depth: tr.bit_depth,
            flips: flips(tr.tx_type),
        }
    }

    /// Whether no value of either pass can leave 16 bits, for coefficients whose magnitudes
    /// sum to `sum`, in `rows` rows.
    fn is_narrow(&self, sum: u32, rows: usize) -> bool {
        const LIMIT: u32 = 32_000;
        let [row, col] = self.kinds;
        if sum > LIMIT {
            return false;
        }
        let first = sum * gain(row, self.log2_w) / 16 + ROUNDING;
        // A column's inputs sum to no more than the rows' largest values do.
        let between = (first >> self.row_shift) + rows as u32 * ((ROUNDING >> self.row_shift) + 1);
        let second = between * gain(col, self.log2_h) / 16 + ROUNDING;
        first <= LIMIT && second <= LIMIT
    }

    /// [`Run`] on lanes of type `V`.
    #[inline(always)]
    fn run<V: Lanes, T: Sample>(
        &self,
        has: V::Has,
        coefs: &Coefs,
        to: &mut Plane<T>,
        [x, y]: [usize; 2],
        mids: &mut [i16],
    ) {
        let (w, h) = (1usize << self.log2_w, 1usize << self.log2_h);
        let [row_kind, col_kind] = self.kinds;
        let (up_down, left_right) = self.flips;
        let zero = V::from_mids(has, &[]);
        let mut t = [zero; 64];
        let held = Held::to(self.bit_depth + 8);
        for first in (0..coefs.rows).step_by(V::COUNT) {
            // The coefficients there are, a column after another, and none after them.
            let (some, none) = t.split_at_mut(coefs.cols.min(w));
            let columns = coefs.values.as_chunks::<COEF_SIDE>().0;
            for (t, column) in some.iter_mut().zip(columns) {
                *t = V::from_coefs(has, column.get(first..).unwrap_or_default());
                if self.rectangular {
                    *t = t.scaled(2896);
                }
            }
            none.iter_mut().take(w).for_each(|t| *t = zero);
            V::inverse(row_kind, self.log2_w, coefs.cols, &mut t, held);
            let mids = mids.get_mut(first * w..w * h.min(COEF_SIDE));
            let t = t.get(..w).unwrap_or_default();
            V::put_mids(t, left_right, self.row_shift, mids.unwrap_or_default(), w);
        }
        let held = Held::to((self.bit_depth + 6).max(16));
        let max = (1u16 << self.bit_depth) - 1;
        for j in (0..w).step_by(V::COUNT) {
            let (some, none) = t.split_at_mut(coefs.rows.min(h));
            for (t, row) in some.iter_mut().zip(mids.chunks_exact(w)) {
                *t = V::from_mids(has, row.get(j..).unwrap_or_default());
            }
            none.iter_mut().take(h).for_each(|t| *t = zero);
            V::inverse(col_kind, self.log2_h, coefs.rows, &mut t, held);
            // The rows the plane holds of the block, in order, each found from the one before
            // it: asked for one by one, each was looked up in the plane again.
            let rows = to.rows_mut(x + j, y, V::COUNT.min(w - j), h);
            let t = t.get(..h).unwrap_or_default();
            if up_down {
                rows.zip(t.iter().rev())
                    .for_each(|(row, t)| t.add_to(row, max));
            } else {
                rows.zip(t).for_each(|(row, t)| t.add_to(row, max));
            }
        }
    }

    /// The residual of a block with a DC coefficient alone, both of whose passes are DCTs:
    /// every sample's is the same.
    fn flat(&self, dc: i32) -> i32 {
        let round12 = |v: i32| (v + (1 << 11)) >> 12;
        let half = (1 << self.row_shift) >> 1;
        let dc = if self.rectangular {
            round12(dc * 2896)
        } else {
            dc
        };
        let row = (round12(dc * 2896) + half) >> self.row_shift;
        let row = row.clamp(i32::from(i16::MIN), i32::from(i16::MAX));
        (round12(row * 2896) + 8) >> 4
    }
}

/// The inverse Walsh-Hadamard transform process of lossless blocks.
fn wht([a, c, d, b]: [i32; 4], shift: u32) -> [i32; 4] {
    let (a, c, d, b) = (a >> shift, c >> shift, d >> shift, b >> shift);
    let a = a.wrapping_add(c);
    let d = d.wrapping_sub(b);
    let e = a.wrapping_sub(d) >> 1;
    let b = e.wrapping_sub(b);
    let c = e.wrapping_sub(c);
    [a.wrapping_sub(b), b, c, d.wrapping_add(c)]
}

/// Both passes of a lossless block, 4 samples each way.
fn lossless<T: Sample>(coefs: &Coefs, to: &mut Plane<T>, [x, y]: [usize; 2], bit_depth: u32) {
    let mut rows = [[0i32; 4]; 4];
    for (i, row) in rows.iter_mut().enumerate() {
        let from = [0, 1, 2, 3].map(|j| at(&coefs.values, j * COEF_SIDE + i));
        *row = wht(from, 2).map(|v| v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)));
    }
    for j in 0..4 {
        let col = wht(rows.map(|row| at(&row, j)), 0);
        for (i, v) in col.into_iter().enumerate() {
            for sample in to.row_mut(x + j, y + i, 1) {
                let sum = Into::<i32>::into(*sample).saturating_add(v);
                *sample = T::new(clip1(sum, bit_depth).into());
            }
        }
    }
}

/// The 2D inverse transform process (7.13.3) and the end of the reconstruct process
/// (7.12.3): the residual of `coefs` is added to the block of `to` at `place`, and `coefs`
/// are set to zero. `mids` has room for 32 rows of 64 values.
pub(crate) fn add_inverse<T: Sample>(
    tr: &Transform,
    coefs: &mut Coefs,
    to: &mut Plane<T>,
    place: [usize; 2],
    mids: &mut [i16],
) {
    #[cfg(test)]
    let expected = reference::added(tr, coefs, to, place);
    if tr.lossless {
        lossless(coefs, to, place, tr.bit_depth);
    } else {
        let passes = Passes::of(tr);
        if tr.tx_type == t::DCT_DCT && coefs.rows == 1 && coefs.cols == 1 {
            let v = passes.flat(at(&coefs.values, 0));
            for i in 0..1 << passes.log2_h {
                for sample in to.row_mut(place[0], place[1] + i, 1 << passes.log2_w) {
                    let sum = Into::<i32>::into(*sample) + v;
                    *sample = T::new(clip1(sum, tr.bit_depth).into());
                }
            }
        } else {
            let narrow = passes.is_narrow(coefs.sum, coefs.rows);
            let run = Run {
                passes,
                coefs,
                to,
                place,
                mids,
            };
            if narrow {
                simd::narrow(run);
            } else {
                simd::wide(run);
            }
        }
    }
    coefs.clear();
    #[cfg(test)]
    reference::check(tr, &expected, to, place);
}

/// Adds the residual of `coefs` to the block of `to` at its first sample, on lanes of 16 bits
/// if `narrow`: the picture the vector code leaves, and the one its twin does. None, if the
/// lanes are too narrow for the coefficients.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn with_twin<T: Sample>(
    tr: &Transform,
    coefs: &Coefs,
    to: &Plane<T>,
    narrow: bool,
) -> Option<[Plane<T>; 2]> {
    if narrow && !Passes::of(tr).is_narrow(coefs.sum, coefs.rows) {
        return None;
    }
    let mut both = [to.clone(), to.clone()];
    for (to, twin) in both.iter_mut().zip([false, true]) {
        let run = Run {
            passes: Passes::of(tr),
            coefs,
            to,
            place: [0, 0],
            mids: &mut vec![0; 32 * 64],
        };
        match (narrow, twin) {
            (true, false) => simd::narrow(run),
            (true, true) => run.run::<lanes::Narrow>(()),
            (false, false) => simd::wide(run),
            (false, true) => run.run::<lanes::Wide>(()),
        }
    }
    Some(both)
}

#[cfg(test)]
use reference::{Row, dct, inverse_2d};

#[cfg(test)]
mod lanes_tests;
#[cfg(test)]
mod tests;
