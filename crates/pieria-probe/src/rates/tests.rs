use super::*;

#[test]
fn gives_a_fitting_rate_in_lowest_terms() {
    assert_eq!(nearest(24 * 16_000, 15_984, WIDE), Some((8000, 333)));
    assert_eq!(nearest(50 * 12_800, 25_600, WIDE), Some((25, 1)));
    assert_eq!(nearest(0, 1, WIDE), None);
    assert_eq!(nearest(1, 0, WIDE), None);
}

#[test]
fn keeps_within_ffprobes_bounds_as_observed() {
    // An MP4 track of 50 samples, 49 of 512 ticks and one of 513, at 2,147,483,647 a second.
    assert_eq!(
        nearest(50 * 2_147_483_647, 49 * 512 + 513, WIDE),
        Some((943_681_537, 225))
    );
    // Matroska frame durations in nanoseconds.
    for (ns, rate) in [
        (41_708_000, (23_185, 967)),
        (41_708_333, (24_000, 1001)),
        (33_333_333, (30, 1)),
        (41_000_000, (1000, 41)),
        (33_341_874, (27_323, 911)),
        (33_371_784, (25_141, 839)),
        (33_385_742, (29_893, 998)),
    ] {
        assert_eq!(nearest(1_000_000_000, ns, MATROSKA), Some(rate), "{ns}");
    }
}

#[test]
fn takes_a_semiconvergent_where_it_is_closer() {
    // Pi's convergents run 3, 22/7, 333/106. Between the last two lie (22t + 3) / (7t + 1):
    // within 200, t = 8 gives 179/57, closer than 22/7; within 160, t = 7 gives 157/50, which
    // isn't, so 22/7 stands.
    assert_eq!(nearest(3_141_592_653, 1_000_000_000, 320), Some((311, 99)));
    assert_eq!(nearest(3_141_592_653, 1_000_000_000, 200), Some((179, 57)));
    assert_eq!(nearest(3_141_592_653, 1_000_000_000, 160), Some((22, 7)));
    // A rate past the bound has no fraction within it.
    assert_eq!(nearest(1_000_000, 1, 1000), None);
}
