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
