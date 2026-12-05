use super::*;

#[test]
fn counts_clock_times_on_from_the_start_across_the_wrap() {
    // 1.4 s in, as ffmpeg's transport streams start.
    assert_eq!(clock_ns(126_000, 126_000), 1_400_000_000);
    assert_eq!(clock_ns(126_000, 216_000), 2_400_000_000);
    // A decode time just before the start stays before it.
    assert_eq!(clock_ns(126_000, 117_000), 1_300_000_000);
    // A start near the clock's end, and a time after its wrap: one second later.
    let start = CLOCK_MASK - 44_999;
    let ns = clock_ns(start, 45_000);
    assert_eq!(ns - clock_ns(start, start), 1_000_000_000);
}
