//! Encoding one element of a frame (`docs/observations/alac-frames.md`): a channel or a pair,
//! compressed (low bits apart, a pair mixed, each channel predicted and its residuals
//! entropy-coded) or, where that would take more bits, escaped (the samples whole).

use crate::predict::Predictor;
use crate::rice::Coder;

use super::analysis::{self, Scratch};
use super::predict::{residuals, residuals_2_4_8};
use super::rice::code;
use super::writer::BitWriter;

/// The entropy coder's settings every encoder observed writes, with the history factor of 4
/// (quarters) that leaves `pb` as it is.
pub(crate) const CODER: Coder = Coder {
    pb: 40,
    mb: 10,
    kb: 14,
};
const FACTOR: u32 = 4;

/// The largest predictor shift tried: the largest that keeps the coefficients within 16 bits
/// is used, up to this.
const SHIFT: u32 = 15;
/// The first difference's shift, so its one coefficient is 512, as Apple's encoder writes
/// shifts.
const FIRST_SHIFT: u32 = 9;
/// The orders tried for each channel.
const ORDERS: [usize; 3] = [2, 4, 8];
const MAX_ORDER: usize = 8;

/// An element header's bits, without a length.
const HEADER_BITS: u64 = 23;

/// A pair's mix: the shift, and the weights tried with it, 0 meaning unmixed.
const MIX_SHIFT: u32 = 2;
const MIX_WEIGHTS: [i32; 5] = [0, 1, 2, 3, 4];

/// What one element is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shape {
    /// The element's tag: 0 for a channel, 1 for a pair.
    pub(crate) tag: u32,
    /// Its instance among the frame's elements of that tag.
    pub(crate) instance: u32,
    /// The stream's bit depth: 16, 20, 24 or 32.
    pub(crate) depth: u32,
    /// The frame's samples per channel, and whether that is short of the setup's.
    pub(crate) len: usize,
    pub(crate) sized: bool,
}

/// One channel's chosen predictor and its residuals.
#[derive(Debug, Default)]
struct Coded {
    predictor: Predictor,
    residuals: Vec<i32>,
}

/// Room for an element's work, kept from frame to frame.
#[derive(Debug, Default)]
pub(crate) struct Work {
    /// The channels' bits above their low bits, then mixed: one or two of `len` each.
    high: [Vec<i32>; 2],
    /// The low bits, a channel's after the other's.
    low: Vec<i32>,
    coded: [Coded; 2],
    /// Each order's residuals as it's tried.
    trials: [Vec<i32>; 3],
    scratch: Scratch,
}

/// Low bytes kept apart from prediction for a bit depth, as both encoders observed keep them.
fn low_bytes(depth: u32) -> u32 {
    match depth {
        24 => 1,
        32 => 2,
        _ => 0,
    }
}

impl Work {
    /// Writes the element whose channels are `channels` (one or two of `shape.len` samples).
    pub(crate) fn encode(&mut self, channels: [&[i32]; 2], shape: Shape, out: &mut BitWriter) {
        let width = if shape.tag == 1 { 2 } else { 1 };
        let n = shape.len;
        let low_bits = 8 * low_bytes(shape.depth);
        let bits = shape.depth - low_bits + width - 1;
        self.split(channels, width as usize, low_bits, n);
        let (mix_shift, mix) = if width == 2 { self.mix(n) } else { (0, 0) };
        for c in 0..width as usize {
            self.predict(c, bits, n);
        }
        let header = |out: &mut BitWriter, low: u32, escape: bool| {
            out.put(shape.tag, 3);
            out.put(shape.instance, 4);
            out.put(0, 12);
            out.put(u32::from(shape.sized), 1);
            out.put(low, 2);
            out.put(u32::from(escape), 1);
            if shape.sized {
                out.put(n as u32, 32);
            }
        };
        let start = out.len_bits();
        header(out, low_bytes(shape.depth), false);
        out.put(mix_shift, 8);
        out.put(mix as u32, 8);
        for coded in self.coded.iter().take(width as usize) {
            let p = &coded.predictor;
            out.put(0, 4);
            out.put(p.shift, 4);
            out.put(FACTOR, 3);
            out.put(p.order as u32, 5);
            for &c in p.coefficients.iter().take(p.order).rev() {
                out.put(c as u32, 16);
            }
        }
        if low_bits > 0 {
            for i in 0..n {
                for c in 0..width as usize {
                    let l = self.low.get(c * n + i).copied().unwrap_or(0);
                    out.put(l as u32, low_bits);
                }
            }
        }
        for coded in self.coded.iter().take(width as usize) {
            code(
                coded.residuals.get(..n).unwrap_or_default(),
                bits,
                CODER,
                out,
            );
        }
        // The samples whole, where they take fewer bits.
        let escaped = u64::from(shape.depth) * u64::from(width) * n as u64;
        if out.len_bits() - start > escaped + HEADER_BITS {
            out.truncate(start);
            // ffmpeg's decoder refuses an escaped 32-bit pair whose header has no low bytes,
            // and Apple's misreads escaped elements that have them otherwise.
            let low = if width == 2 && shape.depth == 32 {
                2
            } else {
                0
            };
            header(out, low, true);
            for i in 0..n {
                for ch in channels.iter().take(width as usize) {
                    out.put(ch.get(i).map_or(0, |&s| s as u32), shape.depth);
                }
            }
        }
    }

