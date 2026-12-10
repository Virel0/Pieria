//! Temporal noise shaping: a filter run up a window's lines, whose inverse the decoder runs after
//! dequantizing (`docs/observations/aac-tables.md`, "Temporal noise shaping"), so that the
//! quantization noise comes out shaped in time like the signal: loud where the window is loud,
//! quiet where it is quiet. Where a window's lines predict each other well (a sharp rise or fall
//! inside it), the lines are replaced by what the prediction leaves, each band's allowed noise
//! scaled down with its energy, so the noise keeps each band's signal-to-noise ratio.
//!
//! The filter is found by the autocorrelation method over the lines from about 1.4 kHz to the
//! highest band the rate lets a filter reach, its reflection coefficients rounded to the 4-bit
//! table; it is kept where its rounded coefficients leave the lines at most `GAIN` of their
//! energy. Filters run up the lines, so where the decoder stops them, at the frame's coded bands,
//! it has filtered the same lines from the same start.

use crate::tables::TNS_4;
use crate::tns::predictor;

use super::writer::Writer;

/// The longest filter written: long windows allow 12, short ones 7.
pub(crate) const MAX_ORDER: usize = 12;
const SHORT_ORDER: usize = 7;

/// Kept where the prediction leaves at most this share of the lines' energy (4.6 dB of gain).
const GAIN: f32 = 0.35;

/// Where the filtered lines start, hertz: below it, a window's few lines say little about its
/// shape in time.
const START_HZ: f64 = 1400.0;

/// One window's filter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    /// Bands it covers, counted down from the window's band count, as the decoder counts them.
    pub(crate) length: u8,
    /// The window's band it starts at (not written: the decoder counts from the length).
    pub(crate) first: u8,
    pub(crate) order: u8,
    /// Each coefficient's index in the 4-bit table, -8 to 7.
    pub(crate) indexes: [i8; MAX_ORDER],
}

impl Filter {
    /// Whether every index fits three bits, so the indexes are written one bit shorter.
    fn compressed(&self) -> bool {
        self.used().iter().all(|&i| (-4..4).contains(&i))
    }

    fn used(&self) -> &[i8] {
        self.indexes
            .get(..usize::from(self.order))
            .unwrap_or_default()
    }

    /// Its bits after the window's filter count: the resolution, length, order, direction,
    /// compression and the indexes.
    fn bits(&self, short: bool) -> u32 {
        let width = if self.compressed() { 3 } else { 4 };
        let (length, order) = if short { (4, 3) } else { (6, 5) };
        1 + length + order + 2 + width * u32::from(self.order)
    }
}

/// A channel's filters, one at most in each window (only the first in a long window).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Shaping {
    pub(crate) filters: [Option<Filter>; 8],
}

impl Shaping {
    /// Whether any window has a filter.
    pub(crate) fn any(&self) -> bool {
        self.filters.iter().any(Option::is_some)
    }

    /// The filters that reach a band below `max_sfb`. The decoder stops a filter at max_sfb, so
    /// one that starts at or above it filters nothing there: only its bits would go out, and
    /// they could take a frame whose bands all came out zero past its budget.
    pub(crate) fn below(&self, max_sfb: usize) -> Self {
        let mut out = *self;
        for f in &mut out.filters {
            if f.is_some_and(|f| usize::from(f.first) >= max_sfb) {
                *f = None;
            }
        }
        out
    }

    /// The bits of its data after the flag, which [`crate::encoder::channel`] counts.
    pub(crate) fn bits(&self, short: bool) -> u32 {
        if !self.any() {
            return 0;
        }
        let windows = if short { 8 } else { 1 };
        let count_bits = if short { 1 } else { 2 };
        self.filters
            .iter()
            .take(windows)
            .map(|f| count_bits + f.map_or(0, |f| f.bits(short)))
            .sum()
    }

    /// Writes the flag and, if set, the data.
    pub(crate) fn write(&self, w: &mut Writer, short: bool) {
        w.put(u32::from(self.any()), 1);
        if !self.any() {
            return;
        }
        let windows = if short { 8 } else { 1 };
        let (count_bits, length_bits, order_bits) = if short { (1, 4, 3) } else { (2, 6, 5) };
        for filter in self.filters.iter().take(windows) {
            let Some(f) = filter else {
                w.put(0, count_bits);
                continue;
            };
            w.put(1, count_bits);
            // The 4-bit table.
            w.put(1, 1);
            w.put(u32::from(f.length), length_bits);
            w.put(u32::from(f.order), order_bits);
            // Up the lines.
            w.put(0, 1);
            let compressed = f.compressed();
            w.put(u32::from(compressed), 1);
            let width = if compressed { 3 } else { 4 };
            for &i in f.used() {
                w.put(i as u32 & ((1 << width) - 1), width);
            }
        }
    }
}

/// The lines a window's filter may cover: from the band at `START_HZ` (of `ranges`, a window's
/// bands, `lines` of them up to the Nyquist frequency at `rate`) to the first of `limit` (the
/// rate's reach) and `top` (the bands kept); gives the first band, the band after the last, and
/// the length to write.
pub(crate) fn reach(
    ranges: &[(usize, usize)],
    rate: f64,
    lines: usize,
    limit: usize,
    top: usize,
) -> Option<(usize, usize, u8)> {
    let start_line = (START_HZ / (rate / 2.0) * lines as f64).ceil() as usize;
    let first = ranges.iter().position(|r| r.0 >= start_line)?;
    let end = limit.min(top).min(ranges.len());
    let length = u8::try_from(ranges.len() - first).ok()?;
    (end > first + 1).then_some((first, end, length))
}

