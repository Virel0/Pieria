use super::*;

/// A tone with some noise, of up to `bits` bits.
fn tone(n: usize, bits: u32) -> Vec<i32> {
    let top = f64::from((1u32 << (bits - 1)) - 1);
    let mut seed = 12345u32;
    (0..n)
        .map(|i| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let noise = f64::from(seed >> 16) / 65536.0 - 0.5;
            let t = i as f64 / 44100.0;
            (0.6 * top * (2.0 * std::f64::consts::PI * 440.0 * t).sin() + 3.0 * noise) as i32
        })
        .collect()
}

/// The fixed predictor of `order`'s residual at `i`, from RFC 9639, 9.2.5's formulas.
fn fixed_at(x: &[i32], order: usize, i: usize) -> i64 {
    let s = |back: usize| i64::from(x[i - back]);
    match order {
        0 => s(0),
        1 => s(0) - s(1),
        2 => s(0) - 2 * s(1) + s(2),
        3 => s(0) - 3 * s(1) + 3 * s(2) - s(3),
        _ => s(0) - 4 * s(1) + 6 * s(2) - 4 * s(3) + s(4),
    }
}

#[test]
fn fixed_residuals_follow_the_rfc() {
    let x = tone(1000, 16);
    for order in 0..=4 {
        let mut out = vec![0; x.len()];
        assert!(fixed(&x, order, &mut out));
        for (i, &e) in out.iter().enumerate().skip(order) {
            assert_eq!(i64::from(e), fixed_at(&x, order, i), "order {order} at {i}");
        }
    }
}

#[test]
fn fixed_sums_add_up_each_orders_residual_sizes() {
    for bits in [16, 27, 28, 32] {
        let x = tone(500, bits);
        let sums = fixed_sums(&x, 4, bits);
        for (order, &sum) in sums.iter().enumerate() {
            let want: u64 = (4..x.len())
                .map(|i| fixed_at(&x, order, i).unsigned_abs())
                .sum();
            assert_eq!(sum, want, "{bits} bits, order {order}");
        }
    }
    // A smooth tone is predicted better by higher orders.
    let sums = fixed_sums(&tone(500, 16), 4, 16);
    assert!(sums[2] < sums[1] && sums[1] < sums[0]);
}

#[test]
fn residuals_too_large_for_a_subframe_are_refused() {
    // Full-scale 32-bit samples alternating: order 1's residuals reach 2^32.
    let x: Vec<i32> = (0..64)
        .map(|i| if i % 2 == 0 { i32::MAX } else { i32::MIN })
        .collect();
    let mut out = vec![0; x.len()];
    assert!(!fixed(&x, 0, &mut out), "−2^31 itself isn't taken");
    assert!(!fixed(&x, 1, &mut out));
    assert!(!lpc(&x, &[1], 0, u32::MAX >> 1, &mut out));
    // Within range they're taken.
    let x: Vec<i32> = (0..64)
        .map(|i| if i % 2 == 0 { 1000 } else { -1000 })
        .collect();
    assert!(fixed(&x, 4, &mut out));
}

/// A linear predictor's residual at `i`, summed one product at a time in 64 bits.
fn lpc_at(x: &[i32], coefficients: &[i32], shift: u32, i: usize) -> i64 {
    let sum: i64 = coefficients
        .iter()
        .enumerate()
        .map(|(j, &c)| i64::from(c) * i64::from(x[i - 1 - j]))
        .sum();
    i64::from(x[i]) - (sum >> shift)
}

#[test]
fn lpc_residuals_match_the_sum_of_products_however_summed() {
    // 32-bit sums at 8 bits, split ones at 24, 64-bit ones at 31 and 32.
    for bits in [8, 16, 24, 31, 32] {
        let x = tone(300, bits);
        let peak = x.iter().map(|s| s.unsigned_abs()).max().unwrap();
        for order in 1..=32 {
            // Alternating signs, so the sums stay near the samples' size, and large enough that
            // the wider samples need the wider ways of summing.
            let coefficients: Vec<i32> = (0..order)
                .map(|j| {
                    if j % 2 == 0 {
                        3000 - 50 * j as i32
                    } else {
                        -1500
                    }
                })
                .collect();
            let mut out = vec![0; x.len()];
            let ok = lpc(&x, &coefficients, 11, peak, &mut out);
            let want: Vec<i64> = (order..x.len())
                .map(|i| lpc_at(&x, &coefficients, 11, i))
                .collect();
            let fits = want
                .iter()
                .all(|&e| e > i64::from(i32::MIN) && e <= i64::from(i32::MAX));
            assert_eq!(ok, fits, "{bits} bits, order {order}");
            if fits {
                let got: Vec<i64> = out[order..].iter().map(|&e| i64::from(e)).collect();
                assert_eq!(got, want, "{bits} bits, order {order}");
            }
        }
    }
}

#[test]
fn an_order_the_block_cant_hold_is_refused() {
    let x = [1, 2, 3];
    let mut out = [0; 3];
    assert!(!lpc(&x, &[1, 2, 3], 0, 3, &mut out));
    assert!(!lpc(&x, &[], 0, 3, &mut out));
    assert!(lpc(&x, &[1, 1], 0, 3, &mut out));
    assert_eq!(out[2], 3 - (2 + 1));
}