    /// Splits each channel into its high bits and its low `low_bits`.
    fn split(&mut self, channels: [&[i32]; 2], width: usize, low_bits: u32, n: usize) {
        self.low.resize(2 * n, 0);
        let mask = (1i32 << low_bits) - 1;
        for (c, (high, from)) in self.high.iter_mut().zip(channels).take(width).enumerate() {
            high.clear();
            high.extend(from.iter().map(|&s| s >> low_bits));
            if low_bits > 0 {
                let low = self.low.get_mut(c * n..(c + 1) * n).unwrap_or_default();
                for (l, &s) in low.iter_mut().zip(from) {
                    *l = s & mask;
                }
            }
        }
    }

    /// Mixes a pair in place with the weight whose two channels look cheapest: `u` the right
    /// channel plus the weighted difference, `v` the difference, as the decoder undoes it.
    /// Each candidate is judged by its channels' second differences, summed, the weighted sum
    /// taken without its rounding.
    fn mix(&mut self, n: usize) -> (u32, i32) {
        let [left, right] = &mut self.high;
        let n = n.min(left.len()).min(right.len());
        // Four times each candidate's cost: unmixed, then weights 1 to 4.
        let mut costs = [0u64; 5];
        for i in 2..n {
            let second = |s: &[i32]| {
                let at = |j: usize| i64::from(s.get(j).copied().unwrap_or(0));
                at(i) - 2 * at(i - 1) + at(i - 2)
            };
            let (l, r) = (second(left), second(right));
            let v = l - r;
            let unmixed = (l.unsigned_abs() + r.unsigned_abs()) * 4;
            let dv = v.unsigned_abs() * 4;
            costs[0] += unmixed;
            for (w, cost) in (1i64..).zip(costs.iter_mut().skip(1)) {
                *cost += (4 * r + w * v).unsigned_abs() + dv;
            }
        }
        let (mut best, mut weight) = (u64::MAX, 0);
        for (cost, w) in costs.into_iter().zip(MIX_WEIGHTS) {
            if cost < best {
                (best, weight) = (cost, w);
            }
        }
        if weight == 0 {
            return (0, 0);
        }
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let v = l.wrapping_sub(*r);
            *l = r.wrapping_add(v.wrapping_mul(weight) >> MIX_SHIFT);
            *r = v;
        }
        (MIX_SHIFT, weight)
    }

    /// Finds channel `c`'s most promising predictor among the orders tried, judged by its
    /// residuals' sizes, and keeps its residuals.
    fn predict(&mut self, c: usize, bits: u32, n: usize) {
        let (Some(x), Some(coded)) = (self.high.get(c), self.coded.get_mut(c)) else {
            return;
        };
        coded.residuals.resize(n, 0);
        let analysis = analysis::analyse(x, MAX_ORDER, &mut self.scratch);
        let starts = ORDERS.map(|order| {
            analysis
                .as_ref()
                .and_then(|a| a.predictor(order, SHIFT))
                .unwrap_or_else(|| first_difference(order))
        });
        for trial in &mut self.trials {
            trial.resize(n, 0);
        }
        let mut ends = starts;
        let [p2, p4, p8] = &mut ends;
        let [t2, t4, t8] = &mut self.trials;
        // All three at once where the analysis reached order 8, else one at a time.
        let together = residuals_2_4_8(
            x,
            [&mut *p2, &mut *p4, &mut *p8],
            bits,
            [&mut *t2, &mut *t4, &mut *t8],
        );
        let costs = together.unwrap_or_else(|| {
            [(p2, t2), (p4, t4), (p8, t8)].map(|(p, t)| residuals(x, p, bits, t))
        });
        let mut best = u64::MAX;
        for ((cost, start), trial) in costs.into_iter().zip(starts).zip(&mut self.trials) {
            let cost = cost + 16 * start.order as u64;
            if cost < best {
                best = cost;
                coded.predictor = start;
                std::mem::swap(&mut coded.residuals, trial);
            }
        }
    }
}

/// The predictor that takes each sample as the one before, for a channel with nothing to
/// analyse.
fn first_difference(order: usize) -> Predictor {
    let mut p = Predictor {
        order,
        shift: FIRST_SHIFT,
        ..Predictor::default()
    };
    if let Some(newest) = p.coefficients.get_mut(order - 1) {
        *newest = 1 << FIRST_SHIFT;
    }
    p
}
