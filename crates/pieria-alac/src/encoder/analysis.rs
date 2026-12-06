//! Starting coefficients for ALAC's predictor, worked out by linear prediction.
//!
//! The predictor guesses each sample from the `n` before it, each taken relative to the one
//! before those, `t`: `x̂ = t + Σ c[j] · (x[i - 1 - j] - t)`. Written in first differences
//! `d[i] = x[i] - x[i - 1]`, that is a linear predictor of `d[i]` from the `n` differences
//! before it, whose coefficient for lag `l` is `c[0] + … + c[l - 1] - 1`. So the differences
//! go through a window, their autocorrelation through the Levinson-Durbin recursion, and the
//! coefficients it gives turn back into `c`. The predictor adapts its coefficients as it runs,
//! so these only need to start it near a good place.

use crate::predict::Predictor;

/// The highest order worked out.
pub(crate) const MAX_ORDER: usize = 16;

/// Each order's predictor of the differences, from one window.
#[derive(Debug, Clone)]
pub(crate) struct Analysis {
    /// Order `i + 1`'s coefficients, lag 1's first.
    coefficients: [[f64; MAX_ORDER]; MAX_ORDER],
    /// The highest order worked out.
    orders: usize,
}

/// Room for the work, kept from frame to frame.
#[derive(Debug, Default)]
pub(crate) struct Scratch {
    windowed: Vec<f64>,
    /// The window for the last length seen.
    window: Vec<f64>,
}

/// A Hann window of `len` weights, so the frame's edges don't look like a jump.
fn hann(len: usize) -> Vec<f64> {
    let span = len as f64 + 1.0;
    (1..=len)
        .map(|i| 0.5 * (1.0 - (2.0 * std::f64::consts::PI * i as f64 / span).cos()))
        .collect()
}

/// Works out the predictors of orders 1 to `max_order` for the differences of `x`; none if
/// they are all 0.
pub(crate) fn analyse(x: &[i32], max_order: usize, scratch: &mut Scratch) -> Option<Analysis> {
    let len = x.len().saturating_sub(1);
    if scratch.window.len() != len {
        scratch.window = hann(len);
    }
    let windowed = &mut scratch.windowed;
    windowed.clear();
    windowed.extend(
        x.windows(2)
            .zip(&scratch.window)
            .map(|(pair, w)| match pair {
                [a, b] => f64::from(b.wrapping_sub(*a)) * w,
                _ => 0.0,
            }),
    );
    let max_order = max_order.min(MAX_ORDER).min(len.saturating_sub(1));
    let mut r = [0f64; MAX_ORDER + 1];
    autocorrelation(windowed, max_order, &mut r);
    if r[0] <= 0.0 || max_order == 0 {
        return None;
    }
    // A touch more at lag 0 keeps the recursion stable where a predictor fits exactly.
    r[0] *= 1.0 + 1e-9;
    let mut analysis = Analysis {
        coefficients: [[0.0; MAX_ORDER]; MAX_ORDER],
        orders: 0,
    };
    levinson(&r, max_order, &mut analysis);
    Some(analysis)
}

/// `r[lag]` for lags 0 to `max_lag`: the sum of `x[i] × x[i + lag]`, eight sums side by side
/// so that no sum waits on the one before.
fn autocorrelation(x: &[f64], max_lag: usize, r: &mut [f64; MAX_ORDER + 1]) {
    for (lag, slot) in r.iter_mut().enumerate().take(max_lag + 1) {
        let later = x.get(lag..).unwrap_or_default();
        let (a, a_rest) = later.as_chunks::<8>();
        let (b, _) = x.as_chunks::<8>();
        let mut sums = [0f64; 8];
        for (p, q) in a.iter().zip(b) {
            for ((s, &p), &q) in sums.iter_mut().zip(p).zip(q) {
                *s += p * q;
            }
        }
        let earlier = x.get(a.len() * 8..).unwrap_or_default();
        let rest: f64 = a_rest.iter().zip(earlier).map(|(p, q)| p * q).sum();
        *slot = sums.iter().sum::<f64>() + rest;
    }
}

/// The Levinson-Durbin recursion: from the autocorrelation `r`, the predictor of each order up
/// to `max_order` that leaves the least error, each built from the one before.
fn levinson(r: &[f64; MAX_ORDER + 1], max_order: usize, out: &mut Analysis) {
    let mut a = [0f64; MAX_ORDER];
    let mut error = r[0];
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
        if let Some(to) = out.coefficients.get_mut(i) {
            *to = a;
        }
        out.orders = i + 1;
        if error <= 0.0 {
            break;
        }
    }
}

impl Analysis {
    /// The predictor of `order` (or the highest worked out, if lower) with coefficients scaled
    /// by 2 to the largest shift up to `max_shift` (1 to 15) that keeps every one within 16
    /// bits, each rounded, its rounding error carried into the next. None where no order was
    /// worked out.
    pub(crate) fn predictor(&self, order: usize, max_shift: u32) -> Option<Predictor> {
        let order = order.min(self.orders);
        let a = self.coefficients.get(order.checked_sub(1)?)?.get(..order)?;
        // c[0] = 1 + a[0], c[j] = a[j] - a[j - 1].
        let mut c = [0f64; MAX_ORDER];
        let mut previous = -1.0;
        for (to, &aj) in c.iter_mut().zip(a) {
            *to = aj - previous;
            previous = aj;
        }
        let c = c.get(..order)?;
        let largest = c.iter().fold(0f64, |m, c| m.max(c.abs()));
        // The largest below 2^(log + 1), so a shift of 14 - log keeps it under 2^15.
        let log = if largest > 0.0 {
            largest.log2().floor() as i32
        } else {
            0
        };
        let shift = (14 - log).clamp(1, max_shift.clamp(1, 15) as i32) as u32;
        let scale = f64::from(1u32 << shift);
        let mut p = Predictor {
            order,
            shift,
            ..Predictor::default()
        };
        // Stored oldest sample's first.
        let mut carried = 0.0;
        for (j, &cj) in c.iter().enumerate() {
            let wanted = cj * scale + carried;
            let rounded = wanted.round();
            carried = wanted - rounded;
            if let Some(slot) = p.coefficients.get_mut(order - 1 - j) {
                *slot = rounded.clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i32;
            }
        }
        Some(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sine_gives_the_predictor_that_follows_it() {
        // A sine's differences are a sine, which order 2 predicts as 2cos(w) d[i-1] - d[i-2].
        let w = 0.05f64;
        let x: Vec<i32> = (0..4096)
            .map(|i| (10_000.0 * (w * f64::from(i)).sin()) as i32)
            .collect();
        let analysis = analyse(&x, 2, &mut Scratch::default()).unwrap();
        let p = analysis.predictor(2, 12).unwrap();
        assert_eq!(p.shift, 12);
        // c[0] = 1 + 2cos(w), c[1] = -1 - 2cos(w), oldest first.
        let c0 = (1.0 + 2.0 * w.cos()) * 4096.0;
        assert!(
            (f64::from(p.coefficients[1]) - c0).abs() < 40.0,
            "{:?}",
            p.coefficients
        );
        assert!(
            (f64::from(p.coefficients[0]) + c0).abs() < 40.0,
            "{:?}",
            p.coefficients
        );
    }

    #[test]
    fn nothing_to_predict_in_a_constant() {
        assert!(analyse(&[7; 100], 8, &mut Scratch::default()).is_none());
        assert!(analyse(&[1], 8, &mut Scratch::default()).is_none());
    }
}
