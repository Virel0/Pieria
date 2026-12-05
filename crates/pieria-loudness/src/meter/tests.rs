use std::f64::consts::PI;

use super::*;

/// How much audio goes into each block the tests hand the meter.
const BLOCK: usize = 4800;

/// A meter at `rate` Hz with `roles`, fed `seconds` of `signal(channel, time)` in blocks of
/// [`BLOCK`] samples.
fn measure(rate: u32, roles: &[Role], seconds: f64, signal: impl Fn(usize, f64) -> f64) -> Meter {
    let mut meter = Meter::new(rate, roles, &Limits::default()).unwrap();
    let total = (seconds * f64::from(rate)).round() as usize;
    let channels = roles.len();
    let mut samples = Vec::new();
    let mut start = 0;
    while start < total {
        let len = BLOCK.min(total - start);
        samples.clear();
        for c in 0..channels {
            samples
                .extend((start..start + len).map(|n| signal(c, n as f64 / f64::from(rate)) as f32));
        }
        let block = FloatBlock {
            sample_rate: rate,
            channels: channels as u8,
            len,
            samples: &samples,
        };
        meter.add_float(&block).unwrap();
        start += len;
    }
    meter
}

/// A full-scale 1 kHz sine at `time`.
fn tone(time: f64) -> f64 {
    (2.0 * PI * 1000.0 * time).sin()
}

/// A level in dBFS as a fraction of full scale.
fn linear(dbfs: f64) -> f64 {
    10f64.powf(dbfs / 20.0)
}

/// The level of `segments` (seconds, dBFS) one after another, at `time`.
fn level(segments: &[(f64, f64)], time: f64) -> f64 {
    let mut end = 0.0;
    for &(seconds, dbfs) in segments {
        end += seconds;
        if time < end {
            return linear(dbfs);
        }
    }
    0.0
}

/// Stereo 1 kHz tones in phase on both channels, at 48 kHz, with the levels of `segments`.
fn stereo_tones(segments: &[(f64, f64)]) -> Loudness {
    let seconds = segments.iter().map(|s| s.0).sum();
    measure(48_000, &[Role::Front; 2], seconds, |_, t| {
        level(segments, t) * tone(t)
    })
    .loudness()
}

fn assert_near(value: Option<f64>, expected: f64, tolerance: f64) {
    let value = value.unwrap();
    assert!(
        (value - expected).abs() <= tolerance,
        "{value} isn't {expected} ± {tolerance}"
    );
}

#[test]
fn ebu_tech_3341_loudness_tests_1_to_5() {
    let tests: [&[(f64, f64)]; 5] = [
        &[(20.0, -23.0)],
        &[(20.0, -33.0)],
        &[(10.0, -36.0), (60.0, -23.0), (10.0, -36.0)],
        &[
            (10.0, -72.0),
            (10.0, -36.0),
            (60.0, -23.0),
            (10.0, -36.0),
            (10.0, -72.0),
        ],
        &[(20.0, -26.0), (20.1, -20.0), (20.0, -26.0)],
    ];
    for (test, segments) in tests.iter().enumerate() {
        let expected = if test == 1 { -33.0 } else { -23.0 };
        assert_near(stereo_tones(segments).integrated, expected, 0.1);
    }
}

#[test]
fn ebu_tech_3341_test_6_weighs_the_surrounds() {
    use Role::{Front as F, Surround as S};
    let levels = [-28.0, -28.0, -24.0, -30.0, -30.0];
    let meter = measure(48_000, &[F, F, F, S, S], 20.0, |c, t| {
        linear(levels[c]) * tone(t)
    });
    assert_near(meter.loudness().integrated, -23.0, 0.1);
}

#[test]
fn ebu_tech_3342_loudness_range_tests_1_to_4() {
    let tests: [(&[(f64, f64)], f64); 4] = [
        (&[(20.0, -20.0), (20.0, -30.0)], 10.0),
        (&[(20.0, -20.0), (20.0, -15.0)], 5.0),
        (&[(20.0, -40.0), (20.0, -20.0)], 20.0),
        (
            &[
                (20.0, -50.0),
                (20.0, -35.0),
                (20.0, -20.0),
                (20.0, -35.0),
                (20.0, -50.0),
            ],
            15.0,
        ),
    ];
    for (segments, expected) in tests {
        // Tech 3342 allows 1 LU; ffmpeg gives these to 0.01.
        assert_near(stereo_tones(segments).range, expected, 0.01);
    }
}

