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

/// The rounding drift of code sets, against the limit set from measurements of ffmpeg's decoder
/// (`docs/decisions/dts-lbr.md`): none for codes 8; codes 7 and 9 under the limit; codes 6 and
/// the real track's largest past it, as are other uniform codes.
#[test]
fn drift_is_as_measured() {
    assert_eq!(drift(&exact(&[ZERO; ORDER])), 0.0);
    for (codes, want) in [
        ([7; ORDER], 6.210_120e-8),
        ([9; ORDER], 2.512_204e-7),
        ([6; ORDER], 3.235_535e-7),
        ([4, 12, 7, 11, 10, 9, 11, 9], 7.798_641e-7),
        ([5; ORDER], 1.204_073e-6),
        ([10; ORDER], 1.761_394e-6),
        ([2; ORDER], 4.072_260e-4),
        ([13; ORDER], 2.227_888e-3),
        ([14; ORDER], 1.495_395e-1),
        ([0; ORDER], 3.138_608e1),
    ] {
        let got = drift(&exact(&codes));
        assert!((got / want - 1.0).abs() < 1e-5, "{codes:?}: {got}");
        assert_eq!(got <= DRIFT, want < 3e-7, "{codes:?}");
        assert_eq!(got <= UNSTABLE, want < 1.0, "{codes:?}");
    }
}

/// A frame filtered with a set past the drift limit doesn't match, nor the frame after, whose
/// first 16 samples take that set; unfiltered frames and sets within the limit do.
#[test]
fn frames_past_the_drift_limit_do_not_match() {
    let mut lpc = Lpc::default();
    let x = [1e-3f32; SAMPLES];
    assert!(lpc.run(&mut x.clone(), &[Some([7; ORDER])], true));
    assert!(lpc.run(&mut x.clone(), &[Some([13; ORDER])], false));
    assert!(!lpc.run(&mut x.clone(), &[Some([8; ORDER])], true));
    assert!(lpc.run(&mut x.clone(), &[Some([8; ORDER])], true));
    assert!(!lpc.run(&mut x.clone(), &[Some([8; ORDER]), Some([13; ORDER])], true));
}

/// Error carried over from frames past the drift limit keeps the frames after them from
/// matching while it sounds: codes 7 after codes 14, until it has died away.
#[test]
fn carried_error_does_not_match() {
    let mut lpc = Lpc::default();
    let mut noise = 1u32;
    let mut frame = || {
        let mut x = [0.0f32; SAMPLES];
        for s in &mut x {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *s = ((noise >> 8) as f32 / 16_777_216.0 - 0.5) * 1e-5;
        }
        x
    };
    for _ in 0..4 {
        assert!(!lpc.run(&mut frame(), &[Some([14; ORDER])], true));
    }
    assert!(!lpc.diverged);
    let after: Vec<bool> = (0..12)
        .map(|_| lpc.run(&mut frame(), &[Some([7; ORDER])], true))
        .collect();
    assert!(!after[0] && !after[1], "{after:?}");
    assert!(after[11], "{after:?}");
}

/// A filter that diverges in single precision (every code 15) leaves its frame's samples as
/// read and starts over, and no filtered frame after it matches, codes 8 included, until a
/// frame isn't filtered: ffmpeg's decoder keeps NaN in its filter memory until then.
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
    for _ in 0..3 {
        assert!(!lpc.run(&mut [0.5; SAMPLES], &[Some([8; ORDER])], true));
    }
    assert!(
        !lpc.cleared()
            .run(&mut [0.5; SAMPLES], &[Some([8; ORDER])], true)
    );
    assert!(lpc.run(&mut [0.5; SAMPLES], &[None], false));
    assert!(lpc.run(&mut [0.5; SAMPLES], &[Some([8; ORDER])], true));
}

/// A set whose drift passes the unstable limit (every code 0) counts as diverged, in ffmpeg's
/// decoder if not here, though its samples stay within the bound.
#[test]
fn unstable_sets_count_as_diverged() {
    let mut lpc = Lpc::default();
    let mut x = [1e-9f32; SAMPLES];
    assert!(!lpc.run(&mut x, &[Some([0; ORDER])], true));
    assert!(x.iter().all(|s| s.abs() <= BOUND));
    assert!(!lpc.run(&mut [1e-9; SAMPLES], &[Some([8; ORDER])], true));
    assert!(!lpc.run(&mut [1e-9; SAMPLES], &[Some([8; ORDER])], true));
    assert!(lpc.run(&mut [1e-9; SAMPLES], &[None], false));
    assert!(lpc.run(&mut [1e-9; SAMPLES], &[Some([8; ORDER])], true));
}
