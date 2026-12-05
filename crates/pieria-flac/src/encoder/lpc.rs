//! Working out linear predictors (RFC 9639, 9.2.6, and its informative notes on encoding): the
//! block through a window, its autocorrelation, the Levinson-Durbin recursion for the
//! predictors of every order up to the highest, and their coefficients rounded to integers of a
//! set precision with a shift.

/// The highest order RFC 9639 allows.
pub(crate) const MAX_ORDER: usize = 32;

/// A linear predictor as a subframe stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Predictor {
    /// The order, 1 to 32.
    pub(crate) order: usize,
    /// Bits per coefficient, 1 to 15.
    pub(crate) precision: u32,
    /// How far the summed products are shifted right, 0 to 15.
    pub(crate) shift: u32,
    /// The coefficients, the newest sample's first; `order` of them are used.
    pub(crate) coefficients: [i32; MAX_ORDER],
}

impl Predictor {
    /// The coefficients in use.
    pub(crate) fn used(&self) -> &[i32] {
        self.coefficients.get(..self.order).unwrap_or_default()
    }
}

/// The predictors one window gives, for each order up to the highest worked out.
#[derive(Debug, Clone)]
pub(crate) struct Analysis {
    /// Order `i + 1`'s coefficients, the newest sample's first.
    coefficients: [[f64; MAX_ORDER]; MAX_ORDER],
    /// Order `i`'s prediction error, over the windowed block.
    errors: [f64; MAX_ORDER + 1],
    /// The highest order worked out.
    orders: usize,
    /// The window's energy: the sum of its weights squared.
    energy: f64,
}

/// A Tukey window worked out for one block length.
#[derive(Debug, Default)]
struct Weights {
    weights: Vec<f64>,
    /// The sum of the weights squared.
    energy: f64,
}

/// Room for the work, kept from block to block.
#[derive(Debug, Default)]
pub(crate) struct Scratch {
    windowed: Vec<f64>,
    /// The window for the last block length seen.
    window: Weights,
}

/// A Tukey window with a = 0.5 of `len` weights.
fn tukey(len: usize) -> Vec<f64> {
    let last = len.saturating_sub(1) as f64;
    // The raised cosine covers a quarter of the window at each end.
    let taper = last / 4.0;
    (0..len)
        .map(|i| {
            let from_edge = (i as f64).min(last - i as f64);
            if from_edge >= taper || taper <= 0.0 {
                1.0
            } else {
                0.5 * (1.0 - (std::f64::consts::PI * from_edge / taper).cos())
            }
        })
        .collect()
}

/// Works out the predictors of orders 1 to `max_order` for `x` seen through a Tukey window with
/// a = 0.5 (flat over its middle half, a raised cosine over each outer quarter, so the block's
/// edges don't look like a jump); none if the block is silent.
pub(crate) fn analyse(x: &[i32], max_order: usize, scratch: &mut Scratch) -> Option<Analysis> {
    let w = &mut scratch.window;
    if w.weights.len() != x.len() {
        w.weights = tukey(x.len());
        w.energy = w.weights.iter().map(|w| w * w).sum();
    }
    let energy = w.energy;
    let windowed = &mut scratch.windowed;
    windowed.clear();
    windowed.extend(x.iter().zip(&w.weights).map(|(&s, w)| f64::from(s) * w));
    let mut r = [0f64; MAX_ORDER + 1];
    let max_order = max_order
        .min(MAX_ORDER)
        .min(windowed.len().saturating_sub(1));
    autocorrelation(windowed, max_order, &mut r);
    if r[0] <= 0.0 || max_order == 0 {
        return None;
    }
    // A touch more energy at lag 0, so a block that a predictor matches exactly still gives a
    // stable recursion.
    r[0] *= 1.0 + 1e-10;
    let mut analysis = Analysis {
        coefficients: [[0.0; MAX_ORDER]; MAX_ORDER],
        errors: [0.0; MAX_ORDER + 1],
        orders: 0,
        energy,
    };
    levinson(&r, max_order, &mut analysis);
    (analysis.orders > 0).then_some(analysis)
}

/// `r[lag]` for lags 0 to `max_lag`: the sum of `x[i] × x[i + lag]`. Sixteen sums run side by
/// side, so that vector units take them and no sum waits on the one before.
fn autocorrelation(x: &[f64], max_lag: usize, r: &mut [f64; MAX_ORDER + 1]) {
    for (lag, slot) in r.iter_mut().enumerate().take(max_lag + 1) {
        let later = x.get(lag..).unwrap_or_default();
        let (a, a_rest) = later.as_chunks::<16>();
        let (b, _) = x.as_chunks::<16>();
        let mut sums = [0f64; 16];
        for (p, q) in a.iter().zip(b) {
            for ((s, &p), &q) in sums.iter_mut().zip(p).zip(q) {
                *s += p * q;
            }
        }
        // What the whole chunks left of `later`, against the samples `lag` before them.
        let earlier = x.get(a.len() * 16..).unwrap_or_default();
        let rest: f64 = a_rest.iter().zip(earlier).map(|(p, q)| p * q).sum();
        *slot = sums.iter().sum::<f64>() + rest;
    }
}

