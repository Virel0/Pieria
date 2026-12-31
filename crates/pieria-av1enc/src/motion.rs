//! Motion search, which the specification leaves to the encoder: for a luma block, the motion
//! vector into the reference frame that predicts it best by the sum of absolute differences
//! plus a rate term. Whole samples first, from the best of a few starting vectors by a diamond
//! search whose step halves from 16 samples to 1, then half and quarter samples around the
//! best through the decoder's own interpolation (`inter::predict`), so the vector found is the
//! one whose prediction was measured. Every candidate, refinements included, is clamped to at
//! most 16 samples past the frame's edges and to the range is_mv_valid allows (6.10.25).

pub(crate) mod bound;

use crate::coarse::Bytes;
use crate::frame::{ALLOW_HIGH_PRECISION_MV, Mv};
use crate::inter::{Column, Reference, Room, predict_in};
use crate::mvcode;
use crate::plane::Plane;
use crate::simd;

/// The farthest a vector may point past the frame's edges, in samples beyond the block's
/// own size: past it the clamped reference only repeats edge samples.
const MARGIN: i32 = 16;
/// The largest whole-sample component, in eighths: is_mv_valid (6.10.25) requires every
/// component of a vector below `1 << 14`.
pub(crate) const MV_LIMIT: i32 = (1 << 14) - 8;

/// The block searched for: its luma samples and where they lie.
pub(crate) struct Target<'a, S = u16> {
    /// The source samples, `n` × `n` by rows.
    pub(crate) source: &'a [S],
    /// The top left sample's column.
    pub(crate) x: usize,
    /// Its row.
    pub(crate) y: usize,
    /// The side in samples.
    pub(crate) n: usize,
    /// The frame's visible width and height.
    pub(crate) frame: (usize, usize),
    /// `BitDepth`.
    pub(crate) bit_depth: u8,
}

#[cfg(test)]
impl Target<'_, i32> {
    /// `f` of the same target with samples of 16 bits.
    fn narrowed<T>(&self, f: impl FnOnce(&Target<'_>) -> T) -> T {
        let source: Vec<u16> = self.source.iter().map(|&s| s as u16).collect();
        let Self {
            x,
            y,
            n,
            frame,
            bit_depth,
            ..
        } = *self;
        f(&Target {
            source: &source,
            x,
            y,
            n,
            frame,
            bit_depth,
        })
    }
}

/// The search's state: the best vector and its cost so far.
struct Best {
    mv: Mv,
    cost: f64,
}

/// [`search_with`] whose diamond starts at a step of 16 samples.
#[cfg(test)]
pub(crate) fn search(
    reference: &Reference<'_>,
    t: &Target<'_, i32>,
    starts: &[Mv],
    rate: f64,
) -> Mv {
    t.narrowed(|t| search_with(reference, t, starts, (rate, 16, true)))
}

/// The best vector for `t`, starting from `starts` (in eighths of a sample, rounded to whole
/// samples here), with `rate` (a sample difference per bit) times the bits of the difference
/// from `starts[0]` added to each cost, the diamond's first step `step` whole samples (16
/// searches farthest), refined to quarter samples if `quarter`, else to half samples.
/// Vectors are quarter-sample, so even.
pub(crate) fn search_with(
    reference: &Reference<'_>,
    t: &Target<'_>,
    starts: &[Mv],
    (rate, step, quarter): (f64, i32, bool),
) -> Mv {
    let origin = starts.first().copied().unwrap_or([0, 0]);
    let n = t.n as i32;
    // Whole-sample limits of the vector, by component (row, column).
    let lo = [
        (-(t.y as i32) - n - MARGIN) * 8,
        (-(t.x as i32) - n - MARGIN) * 8,
    ];
    let hi = [
        (t.frame.1 as i32 - t.y as i32 + MARGIN) * 8,
        (t.frame.0 as i32 - t.x as i32 + MARGIN) * 8,
    ];
    let (lo, hi) = (lo.map(|v| v.max(-MV_LIMIT)), hi.map(|v| v.min(MV_LIMIT)));
    let clamp = |mv: Mv| [mv[0].clamp(lo[0], hi[0]), mv[1].clamp(lo[1], hi[1])];
    let mut buffer = vec![0; t.n * t.n];
    let mut room = Room::default();
    let mut cost = |mv: Mv, buffer: &mut Vec<u16>| {
        let diff = [mv[0] - origin[0], mv[1] - origin[1]];
        if !diff
            .iter()
            .all(|&d| mvcode::codable(d, ALLOW_HIGH_PRECISION_MV))
        {
            return f64::MAX;
        }
        if mv[0] % 8 == 0 && mv[1] % 8 == 0 {
            let (dx, dy) = (i64::from(mv[1] / 8), i64::from(mv[0] / 8));
            reference.window(0, t.x as i64 + dx, t.y as i64 + dy, t.n, t.n, buffer);
        } else {
            let (at, size) = ((0, t.x, t.y), (t.n, t.n));
            predict_in(reference, at, size, mv, t.bit_depth, buffer, &mut room);
        }
        f64::from(simd::rows::sad(simd::level(), t.source, buffer))
            + rate * mvcode::estimate_bits(diff)
    };
    let mut best = Best {
        mv: [0, 0],
        cost: f64::MAX,
    };
    for &s in starts {
        let mv = clamp([s[0] & !7, s[1] & !7]);
        let c = cost(mv, &mut buffer);
        if c < best.cost {
            best = Best { mv, cost: c };
        }
    }
    let mut step = step.max(1) * 8;
    while step >= 8 {
        let centre = best.mv;
        for (dr, dc) in [(-1, 0), (0, -1), (0, 1), (1, 0)] {
            let mv = clamp([centre[0] + dr * step, centre[1] + dc * step]);
            let c = cost(mv, &mut buffer);
            if c < best.cost {
                best = Best { mv, cost: c };
            }
        }
        if best.mv == centre {
            step /= 2;
        }
    }
    let steps: &[i32] = if quarter { &[4, 2] } else { &[4] };
    for &step in steps {
        let centre = best.mv;
        for dr in -1..=1 {
            for dc in -1..=1 {
                if dr == 0 && dc == 0 {
                    continue;
                }
                let mv = clamp([centre[0] + dr * step, centre[1] + dc * step]);
                let c = cost(mv, &mut buffer);
                if c < best.cost {
                    best = Best { mv, cost: c };
                }
            }
        }
    }
    best.mv
}

