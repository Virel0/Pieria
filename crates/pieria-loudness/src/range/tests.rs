use super::*;

/// A histogram holding `values`.
fn holding(values: &[f64]) -> ShortTerm {
    let mut short_term = ShortTerm::new();
    for &v in values {
        short_term.add(v);
    }
    short_term
}

#[test]
fn ranks_are_taken_one_below_the_nearest() {
    // ⌈p × (n − 1)⌉ − 1: 10 % of 370 is rank 36, where Tech 3342's reference takes 37.
    assert_eq!(rank(371, 10), 36);
    assert_eq!(rank(371, 95), 351);
    assert_eq!(rank(372, 10), 37);
    assert_eq!(rank(1, 10), 0);
    assert_eq!(rank(1, 95), 0);
    assert_eq!(rank(2, 95), 0);
}

#[test]
fn values_fall_in_bins_rounded_down() {
    assert_eq!(bin_of(-70.0), 0);
    assert_eq!(bin_of(-69.999), 0);
    assert_eq!(bin_of(-27.733), 4226);
    assert_eq!(bin_of(-80.0), 0);
    assert_eq!(bin_of(1e300), BINS - 1);
}

#[test]
fn nothing_kept_gives_no_range() {
    assert_eq!(ShortTerm::new().range(), None);
    assert_eq!(
        holding(&[-70.0, -90.0, f64::NEG_INFINITY, f64::NAN]).range(),
        None
    );
}

#[test]
fn a_steady_level_has_no_range() {
    assert_eq!(holding(&[-23.0; 50]).range(), Some(0.0));
}

#[test]
fn the_range_runs_between_the_percentiles() {
    // 100 values from −30 to −20.1 LUFS, 0.1 LU apart: ranks 9 and 94, −29.1 and −20.6.
    let values: Vec<f64> = (0..100).map(|i| -30.0 + f64::from(i) * 0.1).collect();
    let range = holding(&values).range().unwrap();
    assert!((range - 8.5).abs() < 0.015, "{range}");
}

#[test]
fn quiet_values_are_gated_out() {
    // Ten values 30 LU below the rest fall under the relative gate, so the range stays 0.
    let mut values = vec![-20.0; 90];
    values.extend([-50.0; 10]);
    assert_eq!(holding(&values).range(), Some(0.0));
    // 10 LU below, they stay and set the low percentile.
    let mut values = vec![-20.0; 80];
    values.extend([-30.0; 20]);
    assert_eq!(holding(&values).range(), Some(10.0));
}

#[test]
fn merging_keeps_every_value() {
    let mut a = holding(&[-30.0; 20]);
    a.merge(&holding(&[-20.0; 80]));
    assert_eq!(a.range(), Some(10.0));
}
