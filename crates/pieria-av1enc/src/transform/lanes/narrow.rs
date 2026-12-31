//! The transform's steps on eight rows or columns at once, where every value is held to 16
//! bits: both passes at 8 bits, and the columns at 10.
//!
//! An array of these takes half the room of [`super::Wide`]'s, and a product of two 16-bit
//! values is a multiplication x86-64 has from its first processors on, where the one of
//! 32 bits is several. The results and verdicts are the same: `H`'s clamp to 16 bits is the
//! saturation of 16-bit sums, `B` works out its two products and their sum in 32 bits (17
//! bits times 13, twice) and checks what it stores, and a value that doesn't fit is only
//! ever stored after the range is reported broken. The ADST's last step changes signs, which
//! -32,768 doesn't survive in 16 bits: it is left to [`Narrow::rows`], in 32.

use super::super::{Steps, cos128, iadst_steps, idct_steps, sin128};
use super::{LANES as FOUR, Wide, outside};

/// How many rows or columns go through the transform at once.
pub(super) const LANES: usize = 8;

/// One value of the working array for each lane.
type Lane = [i16; LANES];

/// The working array `T` of [`LANES`] rows or columns, each value held to 16 bits.
pub(super) struct Narrow {
    /// `T[ i ]` of each lane.
    pub(super) t: [Lane; 32],
    /// Not zero in the lanes where a value broke the range 7.13.2 requires.
    bad: [u32; LANES],
    /// The values still to be negated.
    negated: [bool; 32],
}

impl Narrow {
    /// An array of zeros.
    pub(super) fn new() -> Self {
        Self {
            t: [[0; LANES]; 32],
            bad: [0; LANES],
            negated: [false; 32],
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

    /// `T[ i ]` of every lane, in 32 bits, for `i` from 0 on.
    pub(super) fn rows(&self) -> impl Iterator<Item = [i32; LANES]> {
        self.t.iter().zip(&self.negated).map(|(t, &negated)| {
            let sign = -i32::from(negated);
            t.map(|v| (i32::from(v) ^ sign) - sign)
        })
    }

    /// `T[ a ]` and `T[ b ]` of every lane.
    #[inline(always)]
    fn pair(&self, a: usize, bb: usize) -> (Lane, Lane) {
        let at = |i: usize| self.t.get(i).copied().unwrap_or([0; LANES]);
        (at(a), at(bb))
    }

    /// Stores `x` as `T[ a ]` and `y` as `T[ b ]`.
    #[inline(always)]
    fn store(&mut self, a: usize, bb: usize, x: Lane, y: Lane) {
        if let Some(t) = self.t.get_mut(a) {
            *t = x;
        }
        if let Some(t) = self.t.get_mut(bb) {
            *t = y;
        }
    }
}

impl Steps for Narrow {
    fn permute(&mut self, count: usize, from: impl Fn(usize) -> usize) {
        let copy = self.t;
        for (i, t) in self.t.iter_mut().enumerate().take(count) {
            *t = copy.get(from(i)).copied().unwrap_or([0; LANES]);
        }
    }

    #[inline(always)]
    fn b(&mut self, a: usize, bb: usize, angle: i32, flip: bool) {
        let (cos, sin) = (cos128(angle) as i16, sin128(angle) as i16);
        let (ta, tb) = self.pair(a, bb);
        let (mut x, mut y) = ([0; LANES], [0; LANES]);
        let lanes = x.iter_mut().zip(&mut y).zip(ta.iter().zip(&tb));
        for (((x, y), (&ta, &tb)), bad) in lanes.zip(&mut self.bad) {
            let times = |v: i16, by: i16| i32::from(v) * i32::from(by);
            let rotated = (times(ta, cos) - times(tb, sin) + (1 << 11)) >> 12;
            let other = (times(ta, sin) + times(tb, cos) + (1 << 11)) >> 12;
            *x = rotated as i16;
            *y = other as i16;
            *bad |= outside(rotated, 16) | outside(other, 16);
        }
        let (a, bb) = if flip { (bb, a) } else { (a, bb) };
        self.store(a, bb, x, y);
    }

    #[inline(always)]
    fn h(&mut self, a: usize, bb: usize, flip: bool) {
        let (a, bb) = if flip { (bb, a) } else { (a, bb) };
        let (ta, tb) = self.pair(a, bb);
        let (mut x, mut y) = ([0; LANES], [0; LANES]);
        for ((x, y), (&ta, &tb)) in x.iter_mut().zip(&mut y).zip(ta.iter().zip(&tb)) {
            *x = ta.saturating_add(tb);
            *y = ta.saturating_sub(tb);
        }
        self.store(a, bb, x, y);
    }

    /// No step reads a value after this one.
    fn negate(&mut self, i: usize) {
        if let Some(negated) = self.negated.get_mut(i) {
            *negated = !*negated;
        }
    }

    /// Four lanes at a time in 32 bits, which its sums need.
    fn adst4(&mut self) {
        for from in (0..LANES).step_by(FOUR) {
            let mut wide = Wide::new(16);
            for (into, t) in wide.t.iter_mut().zip(&self.t).take(4) {
                for (d, &v) in into.iter_mut().zip(t.iter().skip(from)) {
                    *d = i32::from(v);
                }
            }
            wide.adst4();
            for (t, out) in self.t.iter_mut().zip(&wide.t).take(4) {
                for (d, &v) in t.iter_mut().skip(from).zip(out) {
                    *d = v as i16;
                }
            }
            for (d, &bad) in self.bad.iter_mut().skip(from).zip(&wide.bad) {
                *d |= bad;
            }
        }
    }
}
