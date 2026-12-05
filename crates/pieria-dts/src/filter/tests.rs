use super::*;

/// The PCM a run of time slots makes, each slot's subband samples from `input`.
fn synthesize(perfect: bool, slots: &[[f32; BANDS]]) -> Vec<f32> {
    let m = Modulation::default();
    let mut s = Synthesis::default();
    let mut out = Vec::new();
    for input in slots {
        let mut pcm = [0.0; BANDS];
        s.slot(&m, perfect, input, &mut pcm);
        out.extend_from_slice(&pcm);
    }
    out
}

/// The response to a unit sample in subband `band` of the first slot, 17 slots long.
fn response(perfect: bool, band: usize) -> Vec<f32> {
    let mut slots = vec![[0.0; BANDS]; SLOTS + 1];
    slots[0][band] = 1.0;
    synthesize(perfect, &slots)
}

#[test]
fn each_filter_has_the_energy_of_a_prototype() {
    // 1/64 for each, to within the printed precision.
    for taps in [&PERFECT, &NON_PERFECT] {
        let energy: f64 = taps.iter().flatten().map(|&c| f64::from(c).powi(2)).sum();
        assert!((energy * 64.0 - 1.0).abs() < 1e-4, "{energy}");
        assert_eq!(taps[15][31], -taps[0][0]);
    }
}

#[test]
fn a_subband_sample_lasts_512_samples() {
    for perfect in [false, true] {
        for band in [0, 7, 31] {
            let r = response(perfect, band);
            assert!(r[..512].iter().any(|&x| x != 0.0));
            assert!(r[512..].iter().all(|&x| x == 0.0), "{band}");
        }
    }
}

/// The largest error of analysing a test signal by the time-reversed synthesis responses, then
/// synthesizing, against the signal delayed by 511 samples and scaled by the energy of a
/// response, which is about 2^−10.
fn reconstruction_error(perfect: bool) -> f32 {
    let responses: Vec<Vec<f32>> = (0..BANDS)
        .map(|b| response(perfect, b)[..512].to_vec())
        .collect();
    let energy: f32 = responses[5].iter().map(|x| x * x).sum();
    assert!((energy * 1024.0 - 1.0).abs() < 2e-4, "{energy}");
    let len = 40 * BANDS;
    let signal: Vec<f32> = (0..len)
        .map(|n| ((n * 7919) % 1000) as f32 / 500.0 - 1.0)
        .collect();
    let at = |n: usize| {
        n.checked_sub(511)
            .and_then(|n| signal.get(n))
            .copied()
            .unwrap_or(0.0)
    };
    let slots: Vec<[f32; BANDS]> = (0..len / BANDS + SLOTS)
        .map(|m| {
            std::array::from_fn(|k| {
                let g = responses[k].iter().enumerate();
                g.map(|(n, g)| g * at(32 * m + n)).sum()
            })
        })
        .collect();
    let out = synthesize(perfect, &slots);
    (0..len)
        .map(|n| (out[n + 511] / energy - signal[n]).abs())
        .fold(0.0, f32::max)
}

#[test]
fn the_perfect_filter_reconstructs() {
    // To within f32's rounding for perfect reconstruction; the other comes within 1e-4.
    let perfect = reconstruction_error(true);
    let other = reconstruction_error(false);
    assert!(perfect < 1e-5, "{perfect}");
    assert!(other > 2e-5 && other < 2e-4, "{other}");
}
