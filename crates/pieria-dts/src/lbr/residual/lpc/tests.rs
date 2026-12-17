//! Tests for subband 2's LPC synthesis.

use super::*;

/// Code 8 is a reflection coefficient of 0, and a single code other than 8 at place i gives a
/// direct coefficient of its own at place i alone.
#[test]
fn single_codes_give_single_coefficients() {
    assert_eq!(direct(&[ZERO; ORDER]), [0.0; ORDER]);
    for i in 0..ORDER {
        let mut codes = [ZERO; ORDER];
        codes[i] = 3;
        let a = direct(&codes);
        for (j, &v) in a.iter().enumerate() {
            assert_eq!(v != 0.0, j == i, "code at {i}, coefficient {j}: {v}");
        }
    }
}

/// Without codes and samples read, nothing is filtered, but the samples are kept as history.
#[test]
fn unfiltered_frames_keep_their_samples_as_history() {
    let mut lpc = Lpc::default();
    let mut x = [1.0f32; SAMPLES];
    lpc.run(&mut x, &[Some([0; ORDER])], false);
    assert_eq!(x, [1.0; SAMPLES]);
    assert_eq!(lpc.history, [1.0; ORDER]);
    assert!(lpc.before.iter().all(|&a| a != 0.0));
}

/// The rounding drift of code sets as measured against ffmpeg's decoder
/// (`docs/decisions/dts-lbr.md`): none for codes 8; the real track's largest, under the limit;
/// uniform codes past it, from codes 5 and 10 on.
#[test]
fn drift_is_as_measured() {
    assert_eq!(drift(&direct(&[ZERO; ORDER])), 0.0);
    for (codes, want) in [
        ([4, 12, 7, 11, 10, 9, 11, 9], 7.798_641e-7),
        ([6; ORDER], 3.235_535e-7),
        ([5; ORDER], 1.204_073e-6),
        ([10; ORDER], 1.761_394e-6),
        ([2; ORDER], 4.072_260e-4),
        ([13; ORDER], 2.227_888e-3),
        ([14; ORDER], 1.495_395e-1),
    ] {
        let got = drift(&direct(&codes));
        assert!((got / want - 1.0).abs() < 1e-5, "{codes:?}: {got}");
        assert_eq!(got <= DRIFT, want < 1e-6, "{codes:?}");
    }
}

/// A frame filtered with a set past the drift limit doesn't match, nor the frame after, whose
/// first 16 samples take that set; unfiltered frames and sets within the limit do.
#[test]
fn frames_past_the_drift_limit_do_not_match() {
    let mut lpc = Lpc::default();
    let x = [1e-3f32; SAMPLES];
    assert!(lpc.run(&mut x.clone(), &[Some([6; ORDER])], true));
    assert!(lpc.run(&mut x.clone(), &[Some([14; ORDER])], false));
    assert!(!lpc.run(&mut x.clone(), &[Some([8; ORDER])], true));
    assert!(lpc.run(&mut x.clone(), &[Some([8; ORDER])], true));
    assert!(!lpc.run(&mut x.clone(), &[Some([8; ORDER]), Some([13; ORDER])], true));
}

/// A filter that diverges in single precision (every code 15) leaves its frame's samples as
/// read, doesn't match, and starts over, so that the next frame's first 16 samples aren't
/// filtered.
#[test]
fn diverging_filters_start_over() {
    let mut lpc = Lpc::default();
    let mut diverged = false;
    for _ in 0..8 {
        let mut x = [0.5f32; SAMPLES];
        let matching = lpc.run(&mut x, &[Some([15; ORDER])], true);
        assert!(!matching);
        assert!(x.iter().all(|s| s.abs() <= BOUND));
        if x == [0.5; SAMPLES] {
            diverged = true;
            assert_eq!(lpc.before, [0.0; ORDER]);
            assert_eq!(lpc.history, [0.0; ORDER]);
        }
    }
    assert!(diverged);
}
