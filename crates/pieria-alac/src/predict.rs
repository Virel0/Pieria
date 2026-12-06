//! ALAC's predictor (`docs/observations/alac-prediction.md`): an adaptive filter over the
//! channel's earlier samples, each taken relative to the oldest of them, whose coefficients
//! move a step after every sample, by the signs of the error and of the samples, until the
//! error is used up. Its arithmetic is 32-bit and wraps, as both decoders observed do.

/// The order whose coefficients are read but not used: each sample is the one before plus its
/// residual.
pub(crate) const FIRST_DIFFERENCE: usize = 31;

/// A channel's predictor, as its element's header gives it.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Predictor {
    /// The coefficients, oldest sample's first (the reverse of the order they're written).
    pub(crate) coefficients: [i32; 32],
    /// How many there are, 0 to 31.
    pub(crate) order: usize,
    /// The shift that scales the filter's sum down, 1 to 15.
    pub(crate) shift: u32,
}

/// `x` sign-extended from its low `bits` bits, 1 to 32.
#[inline(always)]
pub(crate) fn extend(x: i32, bits: u32) -> i32 {
    let unused = 32 - bits.clamp(1, 32);
    x.wrapping_shl(unused) >> unused
}

/// Turns the residuals in `samples` into samples of `bits` bits, in place.
pub(crate) fn unpredict(samples: &mut [i32], predictor: &mut Predictor, bits: u32) {
    let order = predictor.order;
    if order == 0 {
        for s in samples.iter_mut() {
            *s = extend(*s, bits);
        }
        return;
    }
    // The first sample is its residual; those up to the order's add the one before.
    let warm = if order == FIRST_DIFFERENCE {
        samples.len()
    } else {
        (order + 1).min(samples.len())
    };
    let mut before = 0;
    for (i, s) in samples.iter_mut().take(warm).enumerate() {
        if i > 0 {
            *s = extend(s.wrapping_add(before), bits);
        }
        before = *s;
    }
    if order < FIRST_DIFFERENCE {
        filter(samples, predictor, bits);
    }
}

/// The adaptive filter, from sample `order + 1` on, with the orders the encoders use most
/// written out for their own length.
fn filter(samples: &mut [i32], predictor: &mut Predictor, bits: u32) {
    match predictor.order {
        4 => fixed::<4>(samples, predictor, bits),
        5 => fixed::<5>(samples, predictor, bits),
        6 => fixed::<6>(samples, predictor, bits),
        8 => fixed::<8>(samples, predictor, bits),
        _ => any(samples, predictor, bits),
    }
}

/// The filter for order `N`, its coefficients in registers.
fn fixed<const N: usize>(samples: &mut [i32], predictor: &mut Predictor, bits: u32) {
    let shift = predictor.shift;
    let round = if shift > 0 { 1i32 << (shift - 1) } else { 0 };
    let Some(coefficients) = predictor.coefficients.first_chunk_mut::<N>() else {
        return;
    };
    let mut c = *coefficients;
    for end in N + 1..samples.len() {
        let Some(window) = samples.get_mut(end - N - 1..=end) else {
            break;
        };
        let Some((&mut top, rest)) = window.split_first_mut() else {
            break;
        };
        let Some((earlier, last)) = rest.split_first_chunk_mut::<N>() else {
            break;
        };
        let mut sum = 0i32;
        for (k, s) in c.iter().zip(earlier.iter()) {
            sum = sum.wrapping_add(k.wrapping_mul(s.wrapping_sub(top)));
        }
        let prediction = (sum.wrapping_add(round) >> shift).wrapping_add(top);
        let Some(slot) = last.first_mut() else {
            break;
        };
        let residual = *slot;
        *slot = extend(residual.wrapping_add(prediction), bits);
        adapt(&mut c, earlier, top, residual, shift);
    }
    *coefficients = c;
}

/// The filter for any order.
fn any(samples: &mut [i32], predictor: &mut Predictor, bits: u32) {
    let order = predictor.order;
    let shift = predictor.shift;
    let round = if shift > 0 { 1i32 << (shift - 1) } else { 0 };
    let coefficients = predictor.coefficients.get_mut(..order).unwrap_or_default();
    for end in order + 1..samples.len() {
        let Some(window) = samples.get_mut(end - order - 1..=end) else {
            break;
        };
        let Some((last, rest)) = window.split_last_mut() else {
            break;
        };
        let Some((&top, earlier)) = rest.split_first() else {
            break;
        };
        let mut sum = 0i32;
        for (c, &s) in coefficients.iter().zip(earlier.iter()) {
            sum = sum.wrapping_add(c.wrapping_mul(s.wrapping_sub(top)));
        }
        let prediction = (sum.wrapping_add(round) >> shift).wrapping_add(top);
        let residual = *last;
        *last = extend(residual.wrapping_add(prediction), bits);
        adapt(coefficients, earlier, top, residual, shift);
    }
}

/// Steps the coefficients after a sample whose residual was `error`: from the oldest sample's
/// on, each moves by the sign of its sample's difference from `top`, and the error shrinks by
/// that difference scaled down and weighted by the coefficient's place, until its sign turns.
/// Written without branches on the data, as where the steps stop is hard to foresee: once the
/// sign turns, a mask keeps the remaining coefficients as they are.
#[inline(always)]
pub(crate) fn adapt(
    coefficients: &mut [i32],
    earlier: &[i32],
    top: i32,
    mut error: i32,
    shift: u32,
) {
    if error == 0 {
        return;
    }
    let positive = error > 0;
    // All ones for a negative error, to flip signs with.
    let flip = -i32::from(!positive);
    let mut on = -1i32;
    for (weight, (c, &s)) in (1i32..).zip(coefficients.iter_mut().zip(earlier.iter())) {
        let difference = top.wrapping_sub(s);
        let sign = difference.signum();
        let magnitude = sign.wrapping_mul(difference);
        *c = i32::from(c.wrapping_sub(((sign ^ flip).wrapping_sub(flip)) & on) as i16);
        let step = ((magnitude ^ flip).wrapping_sub(flip) >> shift).wrapping_mul(weight);
        error = error.wrapping_sub(step & on);
        let going = if positive { error > 0 } else { error < 0 };
        on &= -i32::from(going);
    }
}

#[cfg(test)]
mod tests;
