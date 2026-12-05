use super::*;

#[test]
fn the_tukey_window_tapers_a_quarter_at_each_end() {
    let w = tukey(401);
    assert_eq!(w.len(), 401);
    assert_eq!(w[0], 0.0);
    assert_eq!(w[400], 0.0);
    assert!((w[50] - 0.5).abs() < 1e-12);
    assert!(w[100..=300].iter().all(|&v| v == 1.0));
    for i in 0..200 {
        assert!((w[i] - w[400 - i]).abs() < 1e-12);
        assert!(w[i] <= w[i + 1]);
    }
    assert_eq!(tukey(1), [1.0]);
    assert!(tukey(0).is_empty());
}

/// A pure tone: each sample is 2cos(w) times the one before less the one before that.
fn sine(n: usize, w: f64) -> Vec<i32> {
    (0..n)
        .map(|i| (20_000.0 * (w * i as f64).sin()).round() as i32)
        .collect()
}

#[test]
fn a_tone_is_found_to_be_a_second_order_predictor() {
    let w = 0.1;
    let mut scratch = Scratch::default();
    let analysis = analyse(&sine(4096, w), 8, &mut scratch).unwrap();
    let c = &analysis.coefficients[1];
    assert!((c[0] - 2.0 * w.cos()).abs() < 0.01, "{c:?}");
    assert!((c[1] + 1.0).abs() < 0.01, "{c:?}");
    // Order 2 leaves far less error than order 1, and no order leaves more than the one before.
    assert!(analysis.errors[2] < analysis.errors[1] / 100.0);
    assert!(analysis.errors[..=8].is_sorted_by(|a, b| a >= b));
    let mut orders = [0; MAX_ORDER];
    let found = analysis.best_orders(4096, 16, 15, 3, &mut orders);
    assert_eq!(found, 3);
    assert!(
        orders[..3].iter().all(|o| (2..=8).contains(o)),
        "{orders:?}"
    );
}

#[test]
fn silence_gives_no_predictor() {
    let mut scratch = Scratch::default();
    assert!(analyse(&[0; 100], 8, &mut scratch).is_none());
    assert!(analyse(&[5], 8, &mut scratch).is_none());
}

#[test]
fn coefficients_are_rounded_within_their_precision() {
    let p = quantize(&[1.9, -0.95, 0.0001], 15).unwrap();
    assert_eq!(p.order, 3);
    // 1.9 × 2^13 is below 2^14, as 15 signed bits need.
    assert_eq!(p.shift, 13);
    assert_eq!(p.used(), [15565, -7783, 1]);
    let p = quantize(&[0.25], 8).unwrap();
    assert_eq!((p.shift, p.used()), (8, &[64][..]));
    // The shift goes no further than 15, nor below 0.
    assert_eq!(quantize(&[1e-9], 15).unwrap().shift, 15);
    let p = quantize(&[300.0, -2.0], 5).unwrap();
    assert_eq!((p.shift, p.used()), (0, &[15, -2][..]));
    assert!(quantize(&[0.0, 0.0], 15).is_none());
    assert!(quantize(&[f64::NAN], 15).is_none());
}

#[test]
fn rounding_errors_are_carried_to_the_next_coefficient() {
    // 0.2 at a shift of 1 rounds to 0 alone; carried, two of them make one.
    let p = quantize(&[1.0, 0.2, 0.2, 0.2], 3).unwrap();
    assert_eq!(p.shift, 1);
    assert_eq!(p.used(), [2, 0, 1, 0]);
}
