use super::*;

const S: i64 = 1_000_000_000;

#[test]
fn pictures_fall_in_the_segment_whose_start_they_reach() {
    let mut cuts = Cuts::new(vec![0, 6 * S, 12 * S], 0);
    assert_eq!(cuts.place(0), Some(0));
    assert_eq!(cuts.place(6 * S - 1), Some(0));
    assert_eq!(cuts.place(6 * S), Some(1));
    // Past a start with no picture before it: the later segment, the one between left empty.
    assert_eq!(cuts.place(13 * S), Some(2));
    // Past the last start, the last segment runs on.
    assert_eq!(cuts.place(100 * S), Some(2));
}

#[test]
fn pictures_before_the_first_segment_are_left_out_but_later_ones_never_go_back() {
    let mut cuts = Cuts::new(vec![0, 6 * S, 12 * S], 1);
    assert_eq!(cuts.place(5 * S), None);
    assert_eq!(cuts.place(6 * S + 1), Some(1));
    // A time before the last one's stays in its segment.
    assert_eq!(cuts.place(6 * S - 1), Some(1));
    assert_eq!(cuts.place(12 * S), Some(2));
    assert_eq!(cuts.place(11 * S), Some(2));
}

#[test]
fn ticks_become_nanoseconds_rounded_to_the_nearest() {
    assert_eq!(nanoseconds(1001, (1, 24_000)), 41_708_333);
    assert_eq!(nanoseconds(2002, (1, 24_000)), 83_416_667);
    assert_eq!(nanoseconds(42, (1_000_000, 1_000_000_000)), 42_000_000);
    assert_eq!(nanoseconds(-1001, (1, 24_000)), -41_708_333);
}
