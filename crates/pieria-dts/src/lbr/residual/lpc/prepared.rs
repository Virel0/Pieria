//! The coefficients of a frame's LPC code sets, worked out before its syntheses run, with each
//! set's [`drift`]: its recursion, a long chain of dependent arithmetic, runs for every set of the
//! frame side by side in lanes.

use super::{ORDER, RESPONSE, SETS, direct, direct_plain, drift, exact};
use crate::lbr::residual::{CHANNELS, LOW};

/// The most code sets a frame holds: subband 2's, and one for each half of the frame in each
/// channel of subbands 0 and 1.
const MOST: usize = 1 + LOW * CHANNELS * SETS;
/// Up to this many code sets, their drifts run in 4 lanes, up to 2 in 2; more take [`MOST`].
const FEW: usize = 4;

/// One code set's coefficients and [`drift`].
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Row {
    pub(super) fused: [f32; ORDER],
    pub(super) plain: [f32; ORDER],
    pub(super) exact: [f64; ORDER],
    pub(super) drift: f64,
}

impl Row {
    /// `codes`' coefficients, its drift left at 0.
    fn of(codes: &[u8; ORDER]) -> Self {
        Self {
            fused: direct(codes),
            plain: direct_plain(codes),
            exact: exact(codes),
            drift: 0.0,
        }
    }
}

/// The coefficients and [`drift`] of each different code set of a frame, worked out once before
/// its syntheses: the drifts' recursions, a long chain of dependent arithmetic each, run side by
/// side in lanes, each lane doing what [`drift`] does in the same order, so with the same bits.
#[derive(Debug, Clone)]
pub(in crate::lbr::residual) struct Prepared {
    codes: [[u8; ORDER]; MOST],
    rows: [Row; MOST],
    len: usize,
}

impl Prepared {
    /// The different sets among `sets`, up to [`MOST`] of them; [`Prepared::row`] works out any
    /// other when asked.
    pub(in crate::lbr::residual) fn of(sets: impl IntoIterator<Item = [u8; ORDER]>) -> Self {
        let mut out = Self {
            codes: [[0; ORDER]; MOST],
            rows: [Row::default(); MOST],
            len: 0,
        };
        for codes in sets {
            let held = out.codes.get(..out.len).unwrap_or_default();
            if held.contains(&codes) {
                continue;
            }
            let (Some(c), Some(row)) = (out.codes.get_mut(out.len), out.rows.get_mut(out.len))
            else {
                break;
            };
            (*c, *row) = (codes, Row::of(&codes));
            out.len += 1;
        }
        let rows = out.rows.get_mut(..out.len).unwrap_or_default();
        // A vector register holds two values of double precision.
        match rows.len() {
            0..=2 => fill_drifts::<2>(rows),
            3..=FEW => fill_drifts::<FEW>(rows),
            _ => fill_drifts::<MOST>(rows),
        }
        out
    }

    /// The coefficients and drift of `codes`.
    pub(super) fn row(&self, codes: &[u8; ORDER]) -> Row {
        let held = self.codes.iter().zip(&self.rows).take(self.len);
        if let Some((_, row)) = held.into_iter().find(|(c, _)| *c == codes) {
            return *row;
        }
        let mut row = Row::of(codes);
        row.drift = drift(&row.exact);
        row
    }
}

/// Sets the drift of each of `rows`, at most `L`, from its exact coefficients, the recursions
/// running in `L` lanes.
fn fill_drifts<const L: usize>(rows: &mut [Row]) {
    let mut a = [[0.0f64; ORDER]; L];
    for (lane, row) in a.iter_mut().zip(rows.iter()) {
        *lane = row.exact;
    }
    for (row, d) in rows.iter_mut().zip(drifts(&a)) {
        row.drift = d;
    }
}

/// [`drift`] of each of `a`'s coefficient sets, in lanes: the same arithmetic in the same order
/// for each, so the same bits. A lane's energy that stops being finite stays so (its terms are
/// squares), which gives [`drift`]'s early infinity.
fn drifts<const L: usize>(a: &[[f64; ORDER]; L]) -> [f64; L] {
    // Coefficient k of each lane side by side, and the impulse responses' last samples.
    let mut taps = [[0.0f64; L]; ORDER];
    for (l, set) in a.iter().enumerate() {
        for (column, &v) in taps.iter_mut().zip(set) {
            if let Some(t) = column.get_mut(l) {
                *t = v;
            }
        }
    }
    // The impulse responses' last samples in a ring, the latest at `head`, the one k before it
    // at `head + k` (modulo the order).
    let mut h = [[0.0f64; L]; ORDER];
    if let Some(first) = h.first_mut() {
        *first = [1.0; L];
    }
    let mut head = 0;
    let mut energy = [1.0f64; L];
    for _ in 1..RESPONSE {
        let mut v = [-0.0f64; L];
        for (k, column) in taps.iter().enumerate() {
            let Some(y) = h.get((head + k) % ORDER) else {
                continue;
            };
            for ((v, a), y) in v.iter_mut().zip(column).zip(y) {
                *v += a * y;
            }
        }
        for (e, v) in energy.iter_mut().zip(&v) {
            *e += v * v;
        }
        head = (head + ORDER - 1) % ORDER;
        if let Some(oldest) = h.get_mut(head) {
            *oldest = v;
        }
    }
    let mut out = [0.0f64; L];
    for ((o, set), e) in out.iter_mut().zip(a).zip(energy) {
        *o = if e.is_finite() {
            let gain: f64 = set.iter().map(|v| v.abs()).sum();
            f64::from(f32::EPSILON) / 2.0 * gain * e.sqrt()
        } else {
            f64::INFINITY
        };
    }
    out
}

#[cfg(test)]
mod tests;
