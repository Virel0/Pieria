use super::*;

#[test]
fn rounds_halves_away_from_zero() {
    assert_eq!(rounded(5, 2), 3);
    assert_eq!(rounded(-5, 2), -3);
    assert_eq!(rounded(4, 3), 1);
    assert_eq!(rounded(-4, 3), -1);
    assert_eq!(rounded(i128::MAX, 1), i64::MAX);
    assert_eq!(rounded(i128::MIN + 1, 1), i64::MIN);
}
