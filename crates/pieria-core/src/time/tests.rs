use super::*;

#[test]
fn a_time_base_needs_a_nonzero_fraction() {
    assert_eq!(TimeBase::new(0, 1), None);
    assert_eq!(TimeBase::new(1, 0), None);
    assert_eq!(
        TimeBase::new(1001, 30_000).map(TimeBase::fraction),
        Some((1001, 30_000))
    );
}

#[test]
fn rescales_between_common_time_bases() {
    let ns = TimeBase::NANOSECONDS;
    let ts = TimeBase::MPEG_90K;
    // One second.
    assert_eq!(ns.rescale(1_000_000_000, ts), Some(90_000));
    assert_eq!(ts.rescale(90_000, ns), Some(1_000_000_000));
    // One frame at 24000/1001 fps is 3753.75 ticks at 90 kHz: rounds to 3754.
    let film = TimeBase::new(1001, 24_000).unwrap();
    assert_eq!(film.rescale(1, ts), Some(3754));
    // Halves round away from zero, both ways.
    let half = TimeBase::new(1, 2).unwrap();
    let whole = TimeBase::new(1, 1).unwrap();
    assert_eq!(half.rescale(1, whole), Some(1));
    assert_eq!(half.rescale(-1, whole), Some(-1));
    assert_eq!(half.rescale(-3, whole), Some(-2));
}

#[test]
fn a_result_too_large_for_an_i64_is_none() {
    let slow = TimeBase::new(u32::MAX, 1).unwrap();
    let fast = TimeBase::new(1, u32::MAX).unwrap();
    assert_eq!(slow.rescale(i64::MAX, fast), None);
    assert_eq!(slow.rescale(i64::MIN, fast), None);
    // The largest count of the shortest tick is just over half of the longest tick: it rounds
    // to one, without overflowing on the way.
    assert_eq!(fast.rescale(i64::MAX, slow), Some(1));
    assert_eq!(fast.rescale(1, slow), Some(0));
    assert_eq!(slow.rescale(0, fast), Some(0));
}
