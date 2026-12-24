//! The self guided filter (7.17.2 and 7.17.3): each sample blended with two means of those
//! around it, taken over boxes of 5 and of 3 samples a side, by how much the samples of each
//! box vary.
//!
//! The specification sums each box anew; here the samples of a box's rows are summed down
//! each column once, and across them for each box.

use pieria_av1_tables::SGR_PARAMS;

use super::{BLOCK, LrUnit, REACH, STRIDE, Work};
use crate::plane::Sample;
use crate::util::{at, round2};

/// `SGRPROJ_RST_BITS` and the constants beside it.
pub(super) const RST_BITS: u32 = 4;
pub(super) const PRJ_BITS: u32 = 7;
pub(super) const MTABLE_BITS: u32 = 20;
pub(super) const RECIP_BITS: u32 = 12;
pub(super) const SGR_BITS: u32 = 8;

/// A row of boxes: one for each sample of a block's row, and one either side.
const BOXES: usize = BLOCK + 2;

/// The boxes of one row: `A` and `B` of the box filter process.
#[derive(Debug, Clone, Copy)]
struct Boxes {
    a: [i32; BOXES],
    b: [i32; BOXES],
}

const NO_BOXES: Boxes = Boxes {
    a: [0; BOXES],
    b: [0; BOXES],
};

/// What the filter works in.
#[derive(Debug)]
pub(super) struct Sums {
    /// `a2` for each `z` from 0 to 255.
    weights: [u16; 256],
    /// `flt0` and `flt1` of a row.
    filtered: [[i32; BLOCK]; 2],
}

impl Default for Sums {
    fn default() -> Self {
        let mut weights = [256; 256];
        for (z, weight) in (0u32..255).zip(&mut weights) {
            *weight = if z == 0 {
                1
            } else {
                (((z << SGR_BITS) + z / 2) / (z + 1)) as u16
            };
        }
        Self {
            weights,
            filtered: [[0; BLOCK]; 2],
        }
    }
}

/// One of the filter's two passes: its box and what follows from its parameters.
#[derive(Debug, Clone, Copy)]
struct Pass {
    /// `n`, the samples of a box, `s` and `oneByN`.
    n: u32,
    s: u32,
    one_by_n: u32,
    /// The least `p` whose `z` is held to 255.
    most: u32,
}

impl Pass {
    /// Pass `pass` with parameter set `set`, if it runs: its radius isn't 0.
    fn new(set: usize, pass: usize) -> Option<Self> {
        let r = u32::from(at(&SGR_PARAMS, set * 4 + pass * 2));
        if r == 0 {
            return None;
        }
        let eps = u32::from(at(&SGR_PARAMS, set * 4 + pass * 2 + 1));
        let n = (2 * r + 1) * (2 * r + 1);
        let n2e = n * n * eps;
        let s = ((1 << MTABLE_BITS) + n2e / 2) / n2e;
        Some(Self {
            n,
            s,
            one_by_n: ((1 << RECIP_BITS) + n / 2) / n,
            most: (256 << MTABLE_BITS) / s,
        })
    }

    /// The row of boxes of `SIDE` samples whose first row is row `top` of `window`, of a
    /// block `w` samples wide.
    fn boxes<const SIDE: usize>(
        &self,
        window: &[[u16; STRIDE]],
        top: usize,
        w: usize,
        depth: u32,
        weights: &[u16; 256],
        out: &mut Boxes,
    ) {
        let (mut sums, mut squares) = ([0u32; STRIDE], [0u32; STRIDE]);
        let rows = window.iter().skip(top).take(SIDE);
        for row in rows {
            for ((sum, square), &s) in sums.iter_mut().zip(&mut squares).zip(row) {
                let s = u32::from(s);
                *sum += s;
                *square += s * s;
            }
        }
        // The first box is around the sample one left of the block.
        let first = REACH - 1 - SIDE / 2;
        let across = |down: &[u32; STRIDE]| {
            let mut all = [0u32; BOXES];
            for t in 0..SIDE {
                let from = down.get(first + t..).unwrap_or_default();
                all.iter_mut().zip(from).for_each(|(a, &v)| *a += v);
            }
            all
        };
        let (sums, squares) = (across(&sums), across(&squares));
        let up = depth - 8;
        let round = |v: u32, n: u32| (v + ((1 << n) >> 1)) >> n;
        let mut z = [0u32; BOXES];
        for (z, (&sum, &square)) in z.iter_mut().zip(sums.iter().zip(&squares)) {
            let (a, d) = (round(square, 2 * up), round(sum, up));
            let p = (a * self.n).saturating_sub(d * d).min(self.most);
            *z = round(p * self.s, MTABLE_BITS).min(255);
        }
        for (a, &z) in out.a.iter_mut().zip(&z).take(w + 2) {
            *a = i32::from(at(weights, z as usize));
        }
        for (b, (&a, &sum)) in out.b.iter_mut().zip(out.a.iter().zip(&sums)) {
            let kept = (1 << SGR_BITS) - a as u32;
            *b = round(kept * sum * self.one_by_n, RECIP_BITS) as i32;
        }
    }
}