/// The Levinson-Durbin recursion: from the autocorrelation `r`, the predictor of each order up
/// to `max_order` that leaves the least error, each built from the one before.
fn levinson(r: &[f64; MAX_ORDER + 1], max_order: usize, out: &mut Analysis) {
    let mut a = [0f64; MAX_ORDER];
    let mut error = r[0];
    out.errors[0] = error;
    for i in 0..max_order {
        let next = r.get(i + 1).copied().unwrap_or(0.0);
        let lags = r.get(1..=i).unwrap_or_default().iter().rev();
        let predicted: f64 = a.iter().take(i).zip(lags).map(|(c, r)| c * r).sum();
        let k = (next - predicted) / error;
        if !k.is_finite() || k.abs() >= 1.0 {
            break;
        }
        let before = a;
        let (newer, rest) = a.split_at_mut(i);
        for (c, (&b, &mirror)) in newer
            .iter_mut()
            .zip(before.iter().zip(before.iter().take(i).rev()))
        {
            *c = b - k * mirror;
        }
        if let Some(c) = rest.first_mut() {
            *c = k;
        }
        error *= 1.0 - k * k;
        if let (Some(to), Some(e)) = (out.coefficients.get_mut(i), out.errors.get_mut(i + 1)) {
            *to = a;
            *e = error;
        }
        out.orders = i + 1;
        if error <= 0.0 {
            break;
        }
    }
}

impl Analysis {
    /// Up to `count` orders, the most promising first, for a block of `n` samples of `depth`
    /// bits and coefficients of `precision` bits: each order's error says about how many bits
    /// a residual takes, and each order costs a warm-up sample and a coefficient more.
    pub(crate) fn best_orders(
        &self,
        n: usize,
        depth: u32,
        precision: u32,
        count: usize,
        out: &mut [usize; MAX_ORDER],
    ) -> usize {
        let mut scored = [(f64::MAX, 0usize); MAX_ORDER];
        let energy = self.energy.max(f64::MIN_POSITIVE);
        for (order, slot) in (1..=self.orders).zip(scored.iter_mut()) {
            let error = self.errors.get(order).copied().unwrap_or(0.0);
            let variance = (error / energy).max(1.0);
            let per_sample = 0.5 * variance.log2() + 1.0;
            let samples = n.saturating_sub(order) as f64;
            let overhead = (order as u32 * (depth + precision)) as f64;
            *slot = (samples * per_sample + overhead, order);
        }
        let scored = scored.get_mut(..self.orders).unwrap_or_default();
        scored.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut taken = 0;
        for (slot, &(_, order)) in out.iter_mut().zip(scored.iter()).take(count) {
            *slot = order;
            taken += 1;
        }
        taken
    }

    /// The predictor of `order`, its coefficients rounded to `precision` bits.
    pub(crate) fn quantize(&self, order: usize, precision: u32) -> Option<Predictor> {
        let coefficients = self.coefficients.get(order.checked_sub(1)?)?.get(..order)?;
        quantize(coefficients, precision)
    }
}

/// `coefficients` as integers of `precision` bits, 1 to 15, with the largest shift (up to 15,
/// what the subframe's 5-bit signed field holds) that keeps the largest within them. Each
/// coefficient's rounding error is carried into the next, so the errors don't add up.
fn quantize(coefficients: &[f64], precision: u32) -> Option<Predictor> {
    let order = coefficients.len();
    let largest = coefficients.iter().fold(0f64, |m, c| m.max(c.abs()));
    if order == 0 || order > MAX_ORDER || !largest.is_finite() || largest <= 0.0 {
        return None;
    }
    let precision = precision.clamp(1, 15);
    let top = (1i32 << (precision - 1)) - 1;
    // The largest coefficient is below 2^(log + 1), so shifting by precision - 2 - log keeps it
    // below 2^(precision - 1).
    let log = largest.log2().floor() as i32;
    let shift = (precision as i32 - 2 - log).clamp(0, 15) as u32;
    let scale = f64::from(1u32 << shift);
    let mut out = Predictor {
        order,
        precision,
        shift,
        coefficients: [0; MAX_ORDER],
    };
    let mut carried = 0.0;
    for (to, &c) in out.coefficients.iter_mut().zip(coefficients) {
        let wanted = c * scale + carried;
        let rounded = wanted.round();
        // Only the rounding is carried: a coefficient cut to fit would carry its whole excess.
        carried = wanted - rounded;
        let rounded = rounded.clamp(f64::from(-top - 1), f64::from(top));
        *to = rounded as i32;
    }
    Some(out)
}

#[cfg(test)]
mod tests;
