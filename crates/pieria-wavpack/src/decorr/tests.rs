use super::*;

#[test]
fn weights_scale_by_1024ths_rounded_and_wrap() {
    assert_eq!(apply(1024, 1000), 1000);
    assert_eq!(apply(512, 3), 2);
    assert_eq!(apply(-512, 3), -1);
    assert_eq!(apply(1024, i32::MIN), i32::MIN);
    assert_eq!(apply(2048, i32::MAX), -2);
}

#[test]
fn term_17_predicts_a_straight_line() {
    let pass = Pass {
        term: 17,
        delta: 0,
        weight: [1024, 0],
        samples: [[20, 10, 0, 0, 0, 0, 0, 0], [0; 8]],
    };
    let mut x = [0, 0, 0];
    own(&mut x, 1, 0, &pass, 0);
    assert_eq!(x, [30, 40, 50]);
}

#[test]
fn cross_terms_keep_their_weights_within_1024() {
    let pass = Pass {
        term: -3,
        delta: 7,
        weight: [1020, 1020],
        samples: [[5, 0, 0, 0, 0, 0, 0, 0], [5, 0, 0, 0, 0, 0, 0, 0]],
    };
    let mut x = [1, 1, 1, 1];
    cross(&mut x, &pass);
    // 1 + 5 on both channels, then 1 + the other's 6 at the clipped weight.
    assert_eq!(x, [6, 6, 7, 7]);
}

#[test]
fn only_the_terms_ffmpeg_decodes_as_the_observations_say_are_valid() {
    for t in [1, 8, 17, 18] {
        assert!(valid(t, false) && valid(t, true));
    }
    for t in [-1, -3] {
        assert!(valid(t, true) && !valid(t, false));
    }
    for t in [-4, 0, 9, 16, 19, 26] {
        assert!(!valid(t, true));
    }
}
