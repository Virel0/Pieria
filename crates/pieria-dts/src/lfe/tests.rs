use super::*;

#[test]
fn each_filter_has_its_factor_as_gain() {
    let x64: f64 = X64.iter().flatten().map(|&c| f64::from(c)).sum();
    let x128: f64 = X128.iter().flatten().map(|&c| f64::from(c)).sum();
    assert!((x64 / 64.0 - 1.0).abs() < 3e-6, "{x64}");
    assert!((x128 / 128.0 - 1.0).abs() < 3e-6, "{x128}");
    // Tap 511 is tap 0: phase 63's last and phase 0's first.
    assert_eq!(X64[63][7], X64[0][0]);
    assert_eq!(X128[127][3], X128[0][0]);
}

#[test]
fn a_constant_comes_out_constant() {
    // Once the history is full, a steady input gives the filter's gain at 0 Hz in every phase,
    // which is 1 for each phase to within the printed precision.
    for factor in [64, 128] {
        let mut lfe = Interpolator::default();
        let input = [0.5f32; 16];
        let mut out = vec![0.0; 16 * factor];
        lfe.run(factor, &input, &mut out);
        let settled = &out[8 * factor..];
        let worst = settled.iter().map(|x| (x - 0.5).abs()).fold(0.0, f32::max);
        assert!(worst < 2e-3, "{factor}: {worst}");
    }
}

#[test]
fn history_carries_across_calls() {
    let input: Vec<f32> = (0..12).map(|i| (i as f32 * 0.7).sin()).collect();
    let mut whole = Interpolator::default();
    let mut once = vec![0.0; 12 * 64];
    whole.run(64, &input, &mut once);
    let mut parts = Interpolator::default();
    let mut twice = vec![0.0; 12 * 64];
    let (a, b) = twice.split_at_mut(5 * 64);
    parts.run(64, &input[..5], a);
    parts.run(64, &input[5..], b);
    assert_eq!(once, twice);
}
