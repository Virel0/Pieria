use super::*;

#[test]
fn the_limits_follow_the_level_and_the_sharpness() {
    let soft = levels(0, true);
    let at = |outer, inner, interior, variance| Limits {
        outer,
        inner,
        interior,
        variance,
    };
    assert_eq!(soft[0], at(5, 1, 1, 0));
    assert_eq!(soft[14], at(46, 42, 14, 0));
    assert_eq!(soft[15], at(49, 45, 15, 1));
    assert_eq!(soft[40], at(124, 120, 40, 2));
    assert_eq!(soft[63], at(193, 189, 63, 2));
    // Other frames than key frames have more levels of variance.
    let variances = [14, 15, 20, 40].map(|level| levels(0, false)[level].variance);
    assert_eq!(variances, [0, 1, 2, 3]);
    assert_eq!(levels(3, true)[20], at(50, 46, 6, 1));
    assert_eq!(levels(7, true)[63], at(132, 128, 2, 2));
}

#[test]
fn a_step_within_the_limits_is_evened_out_and_one_past_them_left() {
    let k = |between_mbs, limit| EdgeLimits {
        between_mbs,
        limit,
        interior: 10,
        variance: 2,
    };
    let step = [100, 100, 100, 100, 112, 112, 112, 112];
    let evened = normal(step, &k(true, 40));
    assert!(
        evened.windows(2).all(|w| w[0] <= w[1] && w[1] - w[0] <= 4),
        "{evened:?}"
    );
    assert_eq!((evened[0], evened[7]), (100, 112));
    let inner = normal(step, &k(false, 40));
    assert_eq!((inner[1], inner[6]), (100, 112));
    assert!(inner[4] - inner[3] < 12);
    assert_eq!(normal(step, &k(true, 29)), step);
    assert_eq!(simple([100, 100, 112, 112], 29), [100, 100, 112, 112]);
    assert!(simple([100, 100, 112, 112], 30)[1] > 100);
}
