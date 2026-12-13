use super::*;

/// `x` through a limiter at `rate` with `ceiling`, in blocks of 1,000, one channel.
fn limit(x: &[f32], rate: u32, ceiling: f32) -> Vec<f32> {
    let mut l = Limiter::new(rate, 1, ceiling);
    let mut out = Vec::new();
    for block in x.chunks(1000) {
        l.push(block, block.len(), &mut out);
    }
    l.finish(&mut out);
    out
}

#[test]
fn passes_what_stays_under_the_ceiling_delayed_by_nothing() {
    let x: Vec<f32> = (0..48_000).map(|n| 0.5 * (n as f32 * 0.01).sin()).collect();
    let y = limit(&x, 48_000, 0.8);
    assert_eq!(y.len(), x.len());
    for (a, b) in x.iter().zip(&y) {
        assert!((a - b).abs() < 1e-6, "{a} {b}");
    }
}

#[test]
fn holds_bursts_under_the_ceiling() {
    // Quiet noise-like tone with loud bursts of a 3 kHz sine every half second.
    let x: Vec<f32> = (0..48_000)
        .map(|n| {
            let t = n as f32 / 48_000.0;
            let burst = if (n % 24_000) < 200 { 1.6 } else { 0.0 };
            0.05 * (t * 700.0).sin() + burst * (t * 3000.0 * std::f32::consts::TAU).sin()
        })
        .collect();
    let y = limit(&x, 48_000, 0.8);
    assert_eq!(y.len(), x.len());
    let peak = y.iter().fold(0f32, |m, &v| m.max(v.abs()));
    assert!(peak <= 0.8 + 1e-4, "{peak}");
    // Away from the bursts, the gain is nearly back to 1: a tenth of a second's release.
    let (a, b) = (x[23_000], y[23_000]);
    assert!((a - b).abs() < 0.01 * a.abs().max(0.01), "{a} {b}");
}

#[test]
fn limits_every_channel_by_the_loudest() {
    // Two channels, the burst in the second only, in blocks of 1,024: both come down together,
    // and the quiet first channel comes out as it went in away from the burst.
    let len = 48_000;
    let mut planar = vec![0f32; 2 * len];
    for n in 0..len {
        planar[n] = 0.05 * (n as f32 * 0.03).sin();
        let burst = if (5_000..5_200).contains(&n) {
            1.6
        } else {
            0.0
        };
        planar[len + n] = burst * (n as f32 * 0.4).sin();
    }
    let mut l = Limiter::new(48_000, 2, 0.8);
    let mut out = Vec::new();
    let mut at = 0;
    while at < len {
        let n = 1024.min(len - at);
        let block: Vec<f32> = [&planar[at..at + n], &planar[len + at..len + at + n]].concat();
        let mut part = Vec::new();
        l.push(&block, n, &mut part);
        let got = part.len() / 2;
        out.push(part);
        at += n;
        let _ = got;
    }
    let mut last = Vec::new();
    l.finish(&mut last);
    out.push(last);
    let (mut first, mut second) = (Vec::new(), Vec::new());
    for part in &out {
        let half = part.len() / 2;
        first.extend_from_slice(&part[..half]);
        second.extend_from_slice(&part[half..]);
    }
    assert_eq!(first.len(), len);
    assert!(second.iter().all(|v| v.abs() <= 0.8 + 1e-4));
    assert!((first[40_000] - planar[40_000]).abs() < 1e-4);
    assert!(first[5_100].abs() < planar[5_100].abs() + 1e-6);
}

#[test]
fn holds_huge_samples_under_the_ceiling_too() {
    // Samples far past anything a file holds, as the fuzz target feeds: the gains' running sum
    // loses the needs of such samples to rounding, and their own need still bounds them.
    let x = [-7.5e-28, 2.1e-43, 2.2e25, 160.1, 4.6e27, 1.8e25];
    let mut l = Limiter::new(8000, 2, 0.129);
    let mut out = Vec::new();
    l.push(&x, 3, &mut out);
    l.finish(&mut out);
    assert_eq!(out.len(), 6);
    assert!(out.iter().all(|v| v.abs() <= 0.129), "{out:?}");
}

