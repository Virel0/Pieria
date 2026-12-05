use super::*;

#[test]
fn snaps_nanosecond_frame_durations_to_standard_rates() {
    assert_eq!(snap(1_000_000_000, 41_666_666), (24, 1));
    assert_eq!(snap(1_000_000_000, 41_708_333), (24_000, 1001));
    assert_eq!(snap(1_000_000_000, 16_683_333), (60_000, 1001));
    assert_eq!(snap(1_000_000_000, 40_000_000), (25, 1));
    assert_eq!(
        snap(1_000_000_000, 33_000_000),
        (1000, 33),
        "not a standard rate"
    );
    assert_eq!(snap(50, 2), (25, 1));
}

#[test]
fn works_out_bit_rates() {
    assert_eq!(bit_rate(Some(1_000), Some(1_000_000_000)), Some(8_000));
    assert_eq!(bit_rate(Some(1_000), Some(0)), None);
    assert_eq!(bit_rate(None, Some(1)), None);
}
