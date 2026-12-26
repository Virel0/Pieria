//! The 64-band bank's rules, as ffmpeg's decoder was observed to follow them
//! (`docs/observations/dts-fixed-core.md`).

use super::*;

#[test]
fn lfe_quarters_round_half_away_from_zero() {
    // A quarter of the difference from the sample before: 0.5 goes away from zero either way.
    let mut out = [0; 8];
    let last = interpolate(0, &[2, 0, 6, 5], &mut out);
    assert_eq!(out, [1, 1, 1, 1, 2, 4, 6, 5]);
    assert_eq!(last, 5);
    let mut out = [0; 4];
    interpolate(0, &[-2, -8], &mut out);
    assert_eq!(out, [-1, -1, -4, -6]);
}

#[test]
fn slots_past_2_22_are_modulated_over_4() {
    let c = Constants::default();
    let mut x = [0; HALF];
    x[3] = 2_000_001;
    x[17] = -2_194_304;
    // The magnitudes sum to 2^22 + 1: every output a multiple of 4.
    assert!(c.modulate(&x).iter().all(|v| v % 4 == 0));
    // At 2^22 they aren't taken over 4.
    x[3] = 2_000_000;
    assert!(c.modulate(&x).iter().any(|v| v % 4 != 0));
}

#[test]
fn the_constants_are_ffmpegs() {
    let c = Constants::default();
    // D.9's taps times 2^29, rounded: taps 46 and 328 told this from rounding D.9 times 2^30,
    // whose sums over 2^21 are otherwise the same (`docs/observations/dts-fixed-core.md`).
    let taps: Vec<i32> = [46, 120, 328, 511, 1023 - 46]
        .iter()
        .map(|&i| c.window[i])
        .collect();
    assert_eq!(taps, [-753, -12255, -427310, -4802396, 753]);
    // The outer scales carry 1/√2: 0.25/(√2 × 2cos(π/256)) and −0.25/(√2 × 2sin(π/256)).
    assert_eq!(c.outer_sum[0], (741_511, 23));
    assert_eq!(c.outer_difference[0], (-7_552_590, 20));
    assert_eq!(c.lee[15], (5_342_499, 19));
}

#[test]
fn slots_at_2_22_are_refused() {
    // Whether a slot summing to exactly 2^22 is taken over 4 wasn't seen through this bank.
    let mut subbands = Box::new([[[0; 32]; crate::subframe::SLOTS]; crate::header::CHANNELS]);
    subbands[1][7][0] = 1 << 21;
    subbands[1][7][31] = -(1 << 21) + 1;
    assert!(crate::fixed::decoder::measured(&subbands, 2, 8, true).is_ok());
    subbands[1][7][31] -= 1;
    assert!(crate::fixed::decoder::measured(&subbands, 2, 8, true).is_err());
    subbands[1][7][31] -= 1;
    assert!(crate::fixed::decoder::measured(&subbands, 2, 8, true).is_ok());
}