/// The true peak of mono `x` at `rate`, in dBTP, as `pieria-loudness` measures it.
fn true_peak(x: &[f32], rate: u32) -> f64 {
    use pieria_core::Limits;
    use pieria_core::audio::FloatBlock;
    let mut meter = pieria_loudness::Meter::new(
        rate,
        &pieria_loudness::standard_roles(1),
        &Limits::default(),
    )
    .unwrap();
    let block = FloatBlock {
        sample_rate: rate,
        channels: 1,
        len: x.len(),
        samples: x,
    };
    meter.add_float(&block).unwrap();
    meter.loudness().true_peak.unwrap()
}

#[test]
fn holds_the_true_peak_of_tones_anywhere_in_the_band() {
    // Full-scale tones at frequencies whose samples miss their peaks, limited to -6 dBTP: each
    // comes out at or under the ceiling, between its samples as well as at them, and no more
    // than the headroom and a little under it.
    // A quarter and a third of the rate with their samples an eighth of a turn off the peaks
    // are the worst: every sample misses the peak by the most it can.
    let eighth = std::f64::consts::FRAC_PI_4;
    for (rate, hz, phase) in [
        (44_100, 11_025.0, eighth),
        (48_000, 12_000.0, eighth),
        (44_100, 14_700.0, 0.5),
        (48_000, 11_025.0, 0.3),
        (48_000, 997.0, 0.3),
        (48_000, 17_000.0, 0.3),
        (44_100, 7_350.3, 0.3),
        // Where an 8-tap filter read lowest: 0.64 dB over at 48 kHz, 0.20 dB at 44.1 kHz.
        (48_000, 18_000.5, 0.7),
        (44_100, 15_750.5, 0.7),
    ] {
        let x: Vec<f32> = (0..rate as usize)
            .map(|n| (std::f64::consts::TAU * hz * n as f64 / f64::from(rate) + phase).sin() as f32)
            .collect();
        let y = limit(&x, rate, 0.5);
        // Faded in and out over 20 ms, so the meter's filters don't ring at a cut edge.
        let mut y = y[rate as usize / 10..].to_vec();
        let (n, fade) = (y.len(), 960);
        for i in 0..fade {
            let g = (0.5 - 0.5 * (std::f32::consts::PI * i as f32 / fade as f32).cos()).powi(2);
            y[i] *= g;
            y[n - 1 - i] *= g;
        }
        let peak = true_peak(&y, rate);
        assert!(peak <= -6.02 + 0.15, "{hz} Hz at {rate}: {peak} dBTP");
        assert!(
            peak >= -6.02 - 0.5,
            "{hz} Hz at {rate}: {peak} dBTP, limited too far"
        );
    }
}

#[test]
fn takes_samples_that_arent_numbers_as_silence() {
    let mut x = vec![0.25f32; 4_000];
    x[100] = f32::NAN;
    x[200] = f32::INFINITY;
    x[300] = f32::NEG_INFINITY;
    let y = limit(&x, 48_000, 0.5);
    assert!(y.iter().all(|v| v.is_finite() && v.abs() <= 0.5));
    assert_eq!((y[100], y[200], y[300]), (0.0, 0.0, 0.0));
    assert!((y[2_000] - 0.25).abs() < 1e-6);
}

/// A quiet stretch at 0.001, then 400 samples of a full-scale tone at `hz`, then quiet again,
/// at 48 kHz.
fn burst(hz: f64) -> Vec<f32> {
    (0..48_000)
        .map(|n| {
            let t = n as f64 / 48_000.0;
            let level = if (24_000..24_400).contains(&n) {
                1.0
            } else {
                0.001
            };
            (level * (std::f64::consts::TAU * hz * t).sin()) as f32
        })
        .collect()
}

#[test]
fn holds_sharp_onsets_under_the_ceiling() {
    // A 400-sample full-scale burst after a quiet stretch rings between its samples at its
    // edges: with 24 taps and no headroom these read -5.81, -5.62 and -5.30 dBTP at 17, 19 and
    // 21 kHz against a -6.02 dBTP ceiling.
    for hz in [17_000.0, 19_000.0, 21_000.0, 21_500.0] {
        let y = limit(&burst(hz), 48_000, 0.5);
        let peak = true_peak(&y, 48_000);
        assert!(peak <= -6.02, "{hz} Hz: {peak} dBTP");
    }
}
