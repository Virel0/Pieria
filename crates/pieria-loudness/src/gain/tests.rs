use super::*;

fn measured(integrated: Option<f64>, true_peak: Option<f64>) -> Loudness {
    Loudness {
        integrated,
        range: None,
        true_peak,
        sample_peak: true_peak,
        samples: 48_000,
    }
}

#[test]
fn the_gain_brings_the_track_to_the_reference() {
    let gain = ReplayGain::of(&measured(Some(-9.7), Some(-0.31))).unwrap();
    assert!((gain.gain_db - -8.3).abs() < 1e-9);
    assert!((gain.peak - 0.964_939).abs() < 1e-6, "{}", gain.peak);
    let quiet = ReplayGain::of(&measured(Some(-30.0), Some(-20.0))).unwrap();
    assert!((quiet.gain_db - 12.0).abs() < 1e-9);
    assert!((quiet.peak - 0.1).abs() < 1e-12);
}

#[test]
fn a_clipped_track_keeps_a_peak_above_one() {
    let gain = ReplayGain::of(&measured(Some(-6.2), Some(1.4))).unwrap();
    assert!(gain.peak > 1.17 && gain.peak < 1.18, "{}", gain.peak);
}

#[test]
fn nothing_measured_gives_no_gain() {
    assert_eq!(ReplayGain::of(&measured(None, Some(-3.0))), None);
    assert_eq!(ReplayGain::of(&measured(Some(-20.0), None)), None);
}
