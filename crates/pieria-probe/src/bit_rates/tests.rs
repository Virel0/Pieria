use super::*;

#[test]
fn works_out_a_rate_from_bytes_over_a_duration() {
    // 21,904 bytes over 6,400 ticks at 12,800 a second.
    assert_eq!(over(21_904, 6_400, 12_800, false), Some(350_464));
    // Rounded down, or to the nearest.
    assert_eq!(over(1, 3, 1, false), Some(2));
    assert_eq!(over(1, 3, 1, true), Some(3));
    assert_eq!(over(1, 0, 1, false), None);
}
