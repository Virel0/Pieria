use std::f64::consts::PI;

use pieria_core::Limits;
use pieria_core::audio::FloatBlock;

use super::*;
use crate::{Meter, Role};

/// A meter's true peak of mono `samples` at `rate`, in dB, fed in blocks of `block`.
fn measured(rate: u32, samples: &[f64], block: usize) -> f64 {
    let samples: Vec<f32> = samples.iter().map(|&s| s as f32).collect();
    let mut meter = Meter::new(rate, &[Role::Front], &Limits::default()).unwrap();
    for piece in samples.chunks(block) {
        let block = FloatBlock {
            sample_rate: rate,
            channels: 1,
            len: piece.len(),
            samples: piece,
        };
        meter.add_float(&block).unwrap();
    }
    meter.loudness().true_peak.unwrap()
}

/// The band-limited signal through `samples` (zeros outside) at time `t`, in samples: the sum
/// of a sinc for each, written with sin(π(t − k)) = (−1)^k sin(πt) to need one sine.
fn band_limited(samples: &[f64], t: f64) -> f64 {
    if t.fract() == 0.0 {
        return samples.get(t as usize).copied().unwrap_or(0.0);
    }
    let sum: f64 = samples
        .iter()
        .enumerate()
        .map(|(k, &x)| if k % 2 == 0 { x } else { -x } / (t - k as f64))
        .sum();
    (PI * t).sin() / PI * sum
}

/// The band-limited peak of `samples` in dB, the reference the meter is held to: every sample
/// and halfway point, then a fine grid around the eight largest.
fn reference(samples: &[f64]) -> f64 {
    let n = samples.len() as f64;
    let mut coarse: Vec<(f64, f64)> = (0..2 * samples.len() + 2)
        .map(|i| i as f64 / 2.0 - 0.5)
        .map(|t| (band_limited(samples, t).abs(), t))
        .collect();
    coarse.sort_by(|a, b| b.0.total_cmp(&a.0));
    let fine = coarse
        .iter()
        .take(8)
        .flat_map(|&(_, t)| (0..=64).map(move |j| t - 0.5 + f64::from(j) / 64.0));
    let top = fine
        .filter(|t| (-1.0..=n).contains(t))
        .map(|t| band_limited(samples, t).abs())
        .fold(coarse[0].0, f64::max);
    20.0 * top.log10()
}

/// Uniform noise in ±`amplitude` from a fixed seed, as flat as noise gets up to Nyquist.
fn white(len: usize, amplitude: f64, seed: u64) -> Vec<f64> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            amplitude * ((state >> 11) as f64 / (1u64 << 52) as f64 - 1.0)
        })
        .collect()
}

#[test]
fn full_band_noise_reads_near_its_band_limited_peak() {
    // ffmpeg reads such noise up to 1 dB low, the annex's example filter 1.4 dB: their filters
    // drop the top of the band, where the highest peaks between samples come from.
    for (rate, seed) in [(44_100, 1), (48_000, 2), (8_000, 3), (96_000, 4)] {
        let noise = white(4_000, 0.5, seed);
        let expected = reference(&noise);
        let ours = measured(rate, &noise, 4_000);
        assert!(
            (expected - 0.3..=expected + 0.2).contains(&ours),
            "{rate} Hz: {ours} dBTP against {expected}"
        );
    }
}

#[test]
fn sines_near_nyquist_read_their_amplitude_at_any_phase() {
    let rate = 48_000;
    let len = 12_000;
    for (cycles, period) in [
        (2.0, 5.0),
        (3.0, 7.0),
        (4.0, 9.0),
        (7.0, 15.0),
        (12.0, 25.0),
    ] {
        for phase in [0.0f64, 22.5, 45.0, 67.5] {
            let sine: Vec<f64> = (0..len)
                .map(|n| {
                    let fade = (n.min(len - n) as f64 / 480.0).min(1.0);
                    let angle = 2.0 * PI * cycles / period * n as f64 + phase.to_radians();
                    0.5 * fade * angle.sin()
                })
                .collect();
            let ours = measured(rate, &sine, 4_800);
            assert!(
                (ours - 20.0 * 0.5f64.log10()).abs() < 0.05,
                "{cycles}/{period} of the rate at {phase}°: {ours} dBTP"
            );
        }
    }
}

#[test]
fn a_peak_between_the_last_two_samples_is_measured() {
    // Two equal samples and silence: the band-limited signal tops out halfway between them, at
    // 2 × 0.5 × sinc(0.5) = 2 / π, after the last sample of the stream.
    let mut samples = vec![0.0; 1_000];
    samples.extend([0.5, 0.5]);
    let ours = measured(48_000, &samples, 1_002);
    let expected = 20.0 * (2.0 / PI).log10();
    assert!(
        (ours - expected).abs() < 0.02,
        "{ours} dBTP, not {expected}"
    );
}

#[test]
fn block_sizes_change_nothing() {
    let noise = white(3 * CHUNK + 17, 0.7, 5);
    let whole = measured(44_100, &noise, noise.len());
    for block in [1, 7, CHUNK - 1, CHUNK, CHUNK + 1] {
        assert_eq!(measured(44_100, &noise, block), whole, "blocks of {block}");
    }
}

#[test]
fn the_grid_reaches_192_khz() {
    // Phases of the second stage: the doubled stream's rate times this reaches 192 kHz, up to
    // 32 times the sample rate in all.
    let phases = |rate| TruePeak::new(rate, 1).short.len() / SHORT + 1;
    assert_eq!(phases(48_000), 2);
    assert_eq!(phases(44_100), 3);
    assert_eq!(phases(32_000), 3);
    assert_eq!(phases(8_000), 12);
    assert_eq!(phases(96_000), 1);
    assert_eq!(phases(2_822_400), 1);
    assert_eq!(phases(18), MAX_PHASES);
}

#[test]
fn filters_pass_a_constant_and_the_long_one_is_symmetric() {
    let long = taps(LONG, 0.5, LONG_BETA);
    let mirrored: Vec<f32> = long.iter().rev().copied().collect();
    assert_eq!(long, mirrored);
    for (count, fraction) in [(LONG, 0.5), (SHORT, 0.25), (SHORT, 1.0 / 12.0)] {
        let sum: f32 = taps(count, fraction, 6.0).iter().sum();
        assert!(
            (sum - 1.0).abs() < 1e-6,
            "{count} taps at {fraction}: {sum}"
        );
    }
}

#[test]
fn silence_has_no_peak() {
    assert_eq!(TruePeak::new(48_000, 2).peak(), 0.0);
    let mut meter = TruePeak::new(48_000, 2);
    meter.add(&[0.0; 200], 100);
    assert_eq!(meter.peak(), 0.0);
}
