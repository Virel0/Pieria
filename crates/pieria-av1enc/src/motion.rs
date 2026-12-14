//! Motion search, which the specification leaves to the encoder: for a luma block, the motion
//! vector into the reference frame that predicts it best by the sum of absolute differences
//! plus a rate term. Whole samples first, from the best of a few starting vectors by a diamond
//! search whose step halves from 16 samples to 1, then half and quarter samples around the
//! best through the decoder's own interpolation (`inter::predict`), so the vector found is the
//! one whose prediction was measured. Every candidate, refinements included, is clamped to at
//! most 16 samples past the frame's edges and to the range is_mv_valid allows (6.10.25).

use crate::frame::{ALLOW_HIGH_PRECISION_MV, Mv};
use crate::inter::{Reference, predict};
use crate::mvcode;
use crate::simd;

/// The farthest a vector may point past the frame's edges, in samples beyond the block's
/// own size: past it the clamped reference only repeats edge samples.
const MARGIN: i32 = 16;
/// The largest whole-sample component, in eighths: is_mv_valid (6.10.25) requires every
/// component of a vector below `1 << 14`.
const MV_LIMIT: i32 = (1 << 14) - 8;

/// The block searched for: its luma samples and where they lie.
pub(crate) struct Target<'a> {
    /// The source samples, `n` × `n` by rows.
    pub(crate) source: &'a [i32],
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

/// The search's state: the best vector and its cost so far.
struct Best {
    mv: Mv,
    cost: f64,
}

/// [`search_with`] whose diamond starts at a step of 16 samples.
#[cfg(test)]
pub(crate) fn search(reference: &Reference<'_>, t: &Target<'_>, starts: &[Mv], rate: f64) -> Mv {
    search_with(reference, t, starts, (rate, 16, true))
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
    let cost = |mv: Mv, buffer: &mut Vec<i32>| {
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
            predict(reference, 0, t.x, t.y, t.n, t.n, mv, t.bit_depth, buffer);
        }
        simd::sad(t.source, buffer) as f64 + rate * mvcode::estimate_bits(diff)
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

#[cfg(test)]
mod tests;