/// The luma block the fast search looks for: its top left sample's column and row, its side,
/// and the frame's visible width and height.
pub(crate) struct Spot {
    /// The top left sample's column.
    pub(crate) x: usize,
    /// Its row.
    pub(crate) y: usize,
    /// The side in samples.
    pub(crate) n: usize,
    /// The frame's visible width and height.
    pub(crate) frame: (usize, usize),
}

/// The furthest a component of a vector searched without the motion vector stack may lie
/// from zero, in eighths: half the reach of a coded difference less the half and quarter
/// samples of refinement, so the difference from any such vector, or from zero, can be coded
/// whatever the stack turns out to hold.
pub(crate) const APART_LIMIT: i32 = (1 << 13) - 16;

/// The least and most a whole-sample vector for `t` may be, by component (row, column): at
/// most [`MARGIN`] samples past the frame, and `limit` eighths from zero.
pub(crate) fn bounds(t: &Spot, limit: i32) -> (Mv, Mv) {
    let n = t.n as i32;
    let lo = [
        ((-(t.y as i32) - n - MARGIN) * 8).max(-limit),
        ((-(t.x as i32) - n - MARGIN) * 8).max(-limit),
    ];
    let hi = [
        ((t.frame.1 as i32 - t.y as i32 + MARGIN) * 8).min(limit),
        ((t.frame.0 as i32 - t.x as i32 + MARGIN) * 8).min(limit),
    ];
    (lo, hi)
}

/// A whole-sample vector for the block `t` of `source`, found coarsely from one sample in
/// sixteen ([`Reference::sad_sparse`]): from zero, a diamond moving by 16 samples, then 8, 4
/// and 2, each step at most four times and only for a sum a thirty-second lower. A sum of
/// `enough` or less at zero ends it there. It reads nothing but the two pictures, so every
/// block's can be found at once, as a place for the search proper to start from.
pub(crate) fn scout(reference: &Reference<'_>, source: &Plane, t: &Spot, enough: u64) -> Mv {
    let (lo, hi) = bounds(t, APART_LIMIT);
    let measure = |mv: Mv| {
        let whole = (i64::from(mv[1] >> 3), i64::from(mv[0] >> 3));
        reference.sad_sparse(source, (t.x, t.y, t.n), whole)
    };
    let mut best = ([0, 0], measure([0, 0]));
    for step in [128, 64, 32, 16] {
        for _ in 0..4 {
            if best.1 <= enough {
                return best.0;
            }
            let centre = best;
            for (dr, dc) in [(-1, 0), (0, -1), (0, 1), (1, 0)] {
                let mv = [centre.0[0] + dr * step, centre.0[1] + dc * step];
                if mv[0] < lo[0] || mv[0] > hi[0] || mv[1] < lo[1] || mv[1] > hi[1] {
                    continue;
                }
                let sad = measure(mv);
                if sad < best.1 && sad + centre.1 / 32 < centre.1 {
                    best = (mv, sad);
                }
            }
            if best.0 == centre.0 {
                break;
            }
        }
    }
    best.0
}

/// A vector for the block `t` of `source`, found with little work: the best of `starts`
/// rounded to whole samples, a diamond around it moving by 2 samples, then by 1, then the four half-sample
/// neighbours, each measured by [`Reference::sad`] straight from the planes (half samples as
/// the mean of two, not the decoder's filter) plus `rate` times the bits of its difference
/// from `origin`. A sum of absolute differences of `enough` or less ends the search. Gives the
/// vector and its sum.
#[cfg(test)]
pub(crate) fn search_fast(
    reference: &Reference<'_>,
    source: &Plane,
    t: &Spot,
    from: (&[Mv], Mv),
    work: (f64, u64),
) -> (Mv, u64) {
    search_within(reference, (source, None), t, from, work, MV_LIMIT)
}

