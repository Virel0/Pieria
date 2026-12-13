use super::*;
use crate::celt::OVERLAP;
use crate::celt::mdct::celt_window;

/// A periodic signal of `period` samples, rich in harmonics, `len` long, at 16-bit scale.
fn periodic(period: f32, len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| {
            let phase = (i as f32 / period).fract();
            8000.0 * (phase - 0.5) + 3000.0 * (2.0 * std::f32::consts::PI * phase * 3.0).sin()
        })
        .collect()
}

/// The period and gain the encoder's search finds in the last `n` samples of `x`, after
/// `MAX_PERIOD` of history.
fn find(x: &[f32], n: usize) -> (usize, f32) {
    let lp = downsample([x, x], 1, MAX_PERIOD + n);
    let found = search(&lp[MAX_PERIOD >> 1..], &lp, n, MAX_PERIOD - MIN_PERIOD);
    let mut period = MAX_PERIOD - found;
    let gain = remove_doubling(&lp, n, &mut period, (0, 0.0));
    (period, gain)
}

#[test]
fn the_search_finds_a_periodic_signals_period() {
    for period in [40.0f32, 97.0, 200.0, 436.0, 800.0] {
        let x = periodic(period, MAX_PERIOD + 960);
        let (found, gain) = find(&x, 960);
        // Or a whole multiple of it: the check for fractions of the period found goes down to
        // a fifteenth, and the filter takes out a signal at a multiple of its period as well.
        let times = (found as f32 / period).round();
        assert!(
            times >= 1.0 && (found as f32 - times * period).abs() <= times,
            "period {period}: found {found}"
        );
        assert!(gain > 0.8, "period {period}: gain {gain}");
    }
}

#[test]
fn noise_has_little_gain() {
    let mut seed = 1u32;
    let x: Vec<f32> = (0..MAX_PERIOD + 960)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as f32 - 32768.0
        })
        .collect();
    let (_, gain) = find(&x, 960);
    assert!(gain < 0.3, "{gain}");
}

#[test]
fn the_comb_filter_takes_out_its_period() {
    // A signal of period T, filtered at T with a gain near 1 by the taps of set 2, mostly
    // cancels: what the decoder's post-filter puts back.
    let x = periodic(100.0, MAX_PERIOD + 960);
    let window = celt_window();
    let mut y = vec![0f32; 960];
    comb(
        &mut y,
        &x,
        (100, 100),
        (-0.9, -0.9),
        (2, 2),
        &window[..OVERLAP],
    );
    let e = |v: &[f32]| v.iter().map(|a| a * a).sum::<f32>();
    assert!(
        e(&y) < 0.2 * e(&x[MAX_PERIOD..]),
        "{} of {}",
        e(&y),
        e(&x[MAX_PERIOD..])
    );
}
