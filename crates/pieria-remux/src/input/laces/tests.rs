use super::*;

/// The times and durations a block's frames are given, in milliseconds, for a block at 1000.
fn place(laces: &Laces, frames: u16, block: Option<u64>) -> Vec<(i64, Option<u64>)> {
    (0..frames)
        .map(|index| {
            let lace = Lace {
                index,
                count: frames,
            };
            let (at, duration) = laces.place(lace, block).unwrap();
            (1000 + i64::try_from(at).unwrap(), duration)
        })
        .collect()
}

// AAC at 48 kHz: a DefaultDuration of 21,333,333 ns, in a file counting milliseconds. The times
// are those ffprobe lists for such blocks, laced with Xiph lacing.

#[test]
fn places_laced_frames_through_their_blocks_duration() {
    let laces = Laces::new(Some(21_333_333), 1_000_000);
    // BlockDuration 86 over 4 frames: 0, 21.5, 43, 64.5 ms, rounded down.
    assert_eq!(
        place(&laces, 4, Some(86)),
        [
            (1000, Some(21)),
            (1021, Some(22)),
            (1043, Some(21)),
            (1064, Some(22))
        ]
    );
    // BlockDuration 100 over 3 frames.
    let times: Vec<i64> = place(&laces, 3, Some(100)).iter().map(|t| t.0).collect();
    assert_eq!(times, [1000, 1033, 1066]);
}

#[test]
fn without_a_block_duration_8_frames_last_their_default_duration_added_up() {
    // 8 × 21.333 ms is 170 ms rounded down; ffprobe lists 0, 21, 42, 63, 85, 106, 127, 148.
    let laces = Laces::new(Some(21_333_333), 1_000_000);
    let got = place(&laces, 8, None);
    let times: Vec<i64> = got.iter().map(|t| t.0 - 1000).collect();
    assert_eq!(times, [0, 21, 42, 63, 85, 106, 127, 148]);
    assert_eq!(got[7].1, Some(22));
    // At 44.1 kHz, 23,219,955 ns: 185 ms for 8.
    let laces = Laces::new(Some(23_219_955), 1_000_000);
    let times: Vec<i64> = place(&laces, 8, None).iter().map(|t| t.0 - 1000).collect();
    assert_eq!(times, [0, 23, 46, 69, 92, 115, 138, 161]);
}

#[test]
fn a_frame_alone_lasts_its_block_or_its_default_duration() {
    let laces = Laces::new(Some(21_333_333), 1_000_000);
    assert_eq!(place(&laces, 1, None), [(1000, Some(21))]);
    assert_eq!(place(&laces, 1, Some(11)), [(1000, Some(11))]);
    assert_eq!(place(&Laces::new(None, 1_000_000), 1, None), [(1000, None)]);
}

#[test]
fn refuses_laced_frames_it_cant_place() {
    let laces = Laces::new(None, 1_000_000);
    let lace = |index, count| Lace { index, count };
    assert!(laces.place(lace(0, 2), None).is_err());
    assert!(laces.place(lace(1, 2), None).is_err());
    // A block of one frame needs nothing more, and a BlockDuration places laced frames.
    assert!(laces.place(lace(0, 1), None).is_ok());
    assert_eq!(laces.place(lace(1, 2), Some(40)).unwrap(), (20, Some(20)));
}
