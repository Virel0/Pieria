//! Choosing and writing one subframe (RFC 9639, 9.2): wasted bits taken off, then the smallest
//! of a constant, verbatim samples and a fixed predictor, judged by the bits each would take.

use crate::encoder::residual;
use crate::encoder::rice::{self, Partitions};
use crate::encoder::settings::Tools;
use crate::encoder::writer::BitWriter;

/// What a subframe holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// One value repeated.
    Constant(i32),
    /// Every sample as it is.
    Verbatim,
    /// A fixed predictor of this order, 0 to 4.
    Fixed(usize),
}

/// A subframe as chosen: its kind, wasted bits and coded residual, and how many bits it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) kind: Kind,
    /// Low bits zero in every sample, taken off before coding.
    wasted: u32,
    /// Bits per sample once they're taken off.
    depth: u32,
    parts: Partitions,
    /// About how many bits the subframe takes.
    pub(crate) bits: u64,
}

/// Room for the work, kept from block to block.
#[derive(Debug, Default)]
pub(crate) struct Analyzer {
    /// The samples with wasted bits taken off.
    shifted: Vec<i32>,
    /// A predictor's residual being tried.
    trial: Vec<i32>,
}

/// Chooses how to code `x`, samples of `depth` bits, with `tools`, leaving the residual of the
/// choice in `residual` (resized to the block).
pub(crate) fn plan(
    x: &[i32],
    depth: u32,
    tools: &Tools,
    a: &mut Analyzer,
    residual: &mut Vec<i32>,
) -> Plan {
    let n = x.len();
    let (low, high, any) = x
        .iter()
        .fold((i32::MAX, i32::MIN, 0i32), |(lo, hi, or), &s| {
            (lo.min(s), hi.max(s), or | s)
        });
    let mut best = Plan {
        kind: Kind::Constant(low),
        wasted: 0,
        depth,
        parts: Partitions::default(),
        bits: 8 + u64::from(depth),
    };
    if n == 0 || low == high {
        return best;
    }
    // At least one sample isn't zero, so at least one bit is left.
    let wasted = any.trailing_zeros().min(depth - 1);
    let depth = depth - wasted;
    let header = 8 + u64::from(wasted);
    let Analyzer { shifted, trial } = a;
    let x = if wasted > 0 {
        shifted.clear();
        shifted.extend(x.iter().map(|&s| s >> wasted));
        shifted.as_slice()
    } else {
        x
    };
    best = Plan {
        kind: Kind::Verbatim,
        wasted,
        depth,
        parts: Partitions::default(),
        bits: header + n as u64 * u64::from(depth),
    };
    residual.resize(n, 0);
    trial.resize(n, 0);
    let mut parts = Partitions::default();
    let mut consider = |kind: Kind, order: usize, trial: &mut Vec<i32>| {
        let coded = rice::choose(trial, order, tools.max_partition_order, &mut parts);
        let bits = header + order as u64 * u64::from(depth) + coded;
        if bits < best.bits {
            best = Plan {
                kind,
                wasted,
                depth,
                parts,
                bits,
            };
            std::mem::swap(trial, residual);
        }
    };
    // Fixed predictors need a few samples before the first they predict.
    if n > 4 {
        let sums = residual::fixed_sums(x, 4, depth);
        let order = (0..5).min_by_key(|&o| sums.get(o).copied()).unwrap_or(0);
        if residual::fixed(x, order, trial) {
            consider(Kind::Fixed(order), order, trial);
        }
    }
    best
}

/// Writes the subframe `plan` describes for the samples `x`, whose residual is `residual`.
pub(crate) fn write(w: &mut BitWriter, x: &[i32], plan: &Plan, residual: &[i32]) {
    let (kind, order) = match plan.kind {
        Kind::Constant(_) => (0, 0),
        Kind::Verbatim => (1, 0),
        Kind::Fixed(order) => (8 + order as u64, order),
    };
    let wasted = plan.wasted;
    w.put(kind, 7);
    if wasted > 0 {
        w.put(1, 1);
        w.unary(u64::from(wasted - 1));
    } else {
        w.put(0, 1);
    }
    let depth = plan.depth;
    let samples = |w: &mut BitWriter, from: &[i32]| {
        for &s in from {
            w.put_signed(i64::from(s >> wasted), depth);
        }
    };
    match plan.kind {
        Kind::Constant(v) => w.put_signed(i64::from(v), depth),
        Kind::Verbatim => samples(w, x),
        Kind::Fixed(_) => {
            samples(w, x.get(..order).unwrap_or_default());
            rice::write(w, residual, order, &plan.parts);
        }
    }
}

#[cfg(test)]
mod tests;
