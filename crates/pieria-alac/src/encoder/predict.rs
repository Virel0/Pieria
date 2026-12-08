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
    measure(out)
}

/// The sum of the residuals' lengths in bits.
fn measure(out: &[i32]) -> u64 {
    out.iter()
        .map(|&e| u64::from(32 - super::rice::fold(e).leading_zeros()))
        .sum()
}

/// Samples below this in size keep every sum [`lane`] takes within 32 bits.
const LANE_LIMIT: u32 = 1 << 24;

/// [`residuals`] for orders 2, 4 and 8 at once, `predictors` and `out` in that order: the same
/// residuals, coefficients and measures, in one pass over `x` that runs the three filters side
/// by side, so that each one's wait for its own last sample overlaps the others' work, and
/// that steps their coefficients without branches ([`lane`]). None, with nothing done, unless
/// every sample is below 2^24 in size, as ALAC's 16 to 21 bits are.
pub(crate) fn residuals_2_4_8(
    x: &[i32],
    predictors: [&mut Predictor; 3],
    bits: u32,
    out: [&mut [i32]; 3],
) -> Option<[u64; 3]> {
    let largest = x.iter().fold(0, |m, s| m.max(s.unsigned_abs()));
    let [p2, p4, p8] = predictors;
    let [o2, o4, o8] = out;
    if largest >= LANE_LIMIT || [p2.order, p4.order, p8.order] != [2, 4, 8] {
        return None;
    }
    // Up to where order 8's filter starts, each runs alone.
    let head = x.len().min(9);
    let x_head = x.get(..head).unwrap_or_default();
    for (p, o) in [
        (&mut *p2, &mut *o2),
        (&mut *p4, &mut *o4),
        (&mut *p8, &mut *o8),
    ] {
        residuals(x_head, p, bits, o.get_mut(..head).unwrap_or_default());
    }
    let (s2, s4, s8) = (p2.shift, p4.shift, p8.shift);
    let (Some(c2), Some(c4), Some(c8)) = (
        p2.coefficients.first_chunk_mut::<2>(),
        p4.coefficients.first_chunk_mut::<4>(),
        p8.coefficients.first_chunk_mut::<8>(),
    ) else {
        return None;
    };
    let (mut k2, mut k4, mut k8) = (*c2, *c4, *c8);
    let outs = o2.iter_mut().zip(o4.iter_mut()).zip(o8.iter_mut()).skip(9);
    for (w, ((e2, e4), e8)) in x.windows(10).zip(outs) {
        let Ok(&[w0, w1, w2, w3, w4, w5, w6, w7, w8, s]) = <&[i32; 10]>::try_from(w) else {
            break;
        };
        *e8 = lane(&mut k8, w0, &[w1, w2, w3, w4, w5, w6, w7, w8], s, s8, bits);
        *e4 = lane(&mut k4, w4, &[w5, w6, w7, w8], s, s4, bits);
        *e2 = lane(&mut k2, w6, &[w7, w8], s, s2, bits);
    }
    (*c2, *c4, *c8) = (k2, k4, k8);
    Some([measure(o2), measure(o4), measure(o8)])
}

/// One sample `s`'s residual through the filter of order `N` from `earlier`, the `N` samples
/// before it, relative to `top`, the one before those; then the coefficients `c` step as
/// [`step`] moves them, all at once.
///
/// [`step`] moves each coefficient in turn, taking from the error its sample's difference from
/// `top`, scaled down and weighted by the coefficient's place, until the error's sign turns.
/// With samples below 2^24 in size none of that wraps, and each amount taken has the error's
/// sign or is 0, so the error only shrinks towards 0: coefficient `j` moves exactly where the
/// error less the amounts before `j` still has its sign. Those running sums depend on the
/// samples alone, not on the error, so they are worked out beside the filter's own sum.
#[inline(always)]
fn lane<const N: usize>(
    c: &mut [i32; N],
    top: i32,
    earlier: &[i32; N],
    s: i32,
    shift: u32,
    bits: u32,
) -> i32 {
    let at = |a: &[i32; N], j: usize| a.get(j).copied().unwrap_or(0);
    let difference: [i32; N] = std::array::from_fn(|j| top.wrapping_sub(at(earlier, j)));
    let mut sum = 0i32;
    for (k, &d) in c.iter().zip(&difference) {
        sum = sum.wrapping_sub(k.wrapping_mul(d));
    }
    let round = 1i32 << (shift - 1);
    let prediction = (sum.wrapping_add(round) >> shift).wrapping_add(top);
    let error = extend(s.wrapping_sub(prediction), bits);
    // What a positive error and a negative one lose at each coefficient.
    let size = difference.map(i32::wrapping_abs);
    let sign = difference.map(i32::signum);
    let weight = |j: usize| j as i32 + 1;
    let down: [i32; N] = std::array::from_fn(|j| (at(&size, j) >> shift).wrapping_mul(weight(j)));
    let up: [i32; N] =
        std::array::from_fn(|j| (at(&size, j).wrapping_neg() >> shift).wrapping_mul(weight(j)));
    let down = before(down);
    let up = before(up);
    let stepped: [i32; N] = std::array::from_fn(|j| {
        let falling = at(&sign, j) & -i32::from(error > at(&down, j));
        let rising = at(&sign, j) & -i32::from(error < at(&up, j));
        i32::from(at(c, j).wrapping_sub(falling).wrapping_add(rising) as i16)
    });
    *c = stepped;
    error
}