/// EBU Tech 3341's true-peak tests 15 to 19: a stereo sine at `rate` / `divisor` Hz,
/// `amplitude` of full scale, starting at `phase` degrees, with 10 ms fades in and out.
fn true_peak(divisor: f64, amplitude: f64, phase: f64) -> Loudness {
    let rate = 48_000u32;
    let frequency = f64::from(rate) / divisor;
    measure(rate, &[Role::Front; 2], 1.0, |_, t| {
        let fade = (t / 0.01).min((1.0 - t) / 0.01).clamp(0.0, 1.0);
        fade * amplitude * (2.0 * PI * frequency * t + phase.to_radians()).sin()
    })
    .loudness()
}

#[test]
fn ebu_tech_3341_true_peak_tests_15_to_19() {
    for (divisor, phase) in [(4.0, 0.0), (4.0, 45.0), (6.0, 60.0), (8.0, 67.5)] {
        let peak = true_peak(divisor, 0.5, phase).true_peak.unwrap();
        assert!(
            (-6.4..=-5.8).contains(&peak),
            "fs/{divisor} at {phase}°: {peak} dBTP"
        );
    }
    let peak = true_peak(4.0, 1.41, 45.0).true_peak.unwrap();
    assert!((2.6..=3.2).contains(&peak), "{peak} dBTP");
    // The samples of that last one never reach full scale.
    let sample = true_peak(4.0, 1.41, 45.0).sample_peak.unwrap();
    assert!((-0.05..0.0).contains(&sample), "{sample} dBFS");
}

