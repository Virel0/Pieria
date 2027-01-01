use super::*;

#[test]
fn only_a_frame_that_a_stretch_ends_in_isnt_a_break() {
    let decoded = |breaks, ends_broken| Decoded {
        codec: pieria_probe::Codec::Ac3,
        samples: 48_000,
        damaged: 0,
        breaks,
        ends_broken,
    };
    // One that ends cleanly keeps its breaks.
    assert_eq!(breaks(&decoded(1, false), true), 1);
    assert_eq!(breaks(&decoded(1, true), true), 0);
    assert_eq!(breaks(&decoded(3, true), true), 2);
    // So does one that was heard to its end, whatever came after.
    assert_eq!(breaks(&decoded(1, true), false), 1);
}