/// The sums of the values before each place: 0, `a[0]`, `a[0] + a[1]` and so on, in steps that
/// each double how far back they reach, every place of a step at once.
#[inline(always)]
fn before<const N: usize>(a: [i32; N]) -> [i32; N] {
    let at = |a: &[i32; N], j: usize| a.get(j).copied().unwrap_or(0);
    let mut p: [i32; N] = std::array::from_fn(|j| if j >= 1 { at(&a, j - 1) } else { 0 });
    let mut span = 1;
    while span < N {
        let q = p;
        p = std::array::from_fn(|j| {
            if j >= span {
                at(&q, j).wrapping_add(at(&q, j - span))
            } else {
                at(&q, j)
            }
        });
        span *= 2;
    }
    p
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

    /// Orders 2, 4 and 8 with coefficients from `next`, at `shift`.
    fn starts(shift: u32, next: &mut impl FnMut() -> u32) -> [Predictor; 3] {
        [2, 4, 8].map(|order| {
            let mut p = Predictor {
                order,
                shift,
                ..Predictor::default()
            };
            for c in p.coefficients.iter_mut().take(order) {
                *c = i32::from((next() >> 16) as i16);
            }
            p
        })
    }

    /// Checks [`residuals_2_4_8`] against [`residuals`] on `x`.
    fn compare(x: &[i32], bits: u32, starts: [Predictor; 3], at: &str) {
        let mut alone = starts;
        let mut out_alone = [(); 3].map(|()| vec![0; x.len()]);
        let mut costs = [0; 3];
        for ((p, o), c) in alone.iter_mut().zip(&mut out_alone).zip(&mut costs) {
            *c = residuals(x, p, bits, o);
        }
        let mut together = starts;
        let mut out = [(); 3].map(|()| vec![0; x.len()]);
        let [p2, p4, p8] = &mut together;
        let [o2, o4, o8] = &mut out;
        let got = residuals_2_4_8(x, [p2, p4, p8], bits, [o2, o4, o8]);
        assert_eq!(got, Some(costs), "{at}");
        assert_eq!(out, out_alone, "{at}");
        for (a, b) in together.iter().zip(&alone) {
            assert_eq!(a.coefficients, b.coefficients, "{at}");
        }
    }

    #[test]
    fn side_by_side_matches_one_at_a_time() {
        let mut seed = 7u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed
        };
        for bits in [16, 17, 21, 25, 32] {
            let top = (1i64 << (bits.min(25) - 1)) - 1;
            for len in [0, 1, 2, 3, 5, 8, 9, 10, 11, 64, 700] {
                for shift in [1, 2, 9, 15] {
                    let tone: Vec<i32> = (0..len)
                        .map(|i| {
                            let tone = (f64::from(i) * 0.05).sin() * top as f64 * 0.9;
                            let noise = i64::from(next() >> 20) - 2048;
                            (tone as i64 + noise).clamp(-top, top) as i32
                        })
                        .collect();
                    // The largest steps there can be: extremes taking turns.
                    let extremes: Vec<i32> = (0..len)
                        .map(|i| if (i / (1 + i % 3)) % 2 == 0 { top } else { -top } as i32)
                        .collect();
                    for (name, x) in [("tone", &tone), ("extremes", &extremes)] {
                        let at = format!("{name}, {bits} bits, {len} samples, shift {shift}");
                        compare(x, bits, starts(shift, &mut next), &at);
                    }
                }
            }
        }
    }

    #[test]
    fn side_by_side_leaves_larger_samples_alone() {
        let mut next = || 12_345u32;
        for big in [1 << 24, -(1 << 24), i32::MAX, i32::MIN] {
            let mut x = vec![0i32; 50];
            x[20] = big;
            let mut ps = starts(9, &mut next);
            let before = ps;
            let mut out = [(); 3].map(|()| vec![5; x.len()]);
            let [p2, p4, p8] = &mut ps;
            let [o2, o4, o8] = &mut out;
            assert_eq!(residuals_2_4_8(&x, [p2, p4, p8], 32, [o2, o4, o8]), None);
            assert!(out.iter().flatten().all(|&e| e == 5));
            for (a, b) in ps.iter().zip(&before) {
                assert_eq!(a.coefficients, b.coefficients);
            }
        }
    }
}
