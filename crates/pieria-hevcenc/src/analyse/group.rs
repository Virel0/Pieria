//! A quantiser for each block of 16 (quantisation groups, ITU-T H.265, 8.6.1), but in streams
//! with one quantiser: finer where later pictures are predicted from the block and where it is
//! smooth.
//!
//! Ways to code a block are weighed against its quarters, which may have other quantisers. So
//! that all go by one price of a bit, the picture's, an error counts the more the finer its
//! block of 16 is to be: as much as the prices of bits at the two quantisers are apart.

use std::ops::Range;

use super::Coding;
use crate::cabac::Contexts;
use crate::choose::Weigh;
use crate::hold::REACH;
use crate::pixels::Lines;
use crate::sample::Sample;
use crate::simd;
use crate::tables::chroma_qp;
use crate::trial::Lambda;

/// Blocks have weights and steps for each 16 samples across and down.
const SIDE: usize = 16;

/// The binary point of weights.
const POINT: u32 = 10;

/// How much an error counts in a block that is to be `fine` 64ths of a step coarser than its
/// picture: 2 to the power of a third of the steps it is finer, straight between whole steps.
fn weight(fine: i32) -> u64 {
    const THIRDS: [i64; 3] = [1 << 14, 20643, 26008];
    let whole = |steps: i32| {
        let third = THIRDS.get(steps.rem_euclid(3) as usize).copied();
        let up = steps.div_euclid(3).clamp(-13, 13) + 13;
        (third.unwrap_or(0) << up) >> (13 + 14 - POINT)
    };
    let (steps, part) = ((-fine).div_euclid(64), i64::from((-fine).rem_euclid(64)));
    let (low, high) = (whole(steps), whole(steps + 1));
    (low + (((high - low) * part) >> 6)).max(1).unsigned_abs()
}

impl<T: Sample> Coding<'_, T> {
    /// What bits are worth against errors as [`Coding::error`] has them.
    pub(super) fn pay(&self) -> Lambda {
        if self.pic.fine.is_empty() {
            self.lambda
        } else {
            self.price
        }
    }

    /// How many 64ths of a step coarser than the picture the block of 16 that holds the luma
    /// sample `at` is to be: as the nearest one that was looked at, past the last whole one.
    fn fine(&self, at: [usize; 2]) -> i32 {
        let across = (self.pic.shape.coded[0] / SIDE).max(1);
        let down = (self.pic.fine.len() / across).max(1);
        let (x, y) = ((at[0] / SIDE).min(across - 1), (at[1] / SIDE).min(down - 1));
        self.pic.fine.get(y * across + x).map_or(0, |&f| f.into())
    }

    /// Starts the quantisation group at `at`, or the coding quadtree's block of `1 << log2`
    /// samples there, of several: the quantiser predicted for it (8.6.1), and its own.
    pub(super) fn group(&mut self, at: [usize; 2], log2: u32) {
        let [x, y] = at.map(|v| v as isize);
        let within = (1 << self.pic.shape.ctu_log2) - 1;
        // Beside and above in the same coding tree block, or else the last one coded.
        let near = |inside: bool, x: isize, y: isize| {
            if inside {
                self.row.cell(x, y).qp
            } else {
                self.hold.last
            }
        };
        let left = near(x & within != 0, x - 1, y);
        let above = near(y & within != 0, x, y - 1);
        self.hold.before = left.midpoint(above) + ((left ^ above) & 1);
        self.hold.said = false;
        if self.pic.fine.is_empty() {
            return;
        }
        let count = 1usize << (log2 - 4);
        let places = (0..count * count).map(|n| [n % count, n / count].map(|v| v * SIDE));
        let sum: i32 = places.map(|[i, j]| self.fine([at[0] + i, at[1] + j])).sum();
        let all = 64 * (count * count) as i32;
        let steps = (sum + all / 2).div_euclid(all);
        let wanted = i32::from(self.pic.qp()) + i32::from(self.hold.extra) + steps;
        let (before, reach) = (i32::from(self.hold.before), i32::from(REACH));
        let shape = &self.pic.shape;
        let qp = wanted.clamp(shape.finest.into(), shape.coarsest().into());
        self.hold.qp = qp.clamp(before - reach, before + reach) as u8;
        self.lambda = Lambda::new(self.hold.qp);
    }

    /// The squared error of those of `recon`, a block's three planes of `n` luma samples across,
    /// that `planes` names, against the picture at `at`, each block of 16 by its weight, whose
    /// binary point [`Coding::scaled`] takes off.
    pub(super) fn weighted(
        &self,
        at: [usize; 2],
        n: usize,
        recon: &[Vec<u16>; 3],
        planes: Range<usize>,
    ) -> u64 {
        let level = simd::level();
        let each = n.min(SIDE);
        let mut sum = 0;
        for y in (0..n).step_by(each) {
            for x in (0..n).step_by(each) {
                let place = [at[0] + x, at[1] + y];
                let both = self.pic.source.planes.iter().zip(recon).enumerate();
                let own = both
                    .take(planes.end)
                    .skip(planes.start)
                    .map(|(p, (plane, recon))| {
                        let shift = usize::from(p > 0);
                        let recon = Lines::from(recon, n >> shift, [x >> shift, y >> shift]);
                        let source = plane.block(place.map(|v| v >> shift));
                        T::squares(level, source, recon, each >> shift)
                    });
                sum += own.sum::<u64>() * weight(self.fine(place));
            }
        }
        sum
    }

    /// Squared errors as [`Coding::pay`] weighs them, from a sum of [`Coding::squares`].
    pub(super) fn scaled(&self, sum: u64) -> u64 {
        if self.pic.fine.is_empty() {
            sum
        } else {
            sum >> POINT
        }
    }

    /// What the levels of a block of plane `p` are chosen by, if they are: its scan and the
    /// context of its coded flag being `scan` and `flag`.
    pub(super) fn weigh<'c>(
        &self,
        contexts: &'c Contexts,
        p: usize,
        scan: usize,
        flag: usize,
    ) -> Option<Weigh<'c>> {
        let qp = i32::from(self.hold.qp) - i32::from(self.pic.shape.offset());
        let finer = if p > 0 { qp - chroma_qp(qp) } else { 0 };
        let thorough = self.pic.shape.thorough;
        thorough.then(|| Weigh::new(contexts, (p, finer), scan, flag))
    }
}

#[cfg(test)]
mod tests {
    use super::weight;

    #[test]
    fn an_error_counts_twice_as_much_three_steps_finer() {
        assert_eq!(
            [0, -192, 192, -384, 384].map(weight),
            [1024, 2048, 512, 4096, 256]
        );
        for fine in -1024..=1024 {
            let exact = 1024.0 * 2f64.powf(-f64::from(fine) / 192.0);
            let share = weight(fine) as f64 / exact;
            assert!((0.94..1.01).contains(&share), "{fine}: {share}");
        }
        // Past any there are it is still worth something, and holds.
        assert!(weight(i32::from(i16::MAX)) >= 1 && weight(i32::from(i16::MIN)) < 1 << 24);
    }
}
