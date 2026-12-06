use super::*;

/// Melete's dialogue mode: `acompressor=threshold=0.063:ratio=3:attack=10:release=250:makeup=2`.
fn melete() -> Settings {
    parse("threshold=0.063:ratio=3:attack=10:release=250:makeup=2").unwrap()
}

#[test]
fn reads_acompressors_options() {
    let s = melete();
    assert_eq!(
        (
            s.threshold,
            s.ratio,
            s.attack_ms,
            s.release_ms,
            s.makeup,
            s.knee
        ),
        (0.063, 3.0, 10.0, 250.0, 2.0, 2.828_43)
    );
    assert_eq!(parse(""), Some(Settings::DEFAULT));
    assert!(parse("threshold=x").is_none());
    assert!(parse("mode=upward").is_none());
}

#[test]
fn a_steady_level_settles_to_the_curve_ffmpeg_gives() {
    // ffmpeg's gains for steady levels with Melete's settings, in dB.
    for (level_db, gain_db) in [
        (-30.0, 0.0),
        (-28.0, -0.0103),
        (-24.0, -0.757),
        (-20.0, -2.6848),
        (-18.0, -4.0088),
        (-6.0, -12.0088),
        (0.0, -16.0088),
    ] {
        let c = Compressor::new(melete(), 48_000).unwrap();
        let level = f64::powf(10.0, level_db / 20.0);
        let got = 20.0 * c.gain(level * level).log10();
        assert!((got - gain_db).abs() < 1e-3, "{level_db}: {got}");
    }
}

#[test]
fn the_level_rises_and_falls_at_its_coefficients() {
    // 10 ms at 48 kHz: 1/120 of the way a sample; 250 ms: 1/3000.
    let mut c = Compressor::new(melete(), 48_000).unwrap();
    let mut x = [0.5f32];
    c.process(&mut x, 1, 1);
    assert!((c.envelope - 0.25 / 120.0).abs() < 1e-12);
    let before = c.envelope;
    let mut x = [0.0f32];
    c.process(&mut x, 1, 1);
    assert!((c.envelope - before * (1.0 - 1.0 / 3000.0)).abs() < 1e-12);
}

#[test]
fn channels_are_detected_together_and_given_one_gain() {
    let mut c = Compressor::new(melete(), 48_000).unwrap();
    // Left 0.5, right 0.25: the level is their mean magnitude, 0.375.
    let mut x = vec![0.5f32; 48_000];
    x.extend(vec![-0.25f32; 48_000]);
    c.process(&mut x, 2, 48_000);
    let gain = x[47_999] / 0.5;
    assert!((x[95_999] / -0.25 - gain).abs() < 1e-6);
    let expected = 2.0 * c.gain(0.375 * 0.375) as f32;
    assert!((gain - expected).abs() < 1e-5, "{gain} {expected}");
}

#[test]
fn refuses_settings_out_of_range() {
    for bad in [
        "threshold=0",
        "ratio=0.5",
        "attack=0",
        "makeup=0.5",
        "knee=9",
    ] {
        let s = parse(bad).unwrap();
        assert!(Compressor::new(s, 48_000).is_err(), "{bad}");
    }
    assert!(Compressor::new(Settings::DEFAULT, 0).is_err());
}

#[test]
fn edges_stay_finite() {
    // A knee of 1 bends at the threshold, which a level exactly there mustn't divide by.
    let hard = Settings {
        knee: 1.0,
        threshold: 1.0,
        ratio: 16.0,
        ..Settings::DEFAULT
    };
    let c = Compressor::new(hard, 8000).unwrap();
    assert_eq!(c.gain(1.0), 1.0);
    // A level past floats' range, at a ratio of 1.
    let flat = Settings {
        ratio: 1.0,
        ..Settings::DEFAULT
    };
    let mut c = Compressor::new(flat, 8000).unwrap();
    let mut x = [-3.7e19f32];
    c.process(&mut x, 1, 1);
    assert!(x[0].is_finite());
}
