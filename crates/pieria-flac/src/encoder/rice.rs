//! The coded residual (RFC 9639, 9.2.7): the residuals split into 2^order partitions, each
//! with its own Rice parameter, or written as plain numbers of a set size where that's smaller
//! (an escaped partition).
//!
//! The search works on each partition's sum of folded residuals: with parameter `k`, a
//! partition of `count` residuals summing to `s` takes `count × (k + 1)` bits of stop bits and
//! low bits, and quotients adding up to about `(s − count × (2^k − 1) / 2) / 2^k`, as each
//! residual's low bits are half their largest value on average; the best `k` is near log2 of
//! the mean. Summing pairs of partitions gives the next order down, so the whole search costs
//! one pass over the residuals.

use crate::encoder::writer::BitWriter;

/// The highest partition order the encoder uses; RFC 9639 allows 15.
pub(crate) const MAX_ORDER: u32 = 8;

/// Partitions at [`MAX_ORDER`].
const MAX_PARTITIONS: usize = 1 << MAX_ORDER;

/// Marks a partition code as escaped; the low five bits are the size of its numbers.
const ESCAPED: u8 = 0x80;

/// How a residual is coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Partitions {
    /// The coding method: 0 for 4-bit Rice parameters, 1 for 5-bit.
    method: u8,
    /// The partition order.
    order: u32,
    /// Each partition's Rice parameter, or [`ESCAPED`] and its numbers' size.
    codes: [u8; MAX_PARTITIONS],
}

impl Default for Partitions {
    fn default() -> Self {
        Self {
            method: 0,
            order: 0,
            codes: [0; MAX_PARTITIONS],
        }
    }
}

/// Folds a residual as Rice codes take it: twice its value, or twice its size less one if
/// negative.
#[inline(always)]
fn fold(r: i32) -> u32 {
    (r.wrapping_shl(1) ^ (r >> 31)) as u32
}

/// The sum of `part`'s folded residuals, and the largest. Eight run side by side, so that
/// vector units take them.
fn stats(part: &[i32]) -> (u64, u32) {
    let (chunks, rest) = part.as_chunks::<8>();
    let mut sums = [0u64; 8];
    let mut peaks = [0u32; 8];
    for chunk in chunks {
        for ((s, m), &r) in sums.iter_mut().zip(peaks.iter_mut()).zip(chunk) {
            let u = fold(r);
            *s += u64::from(u);
            *m = (*m).max(u);
        }
    }
    let tail = rest.iter().map(|&r| fold(r));
    let sum = sums.iter().sum::<u64>() + tail.clone().map(u64::from).sum::<u64>();
    let peak = peaks.into_iter().chain(tail).max().unwrap_or(0);
    (sum, peak)
}

/// About how many bits coding `residual` (from index `order` on) takes, at one partition
/// order, up to 4 and `max_order`: a quick way to compare predictors before choosing the
/// partitions of the best.
pub(crate) fn quick(residual: &[i32], order: usize, max_order: u32) -> u64 {
    let n = residual.len();
    let level = top_order(n, order, max_order.min(4));
    let per = n >> level;
    (0..1usize << level)
        .map(|i| {
            let from = if i == 0 { order } else { i * per };
            let part = residual.get(from..(i + 1) * per).unwrap_or_default();
            let (sum, peak) = stats(part);
            let count = part.len() as u64;
            let narrow = partition(count, sum, peak, 0).0;
            narrow.min(partition(count, sum, peak, 1).0)
        })
        .sum()
}

/// The highest partition order up to `max_order` for a block of `n` and a predictor of
/// `order`: the partitions must divide the block, and each must be longer than the warm-up,
/// which the first leaves out (RFC 9639, 9.2.7).
fn top_order(n: usize, order: usize, max_order: u32) -> u32 {
    let mut top = max_order.min(MAX_ORDER);
    while top > 0 && (!n.is_multiple_of(1 << top) || n >> top <= order) {
        top -= 1;
    }
    top
}

