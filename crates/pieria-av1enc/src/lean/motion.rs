//! The fast motion search of `crate::motion` on planes with borders: the same vectors
//! from the same sums, each block summed where it lies.

use super::planes::Plane;
use super::predict::{Column, Passes, predict};
use super::sample::{Rows, Sample};
use crate::frame::{ALLOW_HIGH_PRECISION_MV, Mv};
use crate::motion::bound::losing;
use crate::motion::{MV_LIMIT, Spot, bounds};
use crate::mvcode;

/// The sum of absolute differences between the block of `source` and the reference's
/// block at `spot` moved by `whole` samples (column, row) and half a sample more right or
/// down where `half` says, by the mean of two samples; or the sum of its first rows once
/// that is `stop` or more.
#[inline]
pub(crate) fn sad<T: Sample>(
    reference: &Plane<T>,
    source: Rows<'_, T>,
    (x, y, n): (usize, usize, usize),
    (whole, half): ((i64, i64), (bool, bool)),
    stop: u64,
) -> u64 {
    let against = reference.from(x as i64 + whole.0, y as i64 + whole.1);
    let stride = reference.stride();
    let (ex, ey) = (usize::from(half.0), usize::from(half.1));
    let mean_with = (ex + ey > 0).then_some(ex + ey * stride);
    T::sad(source, (against, stride), mean_with, n, stop)
}

/// A vector for the block `t`, whose samples are `source`: `crate::motion::search_within`'s,
/// and its sum.
pub(crate) fn search<T: Sample>(
    reference: &Plane<T>,
    source: Rows<'_, T>,
    t: &Spot,
    (starts, origin): (&[Mv], Mv),
    (rate, enough): (f64, u64),
    limit: i32,
) -> (Mv, u64) {
    let (lo, hi) = bounds(t, limit);
    let clamp = |mv: Mv| [mv[0].clamp(lo[0], hi[0]), mv[1].clamp(lo[1], hi[1])];
    let measure = |mv: Mv, under: f64| -> (u64, f64) {
        let diff = [mv[0] - origin[0], mv[1] - origin[1]];
        let codable = |d: &i32| mvcode::codable(*d, ALLOW_HIGH_PRECISION_MV);
        if !diff.iter().all(codable) {
            return (u64::MAX, f64::MAX);
        }
        let whole = (i64::from(mv[1] >> 3), i64::from(mv[0] >> 3));
        let half = (mv[1] & 4 != 0, mv[0] & 4 != 0);
        let bits = rate * mvcode::estimate_bits(diff);
        let stop = losing(under, bits);
        let sum = sad(reference, source, (t.x, t.y, t.n), (whole, half), stop);
        (sum, sum as f64 + bits)
    };
    let mut best = ([0, 0], u64::MAX, f64::MAX);
    let mut tried = [[0; 2]; 24];
    let mut count = 0;
    for &s in starts {
        let mv = clamp([s[0] & !7, s[1] & !7]);
        if tried.iter().take(count).any(|t| *t == mv) {
            continue;
        }
        if let Some(slot) = tried.get_mut(count) {
            *slot = mv;
            count += 1;
        }
        let (sum, cost) = measure(mv, best.2);
        if cost < best.2 {
            best = (mv, sum, cost);
        }
    }
    for step in [16, 8, 4] {
        let mut moves = 0;
        loop {
            if best.1 <= enough {
                return (best.0, best.1);
            }
            let centre = best.0;
            for (dr, dc) in [(-1, 0), (0, -1), (0, 1), (1, 0)] {
                let mv = [centre[0] + dr * step, centre[1] + dc * step];
                if mv != clamp(mv) {
                    continue;
                }
                let (sum, cost) = measure(mv, best.2);
                if cost < best.2 {
                    best = (mv, sum, cost);
                }
            }
            moves += 1;
            // Half samples are tried once, around the best whole sample.
            if best.0 == centre || step == 4 || moves == 8 {
                break;
            }
        }
    }
    (best.0, best.1)
}

/// Two predictions of a block of up to 64 × 64, one tried and one kept.
#[derive(Debug)]
pub(crate) struct Tried<T> {
    pub(crate) tried: Vec<T>,
    pub(crate) kept: Vec<T>,
}

impl<T: Sample> Default for Tried<T> {
    fn default() -> Self {
        Self {
            tried: vec![T::default(); 64 * 64],
            kept: vec![T::default(); 64 * 64],
        }
    }
}

/// `crate::motion::refine_kept` for the block `t` of `source`: the vector among `mv` and
/// the four a quarter sample beside it that predicts the block best, and whether any could
/// be coded, the best one's prediction then being `room`'s kept one.
pub(crate) fn refine<T: Sample>(
    reference: &Plane<T>,
    source: Rows<'_, T>,
    t: &Spot,
    (mv, origin): (Mv, Mv),
    rate: f64,
    (room, passes): (&mut Tried<T>, &mut Passes),
) -> (Mv, bool) {
    let n = t.n;
    let mut best = (mv, f64::MAX);
    let rows = (mv[0] - 2, mv[0] + 2);
    let column = Column::new(reference, (t.x, t.y, n), mv[1], rows, passes);
    for dr in -1..=1 {
        for dc in -1..=1 {
            if dr != 0 && dc != 0 {
                continue;
            }
            let v = [mv[0] + 2 * dr, mv[1] + 2 * dc];
            let diff = [v[0] - origin[0], v[1] - origin[1]];
            let codable = |d: &i32| mvcode::codable(*d, ALLOW_HIGH_PRECISION_MV);
            if !diff.iter().all(codable) || v.iter().any(|c| c.abs() > MV_LIMIT) {
                continue;
            }
            let Some(buffer) = room.tried.get_mut(..n * n) else {
                continue;
            };
            if dc == 0 {
                column.predict(v[0], passes, buffer);
            } else {
                predict(reference, (0, t.x, t.y), (n, n), v, buffer, passes);
            }
            let bits = rate * mvcode::estimate_bits(diff);
            let stop = losing(best.1, bits);
            let sum = T::sad(source, (buffer, n), None, n, stop);
            let cost = sum as f64 + bits;
            if cost < best.1 {
                best = (v, cost);
                std::mem::swap(&mut room.kept, &mut room.tried);
            }
        }
    }
    (best.0, best.1 < f64::MAX)
}
