use super::*;

/// A second of a passage at 48 kHz, of blocks by their start and end in ms.
fn cover(blocks: &[(i64, i64)]) -> Cover {
    let mut cover = Cover::new(1000);
    for &(from, to) in blocks {
        cover.add(
            from * 48,
            usize::try_from((to - from) * 48).unwrap(),
            48_000,
        );
    }
    cover
}

#[test]
fn a_whole_passage_has_no_holes() {
    for blocks in [&[(0, 1000)][..], &[(-50, 400), (400, 1200)]] {
        let cover = cover(blocks);
        assert!(cover.holes().is_empty() && !cover.broken() && !cover.unheard(5000, None));
    }
}

#[test]
fn a_hole_between_sound_is_a_break_wherever_it_lies() {
    for (blocks, hole) in [
        (&[(0, 300), (340, 1000)][..], 300..340),
        // At the start and at the end, with sound beyond the edge.
        (&[(-90, -40), (200, 1000)], 0..200),
        (&[(-90, 0), (200, 1000)], 0..200),
        (&[(0, 700), (1000, 1100)], 700..1000),
        (&[(0, 700), (5000, 5100)], 700..1000),
        (&[(-90, 0), (1000, 1100)], 0..1000),
    ] {
        let cover = cover(blocks);
        assert_eq!(cover.holes(), [hole]);
        assert!(cover.broken(), "{blocks:?}");
        assert!(!cover.unheard(5000, Some(60_000)), "{blocks:?}");
    }
}

#[test]
fn an_edge_with_nothing_beyond_is_unheard() {
    for blocks in [&[(200, 1000)][..], &[(0, 700)], &[(200, 700)]] {
        let cover = cover(blocks);
        assert!(!cover.broken(), "{blocks:?}");
        assert!(cover.unheard(5000, Some(60_000)), "{blocks:?}");
    }
    // Where the film ends the track may end a little earlier.
    assert!(!cover(&[(0, 700)]).unheard(5000, Some(1000)));
    assert!(!cover(&[(0, 700)]).unheard(5000, None));
    assert!(cover(&[(200, 1000)]).unheard(5000, Some(1000)));
    assert!(cover(&[(0, 100)]).unheard(5000, Some(2000)));
    // Nor must it start with it.
    assert!(!cover(&[(200, 1000)]).unheard(0, None));
    assert!(cover(&[(200, 1000)]).unheard(900, None));
}

#[test]
fn the_shortest_frames_are_missed_and_rounded_times_arent() {
    // One Opus frame of 20 ms from anywhere within a millisecond, and a slip of 5 ms.
    for at in (14_400..14_448).step_by(7) {
        let mut cover = Cover::new(1000);
        cover.add(0, at, 48_000);
        cover.add(at as i64 + 960, 48_000, 48_000);
        assert!(cover.broken(), "{at}");
    }
    assert!(cover(&[(0, 300), (305, 1000)]).holes().is_empty());
}