/// Finds and runs a filter over `lines` (one window's, the covered part, from band `first`), if
/// one pays: gives it, with `length` and the lines replaced by what the prediction leaves.
pub(crate) fn shape(lines: &mut [f32], (first, length): (u8, u8), short: bool) -> Option<Filter> {
    let most = if short { SHORT_ORDER } else { MAX_ORDER };
    let order = most.min(lines.len() / 4);
    if order == 0 {
        return None;
    }
    let mut r = [0.0f64; MAX_ORDER + 1];
    for (lag, slot) in r.iter_mut().enumerate().take(order + 1) {
        *slot = f64::from(dot(lines, lines.get(lag..).unwrap_or_default()));
    }
    let energy = r[0];
    if energy <= 1e-12 {
        return None;
    }
    // A slight lag window keeps the filter from following single lines.
    for (lag, slot) in r.iter_mut().enumerate().skip(1) {
        *slot *= (-0.5 * (0.02 * lag as f64).powi(2)).exp();
    }
    let (reflection, error) = levinson(&r, order)?;
    // Rounding the coefficients only leaves more: a filter that pays too little before
    // rounding is let go without running it.
    if error > f64::from(GAIN) * energy {
        return None;
    }
    let mut filter = Filter {
        length,
        first,
        order: 0,
        indexes: [0; MAX_ORDER],
    };
    for (slot, &k) in filter.indexes.iter_mut().zip(reflection.iter().take(order)) {
        *slot = nearest(k as f32);
    }
    filter.order = filter
        .indexes
        .iter()
        .rposition(|&i| i != 0)
        .map_or(0, |p| p as u8 + 1);
    if filter.order == 0 {
        return None;
    }
    let mut residual = [0.0f32; 1024];
    let residual = residual.get_mut(..lines.len())?;
    run(&filter, lines, residual);
    let left: f64 = residual.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
    if left > f64::from(GAIN) * energy {
        return None;
    }
    lines.copy_from_slice(residual);
    Some(filter)
}

/// The reflection coefficients of the predictor of order `order` from autocorrelation `r`, by
/// the Levinson-Durbin recursion, in the sign the decoder's filter takes them, and the energy the
/// predictor leaves.
fn levinson(r: &[f64; MAX_ORDER + 1], order: usize) -> Option<([f64; MAX_ORDER], f64)> {
    let mut a = [0.0f64; MAX_ORDER + 1];
    let mut k = [0.0f64; MAX_ORDER];
    let mut error = r[0];
    for m in 1..=order {
        let mut acc = r.get(m).copied()?;
        for i in 1..m {
            acc += a.get(i).copied()? * r.get(m - i).copied()?;
        }
        let km = -acc / error;
        let before = a;
        for i in 1..m {
            *a.get_mut(i)? += km * before.get(m - i).copied()?;
        }
        *a.get_mut(m)? = km;
        *k.get_mut(m - 1)? = km;
        error *= 1.0 - km * km;
        if error <= 0.0 {
            return None;
        }
    }
    Some((k, error))
}

/// The 4-bit table's index nearest coefficient `k`.
fn nearest(k: f32) -> i8 {
    let (at, _) = TNS_4
        .iter()
        .enumerate()
        .fold((8usize, f32::MAX), |(best, d), (i, &c)| {
            let now = (c - k).abs();
            if now < d { (i, now) } else { (best, d) }
        });
    at as i8 - 8
}

/// Runs `filter`'s analysis filter up `lines` into `out`: what the decoder's synthesis turns
/// back into the lines, x(n) = y(n) + a1 y(n - 1) + ...
fn run(filter: &Filter, lines: &[f32], out: &mut [f32]) {
    let mut k = [0.0f32; MAX_ORDER];
    for (k, &i) in k.iter_mut().zip(filter.used()) {
        *k = TNS_4.get((i + 8) as usize).copied().unwrap_or(0.0);
    }
    let a = predictor(k.get(..filter.used().len()).unwrap_or_default());
    for (n, o) in out.iter_mut().enumerate() {
        let mut x = lines.get(n).copied().unwrap_or(0.0);
        for (i, &ai) in a.iter().enumerate() {
            if let Some(&y) = n.checked_sub(i + 1).and_then(|j| lines.get(j)) {
                x += ai * y;
            }
        }
        *o = x;
    }
}

/// The sum of the products of `a` and `b` over the shorter, in eight running sums the compiler
/// can keep in vector registers.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (a, b) = (
        a.get(..n).unwrap_or_default(),
        b.get(..n).unwrap_or_default(),
    );
    let mut sums = [0.0f32; 8];
    let (whole, rest) = a.as_chunks::<8>();
    let (other, other_rest) = b.as_chunks::<8>();
    for (x, y) in whole.iter().zip(other) {
        for ((s, &x), &y) in sums.iter_mut().zip(x).zip(y) {
            *s += x * y;
        }
    }
    let tail: f32 = rest.iter().zip(other_rest).map(|(&x, &y)| x * y).sum();
    sums.iter().sum::<f32>() + tail
}

#[cfg(test)]
mod tests;
