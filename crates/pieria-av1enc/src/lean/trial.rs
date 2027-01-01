//! One transform block coded: its levels from its samples and its prediction, its
//! reconstruction as the decoder makes it, and what it costs; `crate::search`'s trial
//! with the DCT, in buffers kept from one block to the next.

use super::sample::{Rows, Sample, most};
use crate::forward::{Differences, Quick, Steps};
use crate::quant::{Quantizer, estimate_bits};
use crate::tables::tx_type::DCT_DCT;
use crate::transform::lanes::fused::{Dequant, Turned, inverse_onto};
use crate::transform::{inverse_2d_alone, inverse_2d_first};

/// What every trial of a frame works with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tools<'a> {
    /// The forward DCT.
    pub(crate) quick: &'a Quick,
    /// The frame's quantizer for luma, and how its coefficients become levels.
    pub(crate) luma: (Quantizer, Steps),
    /// The same for chroma.
    pub(crate) chroma: (Quantizer, Steps),
    /// What a bit is worth in squared error.
    pub(crate) lambda: f64,
}

/// Room for a trial's working, kept from one to the next.
#[derive(Debug)]
pub(crate) struct Room {
    forward: crate::forward::Room,
    dequant: Vec<i32>,
    inverse: Vec<i32>,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            forward: Default::default(),
            dequant: vec![0; 32 * 32],
            inverse: vec![0; 32 * 32],
        }
    }
}

/// What a trial made of a block.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tried {
    /// Its squared error and the multiplier times a guess at its bits.
    pub(crate) cost: f64,
    /// The end of the block: 0 if it has no level.
    pub(crate) end: usize,
    /// How many rows of levels were written, from the first.
    pub(crate) rows: usize,
}

/// A block's samples where they lie in the picture, and its prediction by rows.
struct Block<'a, T> {
    source: Rows<'a, T>,
    pred: &'a [T],
}

impl<T: Sample> Differences for Block<'_, T> {
    fn fill<const N: usize>(&self, rows: &mut [[f32; N]]) -> bool {
        let (source, stride) = self.source;
        let (pred, []) = self.pred.as_chunks::<N>() else {
            return false;
        };
        let held = (N - 1) * stride + N <= source.len();
        if pred.len() != N || rows.len() != N || !held {
            return false;
        }
        let samples = source.chunks(stride).zip(pred);
        for (row, (s, p)) in rows.iter_mut().zip(samples) {
            for ((v, &s), &p) in row.iter_mut().zip(s).zip(p) {
                *v = (Into::<i32>::into(s) - Into::<i32>::into(p)) as f32;
            }
        }
        true
    }
}

/// The squared error of the block `recon`, `w` wide by rows, against `source`, over its
/// first `shown.0` columns and `shown.1` rows.
#[inline(always)]
pub(crate) fn error<T: Sample>(
    recon: &[T],
    w: usize,
    source: Rows<'_, T>,
    shown: (usize, usize),
) -> u64 {
    let rows = recon.chunks(w.max(1)).zip(source.0.chunks(source.1.max(1)));
    let mut total = 0u64;
    for (a, b) in rows.take(shown.1) {
        let (a, b) = (a.get(..shown.0).unwrap_or(a), b.get(..shown.0).unwrap_or(b));
        total += u64::from(T::squares(a, b));
    }
    total
}

/// The reconstruction of the transform block `4 << tx` wide predicted as `pred` whose
/// levels are `levels`, ending at `end` and all zero past their first `rows` rows, the
/// last block the room's forward transform made, into `recon`; false, with `recon` of no
/// use, if the inverse transform leaves the ranges 7.13.2 requires.
#[inline(always)]
fn inverse<T: Sample>(
    quantizer: &Quantizer,
    (tx, end, rows): (usize, usize, usize),
    (levels, pred): (&[i32], &[T]),
    recon: &mut [T],
    room: &mut Room,
) -> bool {
    let w = 4usize << tx;
    let n = w * w;
    let (dc, ac) = (quantizer.dc(), quantizer.ac());
    if end > 1 && tx > 0 {
        let turned = Turned {
            levels: room.forward.turned(),
            held: rows,
        };
        return inverse_onto(turned, tx, Dequant { dc, ac }, pred, recon);
    }
    let dequant = room.dequant.get_mut(..n).unwrap_or(&mut []);
    let inverse = room.inverse.get_mut(..n).unwrap_or(&mut []);
    let inverted = match (end, levels.first()) {
        // A block of one level, the first, takes two transforms of one row.
        (1, Some(&first)) => {
            let first = Dequant::of(first, dc, u32::from(tx >= 3));
            inverse_2d_alone(first, tx, T::DEPTH, inverse)
        }
        _ => {
            // Only the rows that hold levels are read, in eights.
            let used = (rows.next_multiple_of(8) * w).min(n);
            if let (Some(some), Some(into)) = (levels.get(..used), dequant.get_mut(..used)) {
                quantizer.dequantize(some, tx, into);
            }
            inverse_2d_first(dequant, (tx, rows), DCT_DCT, T::DEPTH, inverse)
        }
    };
    let max = i32::from(most::<T>());
    for ((r, &p), d) in recon.iter_mut().zip(pred).zip(&*inverse) {
        *r = T::of((Into::<i32>::into(p) + d).clamp(0, max) as u16);
    }
    inverted
}

/// Codes the transform block of `plane`, `4 << tx` wide, whose samples are `source` and whose
/// prediction is `pred`, of which `shown` columns and rows lie in the frame: its levels
/// into `levels`, which must hold zeros, and its reconstruction into `recon`, both by rows.
pub(crate) fn trial<T: Sample>(
    tools: &Tools<'_>,
    block: (Rows<'_, T>, &[T]),
    what: (usize, usize, (usize, usize)),
    made: (&mut [i32], &mut [T]),
    room: &mut Room,
) -> Tried {
    crate::simd::wider(
        #[inline(always)]
        || trial_plain(tools, block, what, made, room),
    )
}

/// [`trial`], to be compiled for the instructions of its caller.
#[inline(always)]
fn trial_plain<T: Sample>(
    tools: &Tools<'_>,
    (source, pred): (Rows<'_, T>, &[T]),
    (plane, tx, shown): (usize, usize, (usize, usize)),
    (levels, recon): (&mut [i32], &mut [T]),
    room: &mut Room,
) -> Tried {
    let w = 4usize << tx;
    let block = Block { source, pred };
    let (quantizer, steps) = match plane {
        0 => &tools.luma,
        _ => &tools.chroma,
    };
    let made = (tools.quick).levels_of(&block, tx, steps, levels, &mut room.forward);
    let (mut end, rows) = (made.end, made.rows);
    if end > 0 && !inverse(quantizer, (tx, end, rows), (levels, pred), recon, room) {
        // Coefficients whose inverse transform leaves the ranges 7.13.2 requires aren't
        // sent: the block is coded without them, as its prediction.
        levels.fill(0);
        end = 0;
    }
    if end == 0 {
        recon.copy_from_slice(pred.get(..recon.len()).unwrap_or(&[]));
    }
    let distortion = error(recon, w, source, shown) as f64;
    Tried {
        cost: distortion + tools.lambda * estimate_bits(levels, tx, end),
        end,
        rows,
    }
}