/// EBU Tech 3341's true-peak tests 20 to 23 at `rate`: a 0.5 sine at `rate` / 6 holding one
/// period of a full-scale sine at `rate` / 4, continuous in phase on both sides, made at four
/// times the rate, low-pass filtered, and kept every fourth sample from `offset`.
fn tech_3341_burst(rate: u32, offset: usize) -> Loudness {
    let up = rate as usize; // a quarter of a second at four times the rate
    let mut x: Vec<f64> = (0..up)
        .map(|n| 0.5 * (2.0 * PI * n as f64 / 24.0).sin())
        .collect();
    // The burst starts at a rising zero crossing of the slower sine, which carries on after it.
    let start = up / 2 / 24 * 24;
    for (n, x) in x.iter_mut().enumerate().skip(start) {
        let k = (n - start) as f64;
        *x = if k < 16.0 {
            (2.0 * PI * k / 16.0).sin()
        } else {
            0.5 * (2.0 * PI * (k - 16.0) / 24.0).sin()
        };
    }
    // Faded in and out over 10 ms.
    let fade = up as f64 / 25.0;
    for (n, x) in x.iter_mut().enumerate() {
        *x *= (n.min(up - n) as f64 / fade).min(1.0);
    }
    // A 257-tap Blackman-windowed sinc cutting at 98 % of the lower rate's Nyquist.
    let taps: Vec<f64> = (0..257)
        .map(|i| {
            let k = i as f64 - 128.0;
            let cut = 0.98 / 4.0;
            let sinc = if k == 0.0 {
                cut
            } else {
                (PI * cut * k).sin() / (PI * k)
            };
            let w = 2.0 * PI * i as f64 / 256.0;
            sinc * (0.42 - 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
        })
        .collect();
    let gain: f64 = taps.iter().sum();
    let samples: Vec<f64> = (offset..up)
        .step_by(4)
        .map(|n| {
            let sum: f64 = taps
                .iter()
                .enumerate()
                .filter_map(|(i, t)| Some(t * x.get((n + i).checked_sub(128)?)?))
                .sum();
            sum / gain
        })
        .collect();
    let seconds = samples.len() as f64 / f64::from(rate);
    measure(rate, &[Role::Front; 2], seconds, |_, t| {
        samples[(t * f64::from(rate)).round() as usize]
    })
    .loudness()
}

#[test]
fn ebu_tech_3341_true_peak_tests_20_to_23() {
    for rate in [48_000, 44_100] {
        for offset in 0..4 {
            let peak = tech_3341_burst(rate, offset).true_peak.unwrap();
            assert!(
                (-0.4..=0.2).contains(&peak),
                "{rate} Hz, offset {offset}: {peak} dBTP"
            );
        }
    }
}

#[test]
fn surrounds_count_more_and_lfe_not_at_all() {
    let roles = standard_roles(6);
    let one = |channel: usize| {
        measure(48_000, &roles, 3.0, |c, t| {
            if c == channel { 0.1 * tone(t) } else { 0.0 }
        })
        .loudness()
    };
    // A 0.1 sine alone in a front channel: −20 dBFS, −3.01 for its power.
    assert_near(one(0).integrated, -23.01, 0.01);
    assert_near(one(2).integrated, -23.01, 0.01);
    // 10 × log10(1.41) louder in a surround.
    assert_near(one(4).integrated, -23.01 + 1.49, 0.01);
    // Nothing in the LFE channel counts, but its peak does.
    let lfe = one(3);
    assert_eq!(lfe.integrated, None);
    assert_near(lfe.sample_peak, -20.0, 0.01);
}

#[test]
fn standard_orders() {
    use Role::{Excluded as Lfe, Front as F, Surround as S};
    assert_eq!(standard_roles(1), [F]);
    assert_eq!(standard_roles(2), [F, F]);
    assert_eq!(standard_roles(4), [F, F, S, S]);
    assert_eq!(standard_roles(6), [F, F, F, Lfe, S, S]);
    assert_eq!(standard_roles(8), [F, F, F, Lfe, S, S, S, S]);
    assert_eq!(standard_roles(10), [F; 10]);
}

#[test]
fn too_little_or_too_quiet_to_measure() {
    let short = stereo_tones(&[(0.3, -20.0)]);
    assert_eq!((short.integrated, short.range), (None, None));
    assert!(short.true_peak.is_some());
    // Over 400 ms gives a loudness, but under 3 s no range.
    let brief = stereo_tones(&[(2.0, -20.0)]);
    assert_near(brief.integrated, -20.0, 0.01);
    assert_eq!(brief.range, None);
    let silent = stereo_tones(&[(5.0, -200.0)]);
    assert_eq!(silent.integrated, None);
    assert_eq!(silent.range, None);
    let nothing = stereo_tones(&[(5.0, f64::NEG_INFINITY)]);
    assert_eq!((nothing.true_peak, nothing.sample_peak), (None, None));
    assert_eq!(nothing.samples, 240_000);
}

#[test]
fn integer_blocks_measure_as_floats_do() {
    let rate = 44_100;
    let signal =
        |n: usize| (0.3 * (2.0 * PI * 440.0 * n as f64 / f64::from(rate)).sin() * 32768.0) as i32;
    let ints: Vec<i32> = (0..rate as usize * 4).map(signal).collect();
    let floats: Vec<f32> = ints.iter().map(|&s| s as f32 / 32768.0).collect();
    let mut a = Meter::new(rate, &[Role::Front], &Limits::default()).unwrap();
    let mut b = Meter::new(rate, &[Role::Front], &Limits::default()).unwrap();
    for (ints, floats) in ints.chunks(4096).zip(floats.chunks(4096)) {
        let block = Block {
            sample_rate: rate,
            bits_per_sample: 16,
            channels: 1,
            len: ints.len(),
            samples: ints,
        };
        a.add(&block).unwrap();
        let block = FloatBlock {
            sample_rate: rate,
            channels: 1,
            len: floats.len(),
            samples: floats,
        };
        b.add_float(&block).unwrap();
    }
    assert_eq!(a.loudness(), b.loudness());
}

#[test]
fn block_sizes_change_nothing() {
    let signal: Vec<f32> = (0..48_000 * 5)
        .map(|n| ((n as f32 * 0.01).sin() * (n as f32 * 0.0001).sin()) * 0.5)
        .collect();
    let measured: Vec<Loudness> = [1usize, 777, 4800, 100_000]
        .iter()
        .map(|&size| {
            let mut meter = Meter::new(48_000, &[Role::Front], &Limits::default()).unwrap();
            for chunk in signal.chunks(size) {
                let block = FloatBlock {
                    sample_rate: 48_000,
                    channels: 1,
                    len: chunk.len(),
                    samples: chunk,
                };
                meter.add_float(&block).unwrap();
            }
            meter.loudness()
        })
        .collect();
    assert!(measured.iter().all(|m| *m == measured[0]), "{measured:?}");
    assert!(measured[0].range.is_some());
}

#[test]
fn an_album_is_its_tracks_measured_as_one() {
    let quiet = measure(48_000, &[Role::Front; 2], 10.0, |_, t| {
        linear(-30.0) * tone(t)
    });
    let loud = measure(48_000, &[Role::Front; 2], 10.0, |_, t| {
        linear(-20.0) * tone(t)
    });
    let album = Meter::album([&quiet, &loud]);
    let together = stereo_tones(&[(10.0, -30.0), (10.0, -20.0)]);
    assert_near(album.integrated, together.integrated.unwrap(), 0.01);
    assert_near(album.range, together.range.unwrap(), 0.01);
    assert_eq!(album.true_peak, loud.loudness().true_peak);
    assert_eq!(album.samples, 960_000);
    assert_eq!(Meter::album([]).integrated, None);
}

#[test]
fn blocks_that_dont_fit_are_refused() {
    let mut meter = Meter::new(48_000, &[Role::Front; 2], &Limits::default()).unwrap();
    let samples = [0.0f32; 8];
    let block = |sample_rate, channels, len| FloatBlock {
        sample_rate,
        channels,
        len,
        samples: &samples,
    };
    assert!(meter.add_float(&block(44_100, 2, 4)).is_err());
    assert!(meter.add_float(&block(48_000, 1, 4)).is_err());
    assert!(meter.add_float(&block(48_000, 2, 5)).is_err());
    let nan = [0.0, f32::NAN];
    let bad = FloatBlock {
        samples: &nan,
        ..block(48_000, 2, 1)
    };
    assert!(matches!(meter.add_float(&bad), Err(Error::Invalid { .. })));
    // Past 96 dB over full scale is no audio, and would overflow the true-peak filter.
    for past in [65_536.0, -1e30, f32::MAX] {
        let loud = [0.0, past];
        let bad = FloatBlock {
            samples: &loud,
            ..block(48_000, 2, 1)
        };
        assert!(matches!(meter.add_float(&bad), Err(Error::Invalid { .. })));
    }
    let loud = [0.0, 65_535.0];
    let fine = FloatBlock {
        samples: &loud,
        ..block(48_000, 2, 1)
    };
    assert!(meter.add_float(&fine).is_ok());
    assert!(meter.loudness().true_peak.is_some_and(|p| p > 96.0));
    assert!(meter.add_float(&block(48_000, 2, 4)).is_ok());
    assert_eq!(meter.loudness().samples, 5);
}

#[test]
fn layouts_and_rates_out_of_range_are_unsupported() {
    let limits = Limits::default();
    let unsupported =
        |result: Result<Meter, Error>| matches!(result, Err(Error::Unsupported { .. }));
    assert!(unsupported(Meter::new(48_000, &[], &limits)));
    assert!(unsupported(Meter::new(48_000, &[Role::Front; 65], &limits)));
    assert!(unsupported(Meter::new(17, &[Role::Front], &limits)));
    assert!(unsupported(Meter::new(2_822_401, &[Role::Front], &limits)));
    // The lowest rate measures a second of audio.
    let mut lowest = Meter::new(18, &[Role::Front], &limits).unwrap();
    let samples = [0.5f32; 18];
    let block = FloatBlock {
        sample_rate: 18,
        channels: 1,
        len: 18,
        samples: &samples,
    };
    lowest.add_float(&block).unwrap();
    assert!(lowest.loudness().integrated.is_some());
    assert!(Meter::new(8_000, &[Role::Front; 64], &limits).is_ok());
}

#[test]
fn the_limits_hold() {
    // 64 channels at 384 kHz keep 590 MB of window.
    let small = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    let result = Meter::new(384_000, &[Role::Front; 64], &small);
    assert!(matches!(
        result,
        Err(Error::TooLarge {
            limit: Limit::Allocation,
            ..
        })
    ));
    // Ten 100 ms steps allowed: one second, and not a sample more.
    let few = Limits {
        max_elements: 10,
        ..Limits::default()
    };
    let mut meter = Meter::new(1_000, &[Role::Front], &few).unwrap();
    let samples = [0.1f32; 1_000];
    let block = FloatBlock {
        sample_rate: 1_000,
        channels: 1,
        len: 1_000,
        samples: &samples,
    };
    assert!(meter.add_float(&block).is_ok());
    let more = FloatBlock {
        len: 100,
        samples: &samples[..100],
        ..block
    };
    let result = meter.add_float(&more);
    assert!(matches!(
        result,
        Err(Error::TooLarge {
            limit: Limit::Elements,
            ..
        })
    ));
}
