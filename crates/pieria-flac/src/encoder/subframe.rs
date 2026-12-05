//! Choosing and writing one subframe (RFC 9639, 9.2): wasted bits taken off, then the smallest
//! of a constant, verbatim samples, a fixed predictor and the linear predictors the level asks
//! for, judged by the bits each would take.

use crate::encoder::lpc::{self, MAX_ORDER, Predictor};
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
    /// A linear predictor.
    Lpc(Predictor),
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
    /// The best linear predictor's residual so far.
    candidate: Vec<i32>,
    lpc: lpc::Scratch,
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
    let peak = low.unsigned_abs().max(high.unsigned_abs()) >> wasted;
    let depth = depth - wasted;
    let header = 8 + u64::from(wasted);
    let Analyzer {
        shifted,
        trial,
        candidate,
        lpc,
    } = a;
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
    candidate.resize(n, 0);
    let mut parts = Partitions::default();
    let mut consider = |kind: Kind, order: usize, extra: u64, trial: &mut Vec<i32>| {
        let coded = rice::choose(trial, order, tools.max_partition_order, &mut parts);
        let bits = header + order as u64 * u64::from(depth) + extra + coded;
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
            consider(Kind::Fixed(order), order, 0, trial);
        }
    }
    if let Some(p) = best_lpc(x, depth, peak, tools, lpc, trial, candidate) {
        let extra = 4 + 5 + p.order as u64 * u64::from(p.precision);
        consider(Kind::Lpc(p), p.order, extra, candidate);
    }
    best
}

/// The linear predictor the level's order and precision search finds best for `x`, samples of
/// `depth` bits peaking at `peak`, judged by a quick look at the bits its residual takes; its
/// residual is left in `best`.
fn best_lpc(
    x: &[i32],
    depth: u32,
    peak: u32,
    tools: &Tools,
    scratch: &mut lpc::Scratch,
    trial: &mut Vec<i32>,
    best: &mut Vec<i32>,
) -> Option<Predictor> {
    let n = x.len();
    let max_order = tools.max_lpc_order.min(n.saturating_sub(1) / 2);
    let first = *tools.precisions.first()?;
    let analysis = lpc::analyse(x, max_order, scratch)?;
    let mut orders = [0usize; MAX_ORDER];
    let tried = analysis.best_orders(n, depth, first, tools.orders, &mut orders);
    let mut found: Option<(Predictor, u64)> = None;
    for &order in orders.iter().take(tried) {
        for &precision in tools.precisions {
            let Some(p) = analysis.quantize(order, precision) else {
                continue;
            };
            if !residual::lpc(x, p.used(), p.shift, peak, trial) {
                continue;
            }
            let overhead = order as u64 * u64::from(depth + p.precision);
            let bits = overhead + rice::quick(trial, order, tools.max_partition_order);
            if found.is_none_or(|(_, least)| bits < least) {
                found = Some((p, bits));
                std::mem::swap(trial, best);
            }
        }
    }
    found.map(|(p, _)| p)
}

/// Writes the subframe `plan` describes for the samples `x`, whose residual is `residual`.
pub(crate) fn write(w: &mut BitWriter, x: &[i32], plan: &Plan, residual: &[i32]) {
    let (kind, order) = match plan.kind {
        Kind::Constant(_) => (0, 0),
        Kind::Verbatim => (1, 0),
        Kind::Fixed(order) => (8 + order as u64, order),
        Kind::Lpc(p) => (31 + p.order as u64, p.order),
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
        Kind::Lpc(p) => {
            samples(w, x.get(..order).unwrap_or_default());
            w.put(u64::from(p.precision - 1), 4);
            w.put_signed(i64::from(p.shift), 5);
            for &c in p.used() {
                w.put_signed(i64::from(c), p.precision);
            }
            rice::write(w, residual, order, &plan.parts);
        }
    }
}

#[cfg(test)]
mod tests;
