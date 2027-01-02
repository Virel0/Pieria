use super::*;

#[test]
fn a_clock_that_goes_back_to_0_counts_on() {
    let day = WRAP / TICKS;
    let clock = Clock {
        start_ms: day as i64 - 100_000,
        length_ms: Some(200_000),
        wraps: true,
    };
    assert_eq!(clock.since(day - 100_000), 0);
    assert_eq!(clock.since(day - 1000), 99_000);
    assert_eq!(clock.since(50_000), 150_000);
    assert_eq!(clock.left(50_000), Some(50_000));
    // A little before the start is the start.
    assert_eq!(clock.since(day - 101_000), 0);
    // A passage that it lies within: the samples after it are as far on as those before.
    let near = day - 1000;
    let before = (near * 48) as i64;
    assert_eq!(clock.onward(before + 480, 48_000, near), before + 480);
    let after = clock.onward(96_000, 48_000, near);
    assert!(after.abs_diff((day * 48) as i64 + 96_000) < 48, "{after}");
    // Only a transport stream's does.
    let other = Clock {
        wraps: false,
        ..clock
    };
    assert_eq!(other.since(50_000), 0);
    assert_eq!(other.onward(96_000, 48_000, near), 96_000);
}

#[test]
fn a_film_may_start_before_0() {
    let clock = Clock {
        start_ms: -21,
        ..Clock::lasting(1000)
    };
    assert_eq!((clock.since(0), clock.at(21), clock.at(0)), (21, 0, 0));
}