/// Chooses how to code `residual` (as long as the block; the first `order` entries are the
/// predictor's warm-up and aren't coded), with partition orders up to `max_order`, into `out`.
/// Gives about how many bits the coded residual takes, the method and order fields included.
pub(crate) fn choose(residual: &[i32], order: usize, max_order: u32, out: &mut Partitions) -> u64 {
    let n = residual.len();
    let top = top_order(n, order, max_order);
    let mut sums = [0u64; MAX_PARTITIONS];
    let mut peaks = [0u32; MAX_PARTITIONS];
    let per = n >> top;
    for (i, (sum, peak)) in sums.iter_mut().zip(peaks.iter_mut()).enumerate() {
        if i >= 1 << top {
            break;
        }
        let from = if i == 0 { order } else { i * per };
        let part = residual.get(from..(i + 1) * per).unwrap_or_default();
        (*sum, *peak) = stats(part);
    }
    // 5-bit parameters only pay where a partition wants one above 14, so where its mean is at
    // least 2^14; a pair's mean lies between its halves', so the top order tells.
    let wide = sums
        .iter()
        .take(1 << top)
        .enumerate()
        .any(|(i, &s)| s >> 14 >= (per - if i == 0 { order } else { 0 }) as u64);
    let methods: &[u8] = if wide { &[0, 1] } else { &[0] };
    let mut best = u64::MAX;
    let mut codes = [0u8; MAX_PARTITIONS];
    for level in (0..=top).rev() {
        let parts = 1usize << level;
        let per = n >> level;
        for &method in methods {
            let mut bits = 0u64;
            let rows = sums.iter().zip(&peaks).zip(codes.iter_mut()).take(parts);
            for (i, ((&s, &m), code)) in rows.enumerate() {
                let count = (per - if i == 0 { order } else { 0 }) as u64;
                let (b, c) = partition(count, s, m, method);
                bits += b;
                *code = c;
            }
            if bits < best {
                best = bits;
                out.method = method;
                out.order = level;
                out.codes = codes;
            }
        }
        // The next order down: each partition is a pair of these.
        for i in 0..parts / 2 {
            let pair = |v: &[u64]| {
                v.get(2 * i).copied().unwrap_or(0) + v.get(2 * i + 1).copied().unwrap_or(0)
            };
            let s = pair(&sums);
            let m = peaks
                .get(2 * i)
                .copied()
                .unwrap_or(0)
                .max(peaks.get(2 * i + 1).copied().unwrap_or(0));
            if let (Some(to_s), Some(to_m)) = (sums.get_mut(i), peaks.get_mut(i)) {
                (*to_s, *to_m) = (s, m);
            }
        }
    }
    best.saturating_add(6)
}

/// The bits a partition of `count` residuals takes, whose folded values sum to `sum` and peak
/// at `peak`, with `method`'s parameter size; and its code.
fn partition(count: u64, sum: u64, peak: u32, method: u8) -> (u64, u8) {
    let (parameter_bits, max_k) = if method == 0 { (4, 14) } else { (5, 30) };
    if count == 0 {
        return (parameter_bits, 0);
    }
    // log2 of the mean, give or take one, from the sizes of the sum and the count.
    let guess = count.leading_zeros().saturating_sub(sum.leading_zeros());
    let mut best = (u64::MAX, 0u8);
    for k in guess.saturating_sub(2).min(max_k)..=(guess + 1).min(max_k) {
        // Each residual's low k bits are about half 2^k - 1 on average, and don't count
        // towards its quotient.
        let low = (count * ((1 << k) - 1)) / 2;
        let bits = count * u64::from(k + 1) + (sum.saturating_sub(low) >> k);
        if bits < best.0 {
            best = (bits, k as u8);
        }
    }
    // Numbers of `size` bits hold every residual: the folded peak halved needs one bit fewer.
    let size = if peak == 0 {
        0
    } else {
        33 - (peak >> 1).leading_zeros()
    };
    if size <= 31 {
        let bits = 5 + count * u64::from(size);
        if bits < best.0 {
            best = (bits, ESCAPED | size as u8);
        }
    }
    (best.0.saturating_add(parameter_bits), best.1)
}

/// Writes `residual` (from index `order` on) as `parts` says.
pub(crate) fn write(w: &mut BitWriter, residual: &[i32], order: usize, parts: &Partitions) {
    let (parameter_bits, escape) = if parts.method == 0 { (4, 15) } else { (5, 31) };
    w.put(u64::from(parts.method), 2);
    w.put(u64::from(parts.order), 4);
    let per = residual.len() >> parts.order;
    for (i, &code) in parts.codes.iter().enumerate().take(1 << parts.order) {
        let from = if i == 0 { order } else { i * per };
        let part = residual.get(from..(i + 1) * per).unwrap_or_default();
        if code & ESCAPED != 0 {
            let size = u32::from(code & 0x1F);
            w.put(escape, parameter_bits);
            w.put(u64::from(size), 5);
            for &r in part {
                w.put_signed(i64::from(r), size);
            }
        } else {
            w.put(u64::from(code), parameter_bits);
            w.rice(part, u32::from(code));
        }
    }
}

#[cfg(test)]
mod tests;