/// The weighted sum of three neighbours of each entry: `side` for the two beside it.
#[inline(always)]
fn weigh(from: &[i32; BOXES], middle: i32, side: i32, to: &mut [i32; BLOCK]) {
    let beside = from.iter().zip(from.iter().skip(2));
    for (to, (&m, (&l, &r))) in to.iter_mut().zip(from.iter().skip(1).zip(beside)) {
        *to += middle * m + side * (l + r);
    }
}

/// A row of `flt0` or `flt1`: `rows` are boxes with the weights of the ones above or below a
/// sample and of those beside them, `shift` the last rounding.
fn blend(rows: &[(&Boxes, i32, i32)], samples: &[u16], shift: u32, to: &mut [i32; BLOCK]) {
    let (mut a, mut b) = ([0i32; BLOCK], [0i32; BLOCK]);
    for &(boxes, middle, side) in rows {
        weigh(&boxes.a, middle, side, &mut a);
        weigh(&boxes.b, middle, side, &mut b);
    }
    for ((to, &s), (&a, &b)) in to.iter_mut().zip(samples).zip(a.iter().zip(&b)) {
        *to = round2(a * i32::from(s) + b, SGR_BITS + shift - RST_BITS);
    }
}

/// The self guided filter process over the block of `work`, into the rows of `to`.
pub(super) fn self_guided_block<'a, T: Sample>(
    work: &mut Work,
    unit: &LrUnit,
    depth: u32,
    to: impl Iterator<Item = &'a mut [T]>,
) {
    let set = usize::from(unit.sgr_set);
    let passes = [Pass::new(set, 0), Pass::new(set, 1)];
    let (w0, w1) = (i32::from(unit.sgr_xqd[0]), i32::from(unit.sgr_xqd[1]));
    let w2 = (1 << PRJ_BITS) - w0 - w1;
    let max = (1 << depth) - 1;
    let (w, window) = (work.w, &work.window[..]);
    let Sums {
        weights,
        filtered: [flt0, flt1],
    } = &mut *work.sums;
    let mut wide_next = NO_BOXES;
    let (mut here, mut below) = (NO_BOXES, NO_BOXES);
    if let [Some(pass), _] = &passes {
        pass.boxes::<5>(window, 0, w, depth, weights, &mut wide_next);
    }
    if let [_, Some(pass)] = &passes {
        pass.boxes::<3>(window, 1, w, depth, weights, &mut here);
        pass.boxes::<3>(window, 2, w, depth, weights, &mut below);
    }
    for (i, to) in to.enumerate().take(work.h) {
        let row = window.get(i + REACH).and_then(|row| row.get(REACH..));
        let samples = row.unwrap_or_default();
        if let [Some(pass), _] = &passes {
            // The boxes of 5 are summed for every other row only, the row above the block's
            // first and on.
            if i & 1 == 0 {
                let wide = wide_next;
                pass.boxes::<5>(window, i + 2, w, depth, weights, &mut wide_next);
                blend(&[(&wide, 6, 5), (&wide_next, 6, 5)], samples, 5, flt0);
            } else {
                blend(&[(&wide_next, 6, 5)], samples, 4, flt0);
            }
        }
        if let [_, Some(pass)] = &passes {
            let above = here;
            here = below;
            pass.boxes::<3>(window, i + 3, w, depth, weights, &mut below);
            blend(
                &[(&above, 4, 3), (&here, 4, 4), (&below, 4, 3)],
                samples,
                5,
                flt1,
            );
        }
        let filtered = flt0.iter().zip(flt1.iter());
        for ((to, &s), (&flt0, &flt1)) in to.iter_mut().zip(samples).zip(filtered) {
            let u = i32::from(s) << RST_BITS;
            let flt0 = if passes[0].is_some() { flt0 } else { u };
            let flt1 = if passes[1].is_some() { flt1 } else { u };
            let v = w1 * u + w0 * flt0 + w2 * flt1;
            *to = T::new(round2(v, RST_BITS + PRJ_BITS).max(0).min(max));
        }
    }
}
