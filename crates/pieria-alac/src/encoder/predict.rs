//! ALAC's predictor run forward: the residuals that `crate::predict` turns back into a
//! channel's samples. The coefficients move after every sample exactly as the decoder moves
//! them, by the same function, so the two stay in step.

use crate::predict::{Predictor, adapt, extend};

/// Writes into `out` the residuals that give `x`, samples of `bits` bits, through `predictor`,
/// whose coefficients are left as they end. `out` is as long as `x`; the predictor's order is
/// 1 to 30. Gives the sum of the residuals' lengths in bits, a measure of what coding them
/// takes that follows the entropy coder's history better than their sizes do.
pub(crate) fn residuals(x: &[i32], predictor: &mut Predictor, bits: u32, out: &mut [i32]) -> u64 {
    let order = predictor.order;
    // The first sample is itself; those up to the order's are the difference from the one
    // before.
    let mut before = 0;
    for (i, (e, &s)) in out.iter_mut().zip(x).take(order + 1).enumerate() {
        *e = if i == 0 {
            s
        } else {
            extend(s.wrapping_sub(before), bits)
        };
        before = s;
    }
    match order {
        2 => fixed::<2>(x, predictor, bits, out),
        4 => fixed::<4>(x, predictor, bits, out),
        6 => fixed::<6>(x, predictor, bits, out),
        8 => fixed::<8>(x, predictor, bits, out),
        _ => any(x, predictor, bits, out),
    }
    out.iter()
        .map(|&e| u64::from(32 - super::rice::fold(e).leading_zeros()))
        .sum()
}

/// The filter for order `N`, its coefficients in registers.
fn fixed<const N: usize>(x: &[i32], predictor: &mut Predictor, bits: u32, out: &mut [i32]) {
    let shift = predictor.shift;
    let round = 1i32 << (shift - 1);
    let Some(coefficients) = predictor.coefficients.first_chunk_mut::<N>() else {
        return;
    };
    let mut c = *coefficients;
    for (window, e) in x.windows(N + 2).zip(out.iter_mut().skip(N + 1)) {
        let Some((&top, rest)) = window.split_first() else {
            break;
        };
        let Some((earlier, &[s])) = rest.split_first_chunk::<N>() else {
            break;
        };
        let mut sum = 0i32;
        for (k, &p) in c.iter().zip(earlier) {
            sum = sum.wrapping_add(k.wrapping_mul(p.wrapping_sub(top)));
        }
        let prediction = (sum.wrapping_add(round) >> shift).wrapping_add(top);
        let residual = extend(s.wrapping_sub(prediction), bits);
        *e = residual;
        step(&mut c, earlier, top, residual, shift);
    }
    *coefficients = c;
}

/// Moves the coefficients after a sample exactly as [`adapt`] does, stopping where the error
/// is used up rather than masking the rest.
#[inline(always)]
fn step(c: &mut [i32], earlier: &[i32], top: i32, error: i32, shift: u32) {
    let mut e = error;
    if e > 0 {
        for (weight, (k, &s)) in (1i32..).zip(c.iter_mut().zip(earlier)) {
            let d = top.wrapping_sub(s);
            let sign = d.signum();
            *k = i32::from(k.wrapping_sub(sign) as i16);
            e = e.wrapping_sub((sign.wrapping_mul(d) >> shift).wrapping_mul(weight));
            if e <= 0 {
                break;
            }
        }
    } else if e < 0 {
        for (weight, (k, &s)) in (1i32..).zip(c.iter_mut().zip(earlier)) {
            let d = top.wrapping_sub(s);
            let sign = d.signum();
            *k = i32::from(k.wrapping_add(sign) as i16);
            e = e.wrapping_sub((sign.wrapping_mul(d).wrapping_neg() >> shift).wrapping_mul(weight));
            if e >= 0 {
                break;
            }
        }
    }
}

/// The filter for any order.
fn any(x: &[i32], predictor: &mut Predictor, bits: u32, out: &mut [i32]) {
    let order = predictor.order;
    let shift = predictor.shift;
    let round = 1i32 << (shift - 1);
    let coefficients = predictor.coefficients.get_mut(..order).unwrap_or_default();
    for (window, e) in x.windows(order + 2).zip(out.iter_mut().skip(order + 1)) {
        let Some((&top, rest)) = window.split_first() else {
            break;
        };
        let Some((&s, earlier)) = rest.split_last() else {
            break;
        };
        let mut sum = 0i32;
        for (k, &p) in coefficients.iter().zip(earlier) {
            sum = sum.wrapping_add(k.wrapping_mul(p.wrapping_sub(top)));
        }
        let prediction = (sum.wrapping_add(round) >> shift).wrapping_add(top);
        let residual = extend(s.wrapping_sub(prediction), bits);
        *e = residual;
        adapt(coefficients, earlier, top, residual, shift);
    }
}

#[cfg(test)]
mod tests {
    use crate::predict::unpredict;

    use super::*;

    #[test]
    fn the_decoder_undoes_it() {
        let mut seed = 99u32;
        for bits in [16, 17, 21, 25] {
            for order in [1, 2, 4, 5, 8, 12, 30] {
                for shift in [1, 9, 15] {
                    let top = 1i32 << (bits - 1);
                    let x: Vec<i32> = (0..700)
                        .map(|i| {
                            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                            let tone = (f64::from(i) * 0.05).sin() * f64::from(top) * 0.9;
                            let noise = (seed >> 20) as i32 - 2048;
                            (tone as i32).saturating_add(noise).clamp(-top, top - 1)
                        })
                        .collect();
                    let mut p = Predictor {
                        order,
                        shift,
                        ..Predictor::default()
                    };
                    for (j, c) in p.coefficients.iter_mut().take(order).enumerate() {
                        *c = (j as i32 * 37 + order as i32 * 11) % 300 - 100;
                    }
                    let mut q = p;
                    let mut e = vec![0; x.len()];
                    residuals(&x, &mut p, bits, &mut e);
                    unpredict(&mut e, &mut q, bits);
                    assert_eq!(e, x, "{bits} bits, order {order}, shift {shift}");
                    assert_eq!(p.coefficients, q.coefficients);
                }
            }
        }
    }
}