/// [`search_fast`] among the vectors whose components lie at most `limit` eighths from zero,
/// the sums made from bytes where `source` comes with its samples in bytes too and the
/// reference has them ([`Reference::sad_bytes`]).
pub(crate) fn search_within(
    reference: &Reference<'_>,
    (source, bytes): (&Plane, Option<&Bytes<'_>>),
    t: &Spot,
    (starts, origin): (&[Mv], Mv),
    (rate, enough): (f64, u64),
    limit: i32,
) -> (Mv, u64) {
    let (lo, hi) = bounds(t, limit);
    let clamp = |mv: Mv| [mv[0].clamp(lo[0], hi[0]), mv[1].clamp(lo[1], hi[1])];
    // A vector's sum of absolute differences and its cost; whole samples, or a half sample
    // past them. A vector that can't cost less than `under` may give the sum of its first
    // rows and their cost instead, which is `under` or more too.
    let measure = |mv: Mv, under: f64| -> (u64, f64) {
        let diff = [mv[0] - origin[0], mv[1] - origin[1]];
        let codable = |d: &i32| mvcode::codable(*d, ALLOW_HIGH_PRECISION_MV);
        if !diff.iter().all(codable) {
            return (u64::MAX, f64::MAX);
        }
        let whole = (i64::from(mv[1] >> 3), i64::from(mv[0] >> 3));
        let half = (mv[1] & 4 != 0, mv[0] & 4 != 0);
        let bits = rate * mvcode::estimate_bits(diff);
        let stop = bound::losing(under, bits);
        let (block, to) = ((t.x, t.y, t.n), (whole, half));
        let sad = bytes
            .and_then(|bytes| reference.sad_bytes(bytes, block, to, stop))
            .unwrap_or_else(|| reference.sad_until(source, block, to, stop));
        (sad, sad as f64 + bits)
    };
    let mut best = ([0, 0], u64::MAX, f64::MAX);
    let mut tried: Vec<Mv> = Vec::with_capacity(starts.len());
    for &s in starts {
        let mv = clamp([s[0] & !7, s[1] & !7]);
        if tried.contains(&mv) {
            continue;
        }
        tried.push(mv);
        let (sad, cost) = measure(mv, best.2);
        if cost < best.2 {
            best = (mv, sad, cost);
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
                let (sad, cost) = measure(mv, best.2);
                if cost < best.2 {
                    best = (mv, sad, cost);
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

/// The vector among `mv` and the four quarter-sample neighbours beside it that predicts `t`
/// best, each predicted through the decoder's own interpolation,
/// with `rate` times the bits of its difference from `origin`; and whether any of the five
/// could be coded, the best one's prediction then being left in `room`'s `kept`. The three
/// in `mv`'s column share the interpolation's first pass ([`Column`]). A vector's sum is
/// only finished where it can still beat the best before it.
pub(crate) fn refine_kept(
    reference: &Reference<'_>,
    t: &Target<'_>,
    (mv, origin): (Mv, Mv),
    rate: f64,
    room: &mut Room,
) -> (Mv, bool) {
    // Every prediction is written whole, so what these held before doesn't matter.
    let mut buffer = std::mem::take(&mut room.tried);
    let mut kept = std::mem::take(&mut room.kept);
    buffer.resize(t.n * t.n, 0);
    kept.resize(t.n * t.n, 0);
    let mut best = (mv, f64::MAX);
    let rows = (mv[0] - 2, mv[0] + 2);
    let column = Column::new(reference, (t.x, t.y, t.n), mv[1], rows, room);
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
            if dc == 0 {
                column.predict(v[0], t.bit_depth, &mut buffer);
            } else {
                let (at, size) = ((0, t.x, t.y), (t.n, t.n));
                predict_in(reference, at, size, v, t.bit_depth, &mut buffer, room);
            }
            let bits = rate * mvcode::estimate_bits(diff);
            let pair = simd::rows::Pair {
                block: (t.source, t.n),
                against: (&buffer, t.n),
                mean_with: None,
                n: t.n,
            };
            let (at, stop) = (simd::level(), bound::losing(best.1, bits));
            let sad = match t.bit_depth {
                8 => simd::rows::sad_block_narrow(at, &pair, stop),
                _ => simd::rows::sad_block(at, &pair, stop),
            };
            let cost = sad as f64 + bits;
            if cost < best.1 {
                best = (v, cost);
                std::mem::swap(&mut kept, &mut buffer);
            }
        }
    }
    column.give_back(room);
    (room.tried, room.kept) = (buffer, kept);
    (best.0, best.1 < f64::MAX)
}

/// [`refine_kept`]'s vector alone.
#[cfg(test)]
pub(crate) fn refine(
    reference: &Reference<'_>,
    t: &Target<'_, i32>,
    from: (Mv, Mv),
    rate: f64,
) -> Mv {
    t.narrowed(|t| refine_kept(reference, t, from, rate, &mut Room::default()).0)
}

#[cfg(test)]
mod tests;
