use super::*;

#[test]
fn one_matching_reference_wins_over_the_median() {
    let n = [Some((0, [4, 4])), Some((1, [8, 8])), Some((1, [12, 12]))];
    assert_eq!(predict(n, 0, Rule::Median), [4, 4]);
    assert_eq!(predict(n, 1, Rule::Median), [8, 8]);
    assert_eq!(predict(n, 2, Rule::Median), [8, 8]);
}

#[test]
fn a_lone_left_neighbour_stands_for_all_three() {
    let n = [Some((1, [3, -5])), None, None];
    assert_eq!(predict(n, 0, Rule::Median), [3, -5]);
}

#[test]
fn directional_rules_take_their_neighbour_when_it_matches() {
    let n = [Some((0, [1, 1])), Some((0, [2, 2])), Some((0, [3, 3]))];
    assert_eq!(predict(n, 0, Rule::Top), [2, 2]);
    assert_eq!(predict(n, 0, Rule::Bottom), [1, 1]);
    assert_eq!(predict(n, 0, Rule::Right), [3, 3]);
    // Not matching: the median.
    assert_eq!(predict(n, 1, Rule::Top), [2, 2]);
}
