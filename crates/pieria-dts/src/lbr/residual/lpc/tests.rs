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

/// The rounding drift of code sets (`docs/decisions/dts-lbr.md`): none for codes 8, and only
/// every code 0 past the limit that counts as diverging.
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
        assert_eq!(got <= UNSTABLE, want < 1.0, "{codes:?}");
    }
}

/// A frame of noise within `scale` / 2 from the generator's `state`.
fn noise(state: &mut u32, scale: f32) -> [f32; SAMPLES] {
    let mut x = [0.0f32; SAMPLES];
    for s in &mut x {
        *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *s = ((*state >> 8) as f32 / 16_777_216.0 - 0.5) * scale;
    }
    x
}

/// Nothing strays where nothing is filtered or every coefficient is 0; a filtered frame's
/// spread follows its samples' size, whatever its set's drift; and the frame after takes the
/// set on in its first 16 samples.
#[test]
fn the_spread_follows_the_samples() {
    let codes_13 = [Some([13; ORDER])];
    let codes_8 = [Some([8; ORDER])];
    let mut lpc = Lpc::default();
    assert_eq!(lpc.run(&mut noise(&mut 1, 1e-5), &codes_13, false), 0.0);
    let small = lpc.run(&mut noise(&mut 1, 1e-5), &codes_13, true);
    assert!(small > 0.0 && small.is_finite(), "{small}");
    let after = lpc.run(&mut noise(&mut 1, 1e-5), &codes_8, true);
    assert!(after > 0.0 && after.is_finite(), "{after}");
    let mut lpc = Lpc::default();
    assert_eq!(lpc.run(&mut noise(&mut 1, 1e-5), &codes_8, true), 0.0);
    let large = lpc.run(&mut noise(&mut 1, 1e-2), &codes_13, true);
    assert!(
        large > 100.0 * small && large.is_finite(),
        "{large} after {small}"
    );
}

/// Error carried over from a set whose rounding goes far still sounds in the frames after, and
/// their spread says so until it has died away: codes 7 after codes 14.
#[test]
fn carried_error_shows_in_the_spread() {
    let mut lpc = Lpc::default();
    let mut state = 1u32;
    let mut frame = || noise(&mut state, 1e-5);
    let alone = (0..4).fold(0.0, |_, _| lpc.run(&mut frame(), &[Some([7; ORDER])], true));
    let mut lpc = Lpc::default();
    for _ in 0..4 {
        let spread = lpc.run(&mut frame(), &[Some([14; ORDER])], true);
        assert!(spread > 1e3 * alone && spread.is_finite(), "{spread}");
    }
    assert!(!lpc.diverged);
    let after: Vec<f64> = (0..12)
        .map(|_| lpc.run(&mut frame(), &[Some([7; ORDER])], true))
        .collect();
    assert!(
        after[0] > 1e3 * alone && after[1] > 10.0 * alone,
        "{after:?}"
    );
    assert!(after[11] < 4.0 * alone, "{after:?} against {alone}");
}

/// The spread is the further of the two single precision runs from the exact filter, over 3
/// frames of noise within 5e-4: 4.0e-5 for a set that strays 57 times further with
/// [`direct_plain`]'s coefficients than with [`direct`]'s (7.0e-7), as a build of ffmpeg's
/// decoder without fused multiply-adds may be that far away, and 3.3e-6 for a set that strays
/// 27 times further with [`direct`]'s (1.2e-7 with the other's).
#[test]
fn the_spread_follows_the_further_recursion() {
    for (codes, range) in [
        ([6, 12, 2, 13, 0, 9, 12, 12], 1e-5..1e-4),
        ([13, 9, 15, 9, 5, 4, 14, 13], 1e-6..1e-5),
    ] {
        assert!(drift(&exact(&codes)) < 1e-4);
        let mut lpc = Lpc::default();
        let mut state = 1u32;
        let mut spread = 0.0f64;
        for _ in 0..3 {
            spread = spread.max(lpc.run(&mut noise(&mut state, 1e-3), &[Some(codes)], true));
        }
        assert!(range.contains(&spread), "{codes:?}: {spread}");
    }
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
        let spread = lpc.run(&mut x, &[Some([15; ORDER])], true);
        assert_eq!(spread, f64::INFINITY);
        assert!(x.iter().all(|s| s.abs() <= BOUND));
        if x == [0.5; SAMPLES] {
            diverged = true;
            assert_eq!(lpc.before, [0.0; ORDER]);
            assert_eq!(lpc.history, [0.0; ORDER]);
        }
    }
    assert!(diverged);
    let codes_8 = [Some([8; ORDER])];
    for _ in 0..3 {
        assert_eq!(lpc.run(&mut [0.5; SAMPLES], &codes_8, true), f64::INFINITY);
    }
    let mut cleared = lpc.cleared();
    assert_eq!(
        cleared.run(&mut [0.5; SAMPLES], &codes_8, true),
        f64::INFINITY
    );
    assert_eq!(lpc.run(&mut [0.5; SAMPLES], &[None], false), 0.0);
    assert_eq!(lpc.run(&mut [0.5; SAMPLES], &codes_8, true), 0.0);
}

/// A set whose drift passes the unstable limit (every code 0) counts as diverged, in ffmpeg's
/// decoder if not here, though its samples stay within the bound.
#[test]
fn unstable_sets_count_as_diverged() {
    let mut lpc = Lpc::default();
    let mut x = [1e-9f32; SAMPLES];
    assert_eq!(lpc.run(&mut x, &[Some([0; ORDER])], true), f64::INFINITY);
    assert!(x.iter().all(|s| s.abs() <= BOUND));
    let codes_8 = [Some([8; ORDER])];
    assert_eq!(lpc.run(&mut [1e-9; SAMPLES], &codes_8, true), f64::INFINITY);
    assert_eq!(lpc.run(&mut [1e-9; SAMPLES], &codes_8, true), f64::INFINITY);
    assert_eq!(lpc.run(&mut [1e-9; SAMPLES], &[None], false), 0.0);
    assert_eq!(lpc.run(&mut [1e-9; SAMPLES], &codes_8, true), 0.0);
}
