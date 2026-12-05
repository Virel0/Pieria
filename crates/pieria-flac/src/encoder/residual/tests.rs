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
    // Within range they're taken.
    let x: Vec<i32> = (0..64)
        .map(|i| if i % 2 == 0 { 1000 } else { -1000 })
        .collect();
    assert!(fixed(&x, 4, &mut out));
}
