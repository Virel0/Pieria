#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use super::*;

/// The times of `count` frames at `n / d` frames a second, each to the nearest millisecond.
fn times(count: u32, n: u32, d: u32) -> Vec<i64> {
    (0..count)
        .map(|i| (f64::from(i) * 1000.0 * f64::from(d) / f64::from(n)).round() as i64 + 3)
        .collect()
}

#[test]
fn a_steady_rate_is_found_from_rounded_times() {
    for (n, d) in STANDARD_RATES {
        let (n, d) = (u32::try_from(n).unwrap(), u32::try_from(d).unwrap());
        let found = frame_rate(&times(120, n, d), None);
        assert_eq!(found, Some(((n.into(), d.into()), true)), "{n}/{d}");
    }
    assert_eq!(frame_rate(&times(20, 25, 2), None), Some(((25, 2), true)));
    assert_eq!(frame_rate(&times(20, 5, 1), None), Some(((5, 1), true)));
    assert_eq!(frame_rate(&times(20, 7, 1), None), Some(((7, 1), true)));
}

#[test]
fn a_gap_leaves_the_rate_but_no_steady_one() {
    let mut gap = times(50, 25, 1);
    gap.remove(20);
    assert_eq!(frame_rate(&gap, None), Some(((25, 1), false)));
}

#[test]
fn times_at_no_rate_give_none() {
    assert_eq!(frame_rate(&[], None), None);
    assert_eq!(frame_rate(&[5], None), None);
    assert_eq!(frame_rate(&[0, 0, 40], None), None);
    assert_eq!(frame_rate(&[40, 0], None), None);
    assert_eq!(frame_rate(&[0, 13, 40, 57, 200, 205], None), None);
}

#[test]
fn the_codecs_own_rate_goes_first_where_it_fits() {
    let few = times(3, 15, 2);
    assert_eq!(frame_rate(&few, Some((30, 4))), Some(((15, 2), true)));
    // One the times don't fit, such as a count of fields, is passed over.
    let film = times(50, 24, 1);
    assert_eq!(frame_rate(&film, Some((48, 1))), Some(((24, 1), true)));
    assert_eq!(frame_rate(&film, Some((0, 0))), Some(((24, 1), true)));
}
